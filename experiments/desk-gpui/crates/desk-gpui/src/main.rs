#![forbid(unsafe_code)]

pub(crate) mod add_account_modal;
pub(crate) mod add_bot_modal;
pub(crate) mod add_project_modal;
pub(crate) mod agent_config_pane;
pub(crate) mod automations_pane;
mod backend;
pub(crate) mod banners;
#[allow(dead_code)]
pub(crate) mod bench;
pub(crate) mod bot_avatars;
pub(crate) mod bot_genui_skills_view;
pub(crate) mod bot_import_views;
pub(crate) mod bots_pane;
pub(crate) mod channels_ops_view;
pub(crate) mod cli;
pub(crate) mod cloud_targets;
pub(crate) mod composer;
pub(crate) mod connect_wizard_modal;
pub(crate) mod connections_pane;
pub(crate) mod diff_pane;
pub(crate) mod evidence_decision_card;
#[cfg(test)]
mod evidence_decision_card_tests;
pub(crate) mod factory_incidents_pane;
pub(crate) mod failover_toast;
pub(crate) mod features;
#[cfg(feature = "gallery")]
mod gallery;
pub(crate) mod genui_view;
pub(crate) mod global_search_modal;
pub(crate) mod health_studio;
pub(crate) mod icons;
#[allow(dead_code)]
pub(crate) mod ime;
pub(crate) mod inbox_pane;
pub(crate) mod limit_switch_modal;
pub(crate) mod mcp_install_modal;
pub(crate) mod mcp_marketplace_pane;
pub(crate) mod media_preview;
pub(crate) mod mobile_pairing_view;
pub(crate) mod model_picker;
pub(crate) mod new_session_modal;
pub(crate) mod project_header_bar;
pub(crate) mod project_home_confirm;
pub(crate) mod project_home_starters;
#[allow(dead_code)]
pub(crate) mod provider_accounts_view;
#[cfg(test)]
mod realtime_sync_regressions;
pub(crate) mod remote_attach;
pub(crate) mod reports_pane;
pub(crate) mod routine_modal;
#[cfg(feature = "test-support")]
#[path = "../tests/scenarios/mod.rs"]
pub mod scenarios;
pub(crate) mod schedule_pane;
pub(crate) mod selectable_text;
pub(crate) mod server_host;
pub(crate) mod settings_pane;
pub(crate) mod setup_view;
pub(crate) mod studios_think_pane;
pub(crate) mod surface_state;
pub(crate) mod task_pane;
#[cfg(any(test, feature = "test-support"))]
mod test_server_bin;
pub(crate) mod theme;
pub(crate) mod thread_pane;
mod ui_components;
pub(crate) mod workbench_git_pane;
pub(crate) mod working_card;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use clap::Parser;
use desk_protocol::{
    AbortTarget, AccountAuthState, BotChatMessage, BotRunSummary, ConnectionState,
    ConnectorGateState, DeskState, DiffScope, ExternalConnectorKind, ExternalConnectorStatus,
    HostMode, InboxItemStatus, ProjectRemoveBlocker, ProviderAccountWithStatus,
    ResumableSessionEntry, StartSessionOutcome, TokenCountsSummary, UsageReportResponse,
    UsageSessionSummary,
};
use gpui::{
    Animation, AnimationExt, App, Application, Bounds, ClipboardItem, ContentMask, Context,
    Element, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable,
    FontWeight, HighlightStyle, Hsla, KeyBinding, KeyDownEvent, MouseButton, ParentElement, Pixels,
    Point, ScrollHandle, SharedString, Styled, StyledText, TextRun, TitlebarOptions,
    UTF16Selection, UnderlineStyle, Window, WindowBounds, WindowOptions, actions, div, point,
    prelude::*, px, rgb, rgba, size,
};

use crate::add_account_modal::{AddAccountModal, AddAccountPaste};
use crate::add_bot_modal::{AddBotModal, AddBotPaste};
use crate::add_project_modal::{AddProjectModal, AddProjectPaste};
use crate::agent_config_pane::{
    AgentConfigCopy, AgentConfigPane, AgentConfigPaste, AgentConfigProjectRef,
    AgentConfigSessionRef,
};
use crate::automations_pane::{AutomationsPane, AutomationsPaneCallbacks};
use crate::backend::{
    BackendController, BackendMsg, ConnectionMode, ResolvedConnection, open_in_browser,
    resolve_connection_sync,
};
use crate::banners::{
    REMOTE_LOCAL_ONLY_BADGE, collect_unavailable_capabilities, render_abort_request_banner,
    render_disconnect_banner, render_host_mode_banner, render_remote_attach_card_with_local_switch,
    render_remote_local_only_badge, render_surface_capability_banner, render_vm_runtime_notice,
};
use crate::bench::BenchTracker;
use crate::bot_import_views::AddBotImportHandlers;
use crate::bots_pane::{
    BotChatMessageView, BotListItemView, BotRunItemView, BotsComposerPaste, BotsCopySelection,
    BotsCutSelection, BotsFindInChat, BotsPane, BotsPaneCallbacks, BotsSelectAll,
    display_bot_title,
};
use crate::channels_ops_view::{ChannelsOpsCopy, ChannelsOpsPaste};
use crate::cli::{
    Args, CliDiffScope, DEFAULT_REMOTE_ATTACH_PORT, WORKTREE_REFUSED_EXIT_CODE,
    check_current_process_worktree_guard,
};
use crate::cloud_targets::{
    CLOUD_PROVISION_COMMAND_HINT, CloudHostProfile, CloudHostsRegistry, apply_saved_startup_target,
    load_registry, resolve_registry_path, save_registry_atomic,
};
use crate::composer::ComposerBuffer;
use crate::connect_wizard_modal::{ConnectWizardCallbacks, ConnectWizardModal, WizardPaste};
use crate::connections_pane::{ConnectionsPane, ConnectionsPaneCallbacks};
use crate::diff_pane::{
    DiffFilterPaste, DiffPane, DiffPaneCallbacks, DiffScopeChoice, InspectorTab, format_badge_count,
};
use crate::factory_incidents_pane::FactoryIncidentsPane;
use crate::failover_toast::{FailoverToastState, render_failover_toast};
use crate::features::qa::pane::{QaPane, QaPaneCallbacks};
use crate::features::qa::state::{OverallQaVerdict, compute_qa_overall_verdict};
use crate::features::workflows::af_start_modal::{
    AfStartModalCallbacks, AfStartModalPaste, AfStartTaskModal,
};
use crate::features::workflows::af_workflow_codec;
use crate::features::workflows::af_workflow_modal::{
    AfWorkflowModal, AfWorkflowModalCallbacks, AfWorkflowModalPaste,
};
use crate::features::workflows::review_slots_panel::ReviewPanelCallbacks;
use crate::features::workflows::workflow_modal::{
    WorkflowModal, WorkflowModalPaste, WorkflowSavePayload,
};
use crate::features::workflows::workflow_progress;
use crate::global_search_modal::{
    DirectoryEntry, GlobalSearchCallbacks, GlobalSearchModal, GlobalSearchPaste,
    SearchProjectOption, SearchSessionMeta,
};
use crate::health_studio::{HealthStudioCallbacks, HealthStudioPane};
use crate::icons::{DeskAssets, IconName, icon_svg};
use crate::inbox_pane::{InboxItemView, InboxPane};
use crate::mcp_install_modal::{
    McpInstallCallbacks, McpInstallModal, McpInstallPaste, McpInstallStep,
};
use crate::mcp_marketplace_pane::{
    McpMarketplaceCallbacks, McpMarketplacePane, McpMarketplaceSearchPaste,
};
use crate::media_preview::{
    ActiveRightPanel, IMAGE_PREVIEW_PANE_WIDTH_PX, ImagePreviewPanelCallbacks, RightDrawerLayout,
    RightPanelSlotState, available_workspace_width, render_image_preview_panel,
    resolve_right_drawer_layout, right_drawer_container,
};
use crate::mobile_pairing_view::{MobilePairingCallbacks, MobilePairingView, RevokeDeviceUpdate};
use crate::model_picker::{
    ModelSelection, PickerProvider, clamp_effort_for_model, parse_picker_providers_with_registry,
    resolve_selected_model,
};
use crate::new_session_modal::{
    NewSessionModal, NewSessionPaste, NewSessionSubmit, ProjectOption, format_conflict_feedback,
};
use crate::provider_accounts_view::{
    ProviderAccountSearchAction, ProviderAccountSearchState, ProviderAccountsViewState,
    ProviderSettingsAction, StatusBarQuotaMeter, StatusBarQuotaWindow,
    render_provider_accounts_settings_observed_with_search,
};
use crate::remote_attach::{
    MonotonicRevisionGuard, RemoteAttachFailure, RemoteAttachFailureStage, RemoteAttachProgress,
    RevisionStamp, StartupBootstrapOutcome,
};
use crate::reports_pane::{
    ReportProjectOption, ReportSessionOption, ReportsPane, ReportsPaneCallbacks, ReportsPaste,
    format_tokens_compact, format_usd, format_ymd, local_today_civil, local_tz_offset_minutes,
};
use crate::routine_modal::{RoutineModal, RoutineModalPaste, RoutineSavePayload};
use crate::schedule_pane::{SchedulePane, SchedulePaneCallbacks};
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks, SettingsPanePaste, SettingsTab};
use crate::setup_view::{
    SetupAction, SetupViewState, open_command_in_external_terminal, render_setup_body,
    should_auto_enter_setup,
};
use crate::studios_think_pane::{StudiosThinkCallbacks, StudiosThinkPane};
use crate::surface_state::SurfaceState;
use crate::task_pane::{
    BotSidebarItem, ProjectSidebarItem, ProjectTaskSidebarItem, RoomSidebarItem, SidebarCallbacks,
    SidebarSelection, TaskFilterPaste, TaskListPane, TaskRunItem, TaskSessionItem,
    normalize_session_title, project_live_status_badge,
};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, attach_blocked_tone, badge_for_card_state,
    badge_for_session_status, border, danger_pill_colors, motion, primary_action_style, radius,
    space, status_badge, status_pill, target_switcher, transparent, type_scale,
};
use crate::thread_pane::{
    ComposerPaste, THREAD_READING_MAX_WIDTH_PX, ThreadCopySelection, ThreadCutSelection,
    ThreadFindInChat, ThreadPane, ThreadSelectAll, can_interrupt_session,
};
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::{
    BotChatToolEventPayload, BotMentionCandidate, HoverPausableTimer, render_block_scroll_viewport,
    render_delete_blocker_banner, render_modal_scrim,
};

actions!(
    desk_app,
    [
        FocusTasks,
        FocusThread,
        FocusHome,
        FocusDiff,
        FocusInbox,
        FocusBots,
        FocusSearch,
        PickProject,
        PickRecipient,
        OpenSettings,
        ToggleSidebar,
        ToggleTheme,
        OpenWebUi,
        OpenNewSession,
        SelectPrevProject,
        SelectNextProject,
        ProviderAccountSearchPaste,
        CloseWindow,
        QuitApp
    ]
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CenterMode {
    Home,
    Setup,
    WorkspaceEmpty,
    Project,
    Confirm,
    Bots,
    Connections,
    Schedule,
    HealthStudio,
    Reports,
    Automations,
    FactoryIncidents,
    StudiosThink,
    Settings,
    AgentConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectTab {
    Chat,
    TasksPr,
    Qa,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectTaskItem {
    pub(crate) id: String,
    pub(crate) session_id: Option<String>,
    pub(crate) project_id: String,
    pub(crate) project_name: String,
    pub(crate) title: String,
    pub(crate) origin: String,
    pub(crate) status_key: String,
    pub(crate) is_card_state: bool,
    pub(crate) branch_or_worktree: Option<String>,
    pub(crate) af_run: Option<String>,
    pub(crate) af_request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectOverview {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) branch: Option<String>,
    pub(crate) is_af_managed: bool,
    pub(crate) held: bool,
    pub(crate) working_count: usize,
    pub(crate) merge_ready_count: usize,
    pub(crate) pending_confirm_count: usize,
    pub(crate) primary_session_id: Option<String>,
    pub(crate) tasks: Vec<ProjectTaskItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsPage {
    Native(SettingsTab),
    Flow,
    Usage,
    Bots,
    Connections,
}

struct SettingsLink {
    group: &'static str,
    title: &'static str,
    detail: &'static str,
    page: SettingsPage,
}

const SETTINGS_LINKS: &[SettingsLink] = &[
    SettingsLink {
        group: "개인 설정",
        title: "일반",
        detail: "테마와 색상, 대화 방식과 앱 정보",
        page: SettingsPage::Native(SettingsTab::General),
    },
    SettingsLink {
        group: "개인 설정",
        title: "알림과 음성",
        detail: "알림음, 받아쓰기, 음성 읽기와 이미지 생성",
        page: SettingsPage::Native(SettingsTab::Media),
    },
    SettingsLink {
        group: "개인 설정",
        title: "단축키",
        detail: "화면 이동, 패널과 작성기 키보드 조작",
        page: SettingsPage::Native(SettingsTab::Shortcuts),
    },
    SettingsLink {
        group: "작업 공간",
        title: "모델과 계정",
        detail: "기본 모델, 보조 모델, 프로바이더와 계정 추가",
        page: SettingsPage::Native(SettingsTab::Models),
    },
    SettingsLink {
        group: "작업 공간",
        title: "권한과 프로젝트",
        detail: "실행 권한, 프로젝트 환경, 시크릿과 GitHub",
        page: SettingsPage::Native(SettingsTab::Environment),
    },
    SettingsLink {
        group: "작업 공간",
        title: "봇 관리",
        detail: "프로필, 색상과 자동화",
        page: SettingsPage::Bots,
    },
    SettingsLink {
        group: "작업 공간",
        title: "작업 흐름과 에이전트",
        detail: "프로젝트 지침, 작업 단계, 팩토리와 예약 작업",
        page: SettingsPage::Flow,
    },
    SettingsLink {
        group: "작업 공간",
        title: "연결과 채널",
        detail: "MCP 서버, 도구와 메시지 수신",
        page: SettingsPage::Connections,
    },
    SettingsLink {
        group: "시스템",
        title: "사용량과 예산",
        detail: "리포트, 비용, 예산 알림과 CSV 내보내기",
        page: SettingsPage::Usage,
    },
    SettingsLink {
        group: "시스템",
        title: "기기와 업데이트",
        detail: "네트워크, 모바일 연결과 문제 해결 정보",
        page: SettingsPage::Native(SettingsTab::UpdatesNetwork),
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectDetail {
    Overview,
    Environment,
    Connections,
    Manager,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectPicker {
    Recipient,
    Switch,
    Environment,
}

fn reconcile_home_recipient(
    target: &mut ui_components::home_project_request::HomeProjectTarget,
    projects: &[&desk_protocol::Project],
) {
    if let Some(project) = projects.iter().find(|p| {
        p.id == target.project_id && target.target_epoch.as_deref() == Some(p.created_at.as_str())
    }) {
        target.project_name.clone_from(&project.name);
    }
}

async fn project_archive_entries(
    backend: Arc<BackendController>,
    project_id: String,
    generation: u64,
) -> Result<Vec<DirectoryEntry>, &'static str> {
    let client = backend
        .current_desk_client()
        .ok_or("Desk 서버에 연결한 뒤 보관함을 다시 여세요.")?;
    let mut entries = Vec::new();
    let mut cursors = HashSet::new();
    let mut cursor = None;
    loop {
        if backend.connection_generation() != generation {
            return Err("연결이 변경됐습니다. 보관함을 다시 여세요.");
        }
        let page_client = client.clone();
        let pid = project_id.clone();
        let page = backend.runtime.spawn(async move {
            page_client
                .archived_sessions_page(&pid, cursor.as_deref())
                .await
        });
        let (sessions, next) = page
            .await
            .map_err(|_| "보관함 조회가 중단됐습니다. 보관함을 다시 여세요.")?
            .map_err(
                |_| "보관한 대화를 불러오지 못했습니다. 연결을 확인하고 보관함을 다시 여세요.",
            )?;
        if backend.connection_generation() != generation {
            return Err("연결이 변경됐습니다. 보관함을 다시 여세요.");
        }
        entries.extend(sessions.into_iter().map(|session| {
            let title = session
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(session.purpose);
            DirectoryEntry {
                id: session.id,
                title: if title.trim().is_empty() {
                    "대화 세션".into()
                } else {
                    normalize_session_title(&title)
                },
                detail: format!(
                    "{} · {}",
                    session.provider,
                    session.archived_at.unwrap_or_default()
                ),
            }
        }));
        let Some(next) = next else {
            return Ok(entries);
        };
        if !cursors.insert(next.clone()) {
            return Err("보관함의 다음 페이지를 확인하지 못했습니다. 보관함을 다시 여세요.");
        }
        cursor = Some(next);
    }
}

fn project_directory(
    projects: &[desk_protocol::Project],
    picker: ProjectPicker,
) -> Vec<DirectoryEntry> {
    let mut active: Vec<_> = projects
        .iter()
        .filter(|p| p.archived_at.is_none())
        .collect();
    active.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut entries = Vec::with_capacity(active.len() + 1);
    if picker == ProjectPicker::Recipient {
        entries.push(DirectoryEntry {
            id: String::new(),
            title: "홈 전체".into(),
            detail: "총괄에게 요청".into(),
        });
    }
    entries.extend(active.into_iter().map(|p| {
        let group = if p.pinned { "고정" } else { "최근 변경" };
        DirectoryEntry {
            id: p.id.clone(),
            title: p.name.clone(),
            detail: format!("{group} · {}", p.path),
        }
    }));
    entries
}

use theme::SIDEBAR_WIDTH_PX;
const TOP_HEADER_HEIGHT_PX: f32 = 52.0;
const STATUS_BAR_HEIGHT_PX: f32 = 30.0;
const DIFF_PANE_WIDTH_PX: f32 = 380.0;

fn wrap_animated_right_drawer(
    center: gpui::Div,
    panel: gpui::AnyElement,
    layout: RightDrawerLayout,
    palette: &'static ThemePalette,
    side_anim_id: &'static str,
    stacked_anim_id: &'static str,
    side_start_ratio: f32,
) -> gpui::Div {
    let drawer_slot = match layout {
        RightDrawerLayout::Side { width_px } => div()
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .overflow_hidden()
            .child(panel)
            .with_animation(
                side_anim_id,
                Animation::new(motion::DUR_3).with_easing(motion::spring_ease_out),
                move |this, delta| {
                    let factor = side_start_ratio + (1.0 - side_start_ratio) * delta;
                    this.w(px(width_px * factor)).opacity(0.35 + 0.65 * delta)
                },
            )
            .into_any_element(),
        RightDrawerLayout::Stacked { height_ratio } => div()
            .w_full()
            .h(gpui::relative(height_ratio))
            .min_h_0()
            .flex_shrink_0()
            .overflow_hidden()
            .border_t_1()
            .border_color(crate::theme::panel_border(palette, false))
            .child(panel)
            .with_animation(
                stacked_anim_id,
                Animation::new(motion::DUR_3).with_easing(motion::spring_ease_out),
                |this, delta| this.opacity(0.35 + 0.65 * delta),
            )
            .into_any_element(),
    };
    right_drawer_container(center, drawer_slot, layout)
}
const MAX_SESSION_USAGE_CACHE_ENTRIES: usize = 64;
const MAX_AF_COMPOSITIONS_CACHE_ENTRIES: usize = 24;
const MAX_QA_VERDICTS_CACHE_ENTRIES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusBarWidthTier {
    Wide,
    Medium,
    Narrow,
}

impl StatusBarWidthTier {
    fn from_width(width_px: f32) -> Self {
        if width_px >= 1180.0 {
            Self::Wide
        } else if width_px >= 880.0 {
            Self::Medium
        } else {
            Self::Narrow
        }
    }
}

fn status_bar_meter_windows(
    meter: &StatusBarQuotaMeter,
) -> impl Iterator<Item = &StatusBarQuotaWindow> {
    let first = meter
        .windows
        .iter()
        .find(|w| crate::ui_components::quota_period_name(&w.window_id).0 == 0)
        .or(meter.primary_window.as_ref());
    first
        .into_iter()
        .chain(meter.windows.iter().filter(move |w| {
            (w.is_limited || w.is_warning)
                && first.is_none_or(|first| first.window_id != w.window_id)
        }))
}

fn format_status_bar_window_label(
    win: &StatusBarQuotaWindow,
    index: usize,
    tier: StatusBarWidthTier,
) -> String {
    if tier == StatusBarWidthTier::Wide && index == 0 && win.remaining_percent.is_some() {
        win.window_label_ko.clone()
    } else {
        win.window_label_ko.trim_end_matches(" 남음").to_string()
    }
}

fn status_bar_window_tone_color(win: &StatusBarQuotaWindow, palette: &ThemePalette) -> u32 {
    if win.is_limited {
        palette.failed
    } else if win.is_warning {
        palette.needs
    } else if win.remaining_percent.is_none() {
        palette.text_tertiary
    } else {
        palette.done
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusBarUsagePillContent {
    label: String,
    has_data: bool,
}

fn format_status_bar_usage_pill(
    center_mode: CenterMode,
    active_session_id: Option<&str>,
    session_usage: Option<&UsageSessionSummary>,
    today_usage: Option<&TokenCountsSummary>,
    width_tier: StatusBarWidthTier,
) -> StatusBarUsagePillContent {
    if center_mode == CenterMode::Project && active_session_id.is_some() {
        if let Some(su) = session_usage {
            let tokens = format_tokens_compact(su.totals.total_tokens);
            let cost = format_usd(su.totals.cost_usd);
            let label = if width_tier == StatusBarWidthTier::Narrow {
                format!("{tokens} · {cost}")
            } else {
                format!("세션 {tokens} · {cost}")
            };
            return StatusBarUsagePillContent {
                label,
                has_data: true,
            };
        }
        return StatusBarUsagePillContent {
            label: if width_tier == StatusBarWidthTier::Narrow {
                "세션 · 리포트".to_string()
            } else {
                "사용량 · 리포트".to_string()
            },
            has_data: false,
        };
    }

    if let Some(totals) = today_usage {
        let tokens = format_tokens_compact(totals.total_tokens);
        let cost = format_usd(totals.cost_usd);
        let label = if width_tier == StatusBarWidthTier::Narrow {
            format!("오늘 {cost}")
        } else {
            format!("오늘 {tokens} · {cost}")
        };
        return StatusBarUsagePillContent {
            label,
            has_data: true,
        };
    }

    StatusBarUsagePillContent {
        label: "사용량 · 리포트".to_string(),
        has_data: false,
    }
}

fn has_unread_confirm_notifications(confirm_count: usize, open_items: &[InboxItemView]) -> bool {
    confirm_count > 0 || open_items.iter().any(InboxItemView::is_open)
}

fn apply_account_search_action(
    state: &mut ProviderAccountSearchState,
    action: ProviderAccountSearchAction,
) -> bool {
    match action {
        ProviderAccountSearchAction::FocusSearch => true,
        ProviderAccountSearchAction::SetQuery(query) => {
            state.set_query(query);
            false
        }
        ProviderAccountSearchAction::ClearQuery => {
            state.clear();
            false
        }
    }
}

fn estimate_latest_turn_context_tokens(current: &UsageSessionSummary) -> Option<u64> {
    current
        .latest_turn_context_tokens
        .filter(|&tokens| tokens > 0)
}

#[derive(Debug, Default)]
struct BoundedSessionUsageCache {
    entries: HashMap<String, UsageSessionSummary>,
    latest_turn_context: HashMap<String, u64>,
    order: VecDeque<String>,
    max_entries: usize,
}

impl BoundedSessionUsageCache {
    fn new(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            latest_turn_context: HashMap::new(),
            order: VecDeque::new(),
            max_entries: max_entries.max(1),
        }
    }

    fn get(&self, session_id: &str) -> Option<&UsageSessionSummary> {
        self.entries.get(session_id)
    }

    fn latest_context_tokens(&self, session_id: &str) -> Option<u64> {
        self.latest_turn_context.get(session_id).copied()
    }

    fn insert(&mut self, session_id: String, summary: UsageSessionSummary) {
        let estimated = estimate_latest_turn_context_tokens(&summary);
        self.order.retain(|id| id != &session_id);
        self.order.push_back(session_id.clone());
        if let Some(tokens) = estimated {
            self.latest_turn_context.insert(session_id.clone(), tokens);
        } else {
            self.latest_turn_context.remove(&session_id);
        }
        self.entries.insert(session_id, summary);
        while self.entries.len() > self.max_entries {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
                self.latest_turn_context.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn prune_missing(&mut self, valid_ids: &HashSet<String>) {
        self.entries.retain(|id, _| valid_ids.contains(id));
        self.latest_turn_context
            .retain(|id, _| valid_ids.contains(id));
        self.order.retain(|id| valid_ids.contains(id));
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SecondaryHydrationTracker {
    qa_hydrated_scope: Option<(Option<String>, Option<String>)>,
    qa_dirty: bool,
    connections_hydrated: bool,
    mcp_marketplace_hydrated: bool,
    bots_dirty: bool,
    pending_diff_session_id: Option<String>,
}

impl SecondaryHydrationTracker {
    fn needs_qa_hydration(&self, project_id: &Option<String>, af_run: &Option<String>) -> bool {
        self.qa_dirty
            || af_run.is_some()
            || self.qa_hydrated_scope.as_ref() != Some(&(project_id.clone(), af_run.clone()))
    }

    fn mark_qa_hydrated(&mut self, project_id: Option<String>, af_run: Option<String>) {
        self.qa_hydrated_scope = Some((project_id, af_run));
        self.qa_dirty = false;
    }

    fn should_apply_qa_requests(
        &self,
        project_id: &Option<String>,
        af_run: &Option<String>,
    ) -> bool {
        self.qa_hydrated_scope
            .as_ref()
            .is_some_and(|(active_pid, active_run)| {
                active_pid == project_id && active_run == af_run
            })
    }

    fn should_hydrate_qa_now(center_mode: CenterMode, project_tab: ProjectTab) -> bool {
        center_mode == CenterMode::Bots
            || (center_mode == CenterMode::Project && project_tab == ProjectTab::Qa)
    }
}

fn resolve_qa_result_updated_scope(
    hydration: &mut SecondaryHydrationTracker,
    center_mode: CenterMode,
    project_tab: ProjectTab,
    active_project_id: &Option<String>,
    active_qa_run: &Option<String>,
    event_project_id: &Option<String>,
    event_af_run: &str,
) -> Option<(Option<String>, Option<String>)> {
    if !SecondaryHydrationTracker::should_hydrate_qa_now(center_mode, project_tab) {
        hydration.qa_dirty = true;
        return None;
    }
    if center_mode == CenterMode::Bots {
        hydration.mark_qa_hydrated(None, None);
        return Some((None, None));
    }
    let current_scope = match hydration.qa_hydrated_scope.as_ref() {
        Some((Some(pid), run))
            if active_project_id.is_none()
                || active_project_id.as_deref() == Some(pid.as_str()) =>
        {
            (Some(pid.clone()), run.clone())
        }
        _ => (active_project_id.clone(), active_qa_run.clone()),
    };
    if let Some(ev_pid) = event_project_id.as_deref()
        && current_scope.0.as_deref() != Some(ev_pid)
    {
        hydration.qa_dirty = true;
        return None;
    }
    if let Some(cur_run) = current_scope.1.as_deref()
        && cur_run != event_af_run
    {
        hydration.qa_dirty = true;
        return None;
    }
    hydration.mark_qa_hydrated(current_scope.0.clone(), current_scope.1.clone());
    Some(current_scope)
}

impl SecondaryHydrationTracker {
    fn should_hydrate_connections_now(center_mode: CenterMode, show_connect_wizard: bool) -> bool {
        show_connect_wizard
            || matches!(
                center_mode,
                CenterMode::Connections | CenterMode::Settings | CenterMode::Bots
            )
    }

    fn should_hydrate_mcp_marketplace_now(center_mode: CenterMode) -> bool {
        center_mode == CenterMode::Settings
    }

    fn should_hydrate_diff_now(diff_open: bool, bench_enabled: bool) -> bool {
        diff_open || bench_enabled
    }

    fn should_fetch_bot_scope_in_background(
        center_mode: CenterMode,
        active_bot_id: Option<&str>,
        target_bot_id: &str,
    ) -> bool {
        center_mode == CenterMode::Bots
            && active_bot_id.is_none_or(|active| active == target_bot_id)
    }

    fn should_fetch_project_compositions(
        center_mode: CenterMode,
        active_project_id: Option<&str>,
        modal_open: bool,
        target_project_id: &str,
    ) -> bool {
        modal_open
            || (center_mode == CenterMode::Project && active_project_id == Some(target_project_id))
    }
}

fn cap_af_compositions_cache(
    cache: &mut HashMap<String, desk_protocol::AfCompositionListResponse>,
    projects: &[ProjectOverview],
) {
    let valid: HashSet<&str> = projects.iter().map(|p| p.id.as_str()).collect();
    cache.retain(|pid, _| valid.contains(pid.as_str()));
    while cache.len() > MAX_AF_COMPOSITIONS_CACHE_ENTRIES {
        if let Some(key) = cache.keys().next().cloned() {
            cache.remove(&key);
        } else {
            break;
        }
    }
}

fn should_update_status_bar_today_usage(
    project_id: Option<&str>,
    req_from: Option<&str>,
    req_to: Option<&str>,
    report: &UsageReportResponse,
    today: &str,
) -> bool {
    project_id.is_none()
        && req_from == Some(today)
        && req_to == Some(today)
        && report.from == today
        && report.to == today
}

fn should_update_status_bar_session_usage(req_from: Option<&str>, req_to: Option<&str>) -> bool {
    req_from.is_none() && req_to.is_none()
}

fn cap_qa_verdicts_cache(cache: &mut HashMap<String, OverallQaVerdict>) {
    while cache.len() > MAX_QA_VERDICTS_CACHE_ENTRIES {
        if let Some(key) = cache.keys().next().cloned() {
            cache.remove(&key);
        } else {
            break;
        }
    }
}

struct ProviderAccountSearchInput {
    pub focus_handle: FocusHandle,
    composer: ComposerBuffer,
    theme_mode: ThemeMode,
    bounds: Option<Bounds<Pixels>>,
    caret_x: Option<Pixels>,
    on_query_change: Arc<dyn Fn(String) + Send + Sync>,
    on_clear: Arc<dyn Fn() + Send + Sync>,
}

impl ProviderAccountSearchInput {
    fn new(
        cx: &mut Context<Self>,
        on_query_change: Arc<dyn Fn(String) + Send + Sync>,
        on_clear: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            composer: ComposerBuffer::new(),
            theme_mode: ThemeMode::Dark,
            bounds: None,
            caret_x: None,
            on_query_change,
            on_clear,
        }
    }

    fn set_theme(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
    }

    fn sync_query(&mut self, query: &str) {
        if self.composer.text() != query {
            self.composer = ComposerBuffer::new();
            if !query.is_empty() {
                self.composer.replace_text_in_range(None, query);
            }
        }
    }

    fn emit_query_change(&self) {
        (self.on_query_change)(self.composer.text().to_string());
    }

    fn on_paste(
        &mut self,
        _: &ProviderAccountSearchPaste,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        let single = text.replace(['\r', '\n'], "");
        self.composer.replace_text_in_range(None, &single);
        self.emit_query_change();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        if primary && key.eq_ignore_ascii_case("v") {
            self.on_paste(&ProviderAccountSearchPaste, window, cx);
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("a") {
            self.composer.select_all();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("c") {
            cx.write_to_clipboard(ClipboardItem::new_string(self.composer.text().to_string()));
            cx.stop_propagation();
            return;
        }
        if self.composer.is_composing() {
            return;
        }

        match key {
            "backspace" => {
                self.composer.backspace();
                self.emit_query_change();
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                self.composer.delete();
                self.emit_query_change();
                cx.notify();
                cx.stop_propagation();
            }
            "left" => {
                self.composer.move_left();
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.composer.move_right();
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.composer.move_home();
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.composer.move_end();
                cx.notify();
                cx.stop_propagation();
            }
            "escape" => {
                if !self.composer.text().is_empty() {
                    self.composer = ComposerBuffer::new();
                    (self.on_clear)();
                }
                window.blur();
                cx.notify();
                cx.stop_propagation();
            }
            _ => {
                if let Some(ch) = &event.keystroke.key_char
                    && !mods.control
                    && !mods.platform
                    && !mods.alt
                    && !ch.chars().all(|c| c.is_control())
                {
                    let clean = ch.replace(['\r', '\n'], "");
                    self.composer.replace_text_in_range(None, &clean);
                    self.emit_query_change();
                    cx.notify();
                    cx.stop_propagation();
                }
            }
        }
    }
}

impl Focusable for ProviderAccountSearchInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for ProviderAccountSearchInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.composer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.composer.unmark_text();
        self.emit_query_change();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        self.composer.replace_text_in_range(range_utf16, &single);
        self.emit_query_change();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        self.composer.replace_and_mark_text_in_range(
            range_utf16,
            &single,
            new_selected_range_utf16,
        );
        self.emit_query_change();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.bounds.unwrap_or(element_bounds);
        let x = self.caret_x.unwrap_or_else(|| base.left() + px(8.0));
        Some(Bounds::new(
            Point::new(x, base.top() + px(4.0)),
            size(px(2.0), px(16.0)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct ProviderAccountSearchHook {
    entity: Entity<ProviderAccountSearchInput>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_focused: bool,
}

impl IntoElement for ProviderAccountSearchHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ProviderAccountSearchHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(if self.is_focused { 22.0 } else { 1.0 }).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if !self.is_focused {
            self.entity.update(cx, |input, _| {
                input.bounds = Some(bounds);
                input.caret_x = Some(bounds.left());
            });
            return None;
        }
        let display: SharedString = if self.text.is_empty() {
            "검색어 입력 중… (Esc로 닫기)".into()
        } else {
            self.text.clone().into()
        };
        let color = rgb(if self.text.is_empty() {
            self.palette.text_tertiary
        } else {
            self.palette.text_primary
        });
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color: color.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.text_primary).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(1.5),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color: color.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color: color.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(11.0), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(8.0) + shaped.x_for_index(cursor_utf8);
        self.entity.update(cx, |input, _| {
            input.bounds = Some(bounds);
            input.caret_x = Some(caret_x);
        });
        Some(shaped)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.is_focused {
            return;
        }
        let focus_handle = self.entity.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.entity.clone()),
            cx,
        );
        if let Some(line) = prepaint.take() {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let origin = Point::new(bounds.left() + px(8.0), bounds.top() + px(3.0));
                let _ = line.paint(origin, px(15.0), window, cx);
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(line.len())
                };
                let caret_x = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(Point::new(caret_x, origin.y), size(px(1.5), px(14.0))),
                    rgb(self.palette.term_cursor),
                ));
            });
        }
    }
}

impl Render for ProviderAccountSearchInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window) && window.is_window_active();
        let palette = ThemePalette::for_mode(self.theme_mode);
        let text = self.composer.text().to_string();
        let selected = self.composer.selected_text_range_utf16();
        let marked = self.composer.marked_text_range_utf16();
        div()
            .id("provider-account-search-input-host")
            .key_context("ProviderAccountSearchInput")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .when(is_focused, |d| {
                d.rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.tint_border(palette.running))
            })
            .child(ProviderAccountSearchHook {
                entity: cx.entity().clone(),
                palette,
                text,
                selected,
                marked,
                is_focused,
            })
    }
}

type PendingProjectTaskSlot = Arc<Mutex<Option<(String, Option<String>)>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingDeleteConfirm {
    Project {
        project_id: String,
        project_name: String,
        is_af_managed: bool,
        workspace_count: usize,
    },
    Task {
        project_id: String,
        session_id: String,
        task_title: String,
    },
    Bot {
        bot_id: String,
        bot_name: String,
    },
}

fn count_project_workspaces(project: &ProjectOverview) -> usize {
    let mut distinct_sessions = HashSet::new();
    for task in &project.tasks {
        if let Some(sid) = task
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            distinct_sessions.insert(sid);
        }
    }
    if let Some(primary) = project
        .primary_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        distinct_sessions.insert(primary);
    }
    if !distinct_sessions.is_empty() {
        distinct_sessions.len()
    } else {
        project.tasks.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DeleteConfirmBackendAction {
    RemoveProject {
        project_id: String,
        is_af_managed: bool,
    },
    ArchiveSession {
        project_id: String,
        session_id: String,
    },
    DeleteBot {
        bot_id: String,
    },
}

fn resolve_delete_confirm_action(confirm: PendingDeleteConfirm) -> DeleteConfirmBackendAction {
    match confirm {
        PendingDeleteConfirm::Project {
            project_id,
            is_af_managed,
            ..
        } => DeleteConfirmBackendAction::RemoveProject {
            project_id,
            is_af_managed,
        },
        PendingDeleteConfirm::Task {
            project_id,
            session_id,
            ..
        } => DeleteConfirmBackendAction::ArchiveSession {
            project_id,
            session_id,
        },
        PendingDeleteConfirm::Bot { bot_id, .. } => {
            DeleteConfirmBackendAction::DeleteBot { bot_id }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeleteConfirmDialogCopy {
    pub(crate) title: &'static str,
    pub(crate) body: String,
    pub(crate) secondary_body: Option<String>,
    pub(crate) highlight_range: std::ops::Range<usize>,
    pub(crate) confirm_label: &'static str,
}

pub(crate) fn build_delete_confirm_copy(confirm: &PendingDeleteConfirm) -> DeleteConfirmDialogCopy {
    const PREFIX: &str = "이 작업은 ";
    match confirm {
        PendingDeleteConfirm::Project {
            project_name,
            workspace_count,
            ..
        } => {
            let target = if project_name.trim().is_empty() {
                "프로젝트"
            } else {
                project_name.as_str()
            };
            let suffix =
                "을(를) AgentFlow에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.";
            let start = PREFIX.len();
            let end = start + target.len();
            let secondary_body = if *workspace_count > 0 {
                Some(format!(
                    "이 프로젝트의 작업 {workspace_count}개도 AgentFlow에서 제거됩니다."
                ))
            } else {
                None
            };
            DeleteConfirmDialogCopy {
                title: "프로젝트 제거",
                body: format!("{PREFIX}{target}{suffix}"),
                secondary_body,
                highlight_range: start..end,
                confirm_label: "제거",
            }
        }
        PendingDeleteConfirm::Task { task_title, .. } => {
            let target = if task_title.trim().is_empty() {
                "새 작업"
            } else {
                task_title.as_str()
            };
            let suffix = " 대화만 삭제합니다. 파일은 디스크에 그대로 남아 있습니다.";
            let start = PREFIX.len();
            let end = start + target.len();
            DeleteConfirmDialogCopy {
                title: "대화 삭제",
                body: format!("{PREFIX}{target}{suffix}"),
                secondary_body: None,
                highlight_range: start..end,
                confirm_label: "삭제",
            }
        }
        PendingDeleteConfirm::Bot { bot_name, .. } => {
            let target = if bot_name.trim().is_empty() {
                "봇"
            } else {
                bot_name.as_str()
            };
            let suffix =
                "을(를) 활성 봇 목록에서 삭제합니다. 연결된 멘션 후보에서도 함께 제거됩니다.";
            let start = PREFIX.len();
            let end = start + target.len();
            DeleteConfirmDialogCopy {
                title: "봇을 삭제할까요?",
                body: format!("{PREFIX}{target}{suffix}"),
                secondary_body: None,
                highlight_range: start..end,
                confirm_label: "삭제",
            }
        }
    }
}

fn prune_pending_delete_confirm(
    pending: &mut Option<PendingDeleteConfirm>,
    projects: &[ProjectOverview],
) -> bool {
    let keep = match pending.as_ref() {
        None => return false,
        Some(PendingDeleteConfirm::Project { project_id, .. }) => {
            projects.iter().any(|p| p.id == *project_id)
        }
        Some(PendingDeleteConfirm::Task {
            project_id,
            session_id,
            ..
        }) => projects.iter().any(|p| {
            p.id == *project_id
                && p.tasks
                    .iter()
                    .any(|t| t.session_id.as_deref() == Some(session_id.as_str()))
        }),
        Some(PendingDeleteConfirm::Bot { .. }) => true,
    };
    if keep {
        false
    } else {
        *pending = None;
        true
    }
}

fn prune_pending_bot_delete_confirm(
    pending: &mut Option<PendingDeleteConfirm>,
    bot_ids: &[&str],
) -> bool {
    let keep = match pending.as_ref() {
        Some(PendingDeleteConfirm::Bot { bot_id, .. }) => bot_ids.contains(&bot_id.as_str()),
        _ => return false,
    };
    if keep {
        false
    } else {
        *pending = None;
        true
    }
}

#[derive(Debug, Clone)]
struct ProjectDeleteBlockerBannerState {
    project_id: String,
    project_name: String,
    is_af_managed: bool,
    blocker: ProjectRemoveBlocker,
    retrying: bool,
    timer: HoverPausableTimer,
}

fn resolve_account_id_for_provider(
    registry: &desk_protocol::ProviderRegistry,
    accounts: &[ProviderAccountWithStatus],
    provider: Option<&str>,
    preferred_account_id: Option<&str>,
) -> Option<String> {
    let target_provider = provider
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| registry.normalize_or_raw(p));

    if let Some(pref_id) = preferred_account_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        && let Some(matched) = accounts.iter().find(|item| {
            item.account.id == pref_id
                && item.account.enabled
                && item.account.archived_at.is_none()
                && target_provider.as_deref().is_none_or(|p| {
                    registry
                        .normalize_or_raw(&item.account.provider_kind)
                        .eq_ignore_ascii_case(p)
                })
        })
    {
        return Some(matched.account.id.clone());
    }

    let target_provider = target_provider?;
    accounts
        .iter()
        .filter(|item| {
            item.account.enabled
                && item.account.archived_at.is_none()
                && registry
                    .normalize_or_raw(&item.account.provider_kind)
                    .eq_ignore_ascii_case(&target_provider)
        })
        .min_by_key(|item| {
            (
                item.status.cooldown_until.is_some(),
                !matches!(
                    item.status.auth_state,
                    AccountAuthState::Ready | AccountAuthState::Expiring
                ),
                item.account.priority,
            )
        })
        .map(|item| item.account.id.clone())
}

#[derive(Debug, Clone)]
pub(crate) struct SessionModelMeta {
    pub(crate) role: String,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) account_id: Option<String>,
    pub(crate) project_id: Option<String>,
    pub(crate) cwd: String,
    pub(crate) branch: Option<String>,
    pub(crate) worktree_path: Option<String>,
    pub(crate) status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionModelContext {
    provider: String,
    model: Option<String>,
    effort: Option<String>,
    account_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingSessionArchiveRollback {
    prev_center_mode: CenterMode,
    prev_last_workspace_mode: CenterMode,
    prev_active_project_id: Option<String>,
    prev_active_session_id: Option<String>,
    prev_diff_open: bool,
    post_center_mode: CenterMode,
    post_active_project_id: Option<String>,
    post_active_session_id: Option<String>,
}

impl PendingSessionArchiveRollback {
    fn should_restore_workspace(
        &self,
        current_center_mode: CenterMode,
        current_active_project_id: Option<&str>,
        current_active_session_id: Option<&str>,
    ) -> bool {
        self.post_center_mode == current_center_mode
            && self.post_active_project_id.as_deref() == current_active_project_id
            && self.post_active_session_id.as_deref() == current_active_session_id
    }
}

pub(crate) fn normalize_session_provider_id(
    registry: &desk_protocol::ProviderRegistry,
    id: &str,
) -> String {
    registry.normalize_or_raw(id)
}

pub(crate) fn resolve_session_model_patch(
    registry: &desk_protocol::ProviderRegistry,
    current_provider: Option<&str>,
    selection: &ModelSelection,
    accounts: &[ProviderAccountWithStatus],
) -> (Option<String>, Option<Option<String>>) {
    let next_norm = normalize_session_provider_id(registry, &selection.provider);
    let same_provider = current_provider
        .map(|raw| normalize_session_provider_id(registry, raw))
        .is_some_and(|curr| !curr.is_empty() && curr.eq_ignore_ascii_case(&next_norm));
    if same_provider {
        (None, None)
    } else {
        let account_id =
            resolve_account_id_for_provider(registry, accounts, Some(&next_norm), None);
        (Some(next_norm), Some(account_id))
    }
}

fn has_bot_mention_token(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'@'
            && (idx == 0 || bytes[idx - 1].is_ascii_whitespace())
            && text[idx + 1..]
                .chars()
                .next()
                .is_some_and(|ch| !ch.is_whitespace())
        {
            return true;
        }
    }
    false
}

fn resolve_send_message_model_selection(
    registry: &desk_protocol::ProviderRegistry,
    accounts: &[ProviderAccountWithStatus],
    picker_providers: &[PickerProvider],
    selection: &ModelSelection,
    session_context: Option<&SessionModelContext>,
    explicit_override: bool,
    message_text: &str,
) -> Option<desk_protocol::SendMessageModelSelection> {
    let provider = normalize_session_provider_id(registry, &selection.provider);
    if !matches!(provider.as_str(), "claude" | "codex" | "agy") {
        return None;
    }
    let picker_provider = picker_providers
        .iter()
        .find(|p| normalize_session_provider_id(registry, &p.id).eq_ignore_ascii_case(&provider))?;
    if picker_provider
        .discovery_status
        .as_deref()
        .is_some_and(|status| status != "live")
    {
        return None;
    }
    let opt = resolve_selected_model(picker_provider, selection.model.as_deref())?;
    if opt.description.as_deref() == Some("사용자 지정 모델") {
        return None;
    }
    let model = opt
        .resolved_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(opt.id.as_str())
        .to_string();
    let effort = if opt.efforts.is_empty() {
        None
    } else {
        clamp_effort_for_model(
            picker_provider,
            Some(opt.id.as_str()),
            selection.effort.as_deref(),
        )
    };
    let same_provider = session_context.is_some_and(|ctx| {
        normalize_session_provider_id(registry, &ctx.provider).eq_ignore_ascii_case(&provider)
    });
    if let Some(ctx) = session_context {
        let same_model = match ctx
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(curr) => {
                curr == model || curr == opt.id || opt.resolved_id.as_deref() == Some(curr)
            }
            None => opt.is_default,
        };
        let same_effort = ctx
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            == effort.as_deref();
        if same_provider && same_model && same_effort {
            let needs_mention_override = explicit_override && has_bot_mention_token(message_text);
            if !needs_mention_override {
                return None;
            }
        }
    }
    let configured_for_provider: Vec<&ProviderAccountWithStatus> = accounts
        .iter()
        .filter(|item| {
            registry
                .normalize_or_raw(&item.account.provider_kind)
                .eq_ignore_ascii_case(&provider)
        })
        .collect();
    let has_host_subscription = configured_for_provider.iter().any(|item| {
        item.account.auth_mode == desk_protocol::ProviderAccountAuthMode::SubscriptionCli
            && item.account.profile_isolation == desk_protocol::ProfileIsolation::HostDefault
    });
    let host_id = format!("host:{provider}");
    let account_id = if same_provider {
        match session_context.and_then(|ctx| ctx.account_id.as_deref()) {
            Some(curr_acct) => configured_for_provider
                .iter()
                .copied()
                .find(|item| {
                    item.account.id == curr_acct
                        && item.account.auth_mode
                            == desk_protocol::ProviderAccountAuthMode::SubscriptionCli
                        && item.account.enabled
                        && item.account.archived_at.is_none()
                })
                .map(|item| item.account.id.clone())?,
            None => {
                if !has_host_subscription && accounts.iter().all(|item| item.account.id != host_id)
                {
                    host_id
                } else {
                    return None;
                }
            }
        }
    } else {
        let active_sub_account = configured_for_provider
            .iter()
            .copied()
            .filter(|item| {
                item.account.auth_mode == desk_protocol::ProviderAccountAuthMode::SubscriptionCli
                    && item.account.enabled
                    && item.account.archived_at.is_none()
            })
            .min_by_key(|item| {
                (
                    item.status.cooldown_until.is_some(),
                    !matches!(
                        item.status.auth_state,
                        AccountAuthState::Ready | AccountAuthState::Expiring
                    ),
                    item.account.priority,
                )
            })
            .map(|item| item.account.id.clone());
        if let Some(id) = active_sub_account {
            id
        } else if !has_host_subscription && accounts.iter().all(|item| item.account.id != host_id) {
            host_id
        } else {
            return None;
        }
    };
    Some(desk_protocol::SendMessageModelSelection {
        provider: Some(provider),
        model,
        effort,
        account_id,
    })
}

fn is_session_hidden_from_workspace(
    archived_at: Option<&str>,
    session_id: &str,
    pending_archiving: &HashSet<String>,
) -> bool {
    archived_at.is_some() || pending_archiving.contains(session_id)
}

fn begin_optimistic_session_archive(
    pending_archiving: &mut HashSet<String>,
    projects: &mut [ProjectOverview],
    project_id: &str,
    session_id: &str,
) -> Option<String> {
    pending_archiving.insert(session_id.to_string());
    for project in projects.iter_mut() {
        if project.id == project_id {
            project
                .tasks
                .retain(|t| t.session_id.as_deref() != Some(session_id));
            if project.primary_session_id.as_deref() == Some(session_id) {
                project.primary_session_id =
                    project.tasks.iter().find_map(|t| t.session_id.clone());
            }
        }
    }
    next_session_for_project(projects, project_id, Some(session_id))
}

fn finish_session_archive(
    pending_archiving: &mut HashSet<String>,
    session_id: &str,
    succeeded: bool,
) -> bool {
    pending_archiving.remove(session_id);
    !succeeded
}

#[derive(Clone)]
pub(crate) struct ConfirmedSessionModelPatch<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) patch_gen: u64,
    pub(crate) provider: &'a str,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) account_id: Option<String>,
}

pub(crate) fn apply_session_model_patch_confirmed(
    registry: &desk_protocol::ProviderRegistry,
    pending: &mut HashMap<String, (u64, ModelSelection)>,
    sessions_meta: &mut HashMap<String, SessionModelMeta>,
    session_providers: &mut HashMap<String, String>,
    confirmed: ConfirmedSessionModelPatch<'_>,
) -> bool {
    let normalized_provider = normalize_session_provider_id(registry, confirmed.provider);
    let is_latest_gen = pending
        .get(confirmed.session_id)
        .is_some_and(|(gen_id, _)| *gen_id == confirmed.patch_gen);
    if is_latest_gen {
        pending.remove(confirmed.session_id);
    }
    let has_newer_pending = pending.contains_key(confirmed.session_id);
    if !has_newer_pending {
        if let Some(meta) = sessions_meta.get_mut(confirmed.session_id) {
            if !normalized_provider.is_empty() {
                meta.provider = normalized_provider.clone();
            }
            meta.model = confirmed.model;
            meta.effort = confirmed.effort;
            meta.account_id = confirmed.account_id;
        }
        if !normalized_provider.is_empty() {
            session_providers.insert(confirmed.session_id.to_string(), normalized_provider);
        }
    }
    is_latest_gen
}

pub(crate) fn apply_session_model_patch_failed(
    registry: &desk_protocol::ProviderRegistry,
    pending: &mut HashMap<String, (u64, ModelSelection)>,
    sessions_meta: &HashMap<String, SessionModelMeta>,
    session_providers: &mut HashMap<String, String>,
    session_id: &str,
    patch_gen: u64,
) -> bool {
    let is_latest_gen = pending
        .get(session_id)
        .is_some_and(|(gen_id, _)| *gen_id == patch_gen);
    if !is_latest_gen {
        return false;
    }
    pending.remove(session_id);
    if let Some(meta) = sessions_meta.get(session_id) {
        let prev_provider = normalize_session_provider_id(registry, &meta.provider);
        if prev_provider.is_empty() {
            session_providers.remove(session_id);
        } else {
            session_providers.insert(session_id.to_string(), prev_provider);
        }
    } else {
        session_providers.remove(session_id);
    }
    true
}

pub(crate) fn apply_turn_failure_auth_expiry(
    accounts: &mut ProviderAccountsViewState,
    provider: &str,
    error_code: Option<&str>,
) -> bool {
    let is_auth_required = error_code
        .map(str::trim)
        .is_some_and(|code| code.eq_ignore_ascii_case(working_card::AUTH_REQUIRED_ERROR_CODE));
    let trimmed_provider = provider.trim();
    if !is_auth_required || trimmed_provider.is_empty() {
        return false;
    }
    accounts.mark_provider_auth_expired(trimmed_provider);
    true
}

pub(crate) type PendingAuthExpiredSessions = HashMap<String, HashSet<String>>;

pub(crate) fn record_provider_recovery_on_pending(
    accounts: &ProviderAccountsViewState,
    pending_auth_expired_sessions: &mut PendingAuthExpiredSessions,
    provider: &str,
) {
    let norm = accounts.registry.normalize_or_raw(provider);
    if norm.is_empty() {
        return;
    }
    for recovered in pending_auth_expired_sessions.values_mut() {
        recovered.insert(norm.clone());
    }
}

pub(crate) fn settle_pending_auth_expired_session(
    accounts: &mut ProviderAccountsViewState,
    recovered_since_pending: &HashSet<String>,
    provider: &str,
) -> bool {
    let norm = accounts.registry.normalize_or_raw(provider);
    if recovered_since_pending.contains(&norm) {
        return false;
    }
    apply_turn_failure_auth_expiry(
        accounts,
        provider,
        Some(working_card::AUTH_REQUIRED_ERROR_CODE),
    )
}

pub(crate) fn clear_recovered_provider_auth_expiry(
    accounts: &mut ProviderAccountsViewState,
    pending_auth_expired_sessions: &mut PendingAuthExpiredSessions,
    status: &desk_protocol::SetupStatusResponse,
) {
    for check in &status.checks {
        if check.state == desk_protocol::SetupCheckState::Ok && check.logged_in == Some(true) {
            accounts.clear_provider_auth_expired(&check.id);
            record_provider_recovery_on_pending(accounts, pending_auth_expired_sessions, &check.id);
        }
    }
}

pub(crate) fn probe_recovery_recheck_account(
    probe_request: Option<u64>,
    probing_account_id: Option<&str>,
    request: u64,
    is_latest: bool,
    succeeded: bool,
) -> Option<String> {
    if !succeeded || !is_latest || probe_request != Some(request) {
        return None;
    }
    probing_account_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

pub(crate) fn apply_probed_account_recovery(
    accounts: &mut ProviderAccountsViewState,
    pending_auth_expired_sessions: &mut PendingAuthExpiredSessions,
    refreshed: &[desk_protocol::ProviderAccountWithStatus],
    probed_account_id: &str,
) -> bool {
    let Some(entry) = refreshed.iter().find(|entry| {
        entry.account.id == probed_account_id
            && entry.account.enabled
            && entry.status.auth_state == desk_protocol::AccountAuthState::Ready
    }) else {
        return false;
    };
    accounts.clear_provider_auth_expired(&entry.account.provider_kind);
    record_provider_recovery_on_pending(
        accounts,
        pending_auth_expired_sessions,
        &entry.account.provider_kind,
    );
    true
}

pub(crate) fn resolve_pending_auth_expired_sessions(
    accounts: &mut ProviderAccountsViewState,
    pending_auth_expired_sessions: &mut PendingAuthExpiredSessions,
    sessions_meta: &HashMap<String, SessionModelMeta>,
) -> bool {
    let mut resolved = Vec::new();
    pending_auth_expired_sessions.retain(|sid, recovered| {
        if let Some(provider) = sessions_meta
            .get(sid)
            .map(|meta| meta.provider.trim().to_string())
            .filter(|p| !p.is_empty())
        {
            resolved.push((provider, std::mem::take(recovered)));
            false
        } else {
            true
        }
    });
    let mut marked = false;
    for (provider, recovered) in resolved {
        if settle_pending_auth_expired_session(accounts, &recovered, &provider) {
            marked = true;
        }
    }
    marked
}

pub(crate) fn home_start_fresh_button_label(starting_fresh: bool) -> &'static str {
    if starting_fresh {
        "초기화 중…"
    } else {
        "새 대화"
    }
}

fn studios_think_entry_visible() -> bool {
    false
}

pub(crate) fn resolve_active_session_selection(
    registry: &desk_protocol::ProviderRegistry,
    meta: &SessionModelMeta,
    picker_providers: &[PickerProvider],
    role_def: Option<&ModelSelection>,
) -> Option<ModelSelection> {
    let raw_provider = if !meta.provider.trim().is_empty() {
        meta.provider.as_str()
    } else if let Some(def) = role_def {
        def.provider.as_str()
    } else {
        return None;
    };
    let provider = normalize_session_provider_id(registry, raw_provider);
    if provider.is_empty() {
        return None;
    }
    let provider_info = picker_providers
        .iter()
        .find(|p| normalize_session_provider_id(registry, &p.id).eq_ignore_ascii_case(&provider));
    let role_matches = role_def.filter(|d| {
        normalize_session_provider_id(registry, &d.provider).eq_ignore_ascii_case(&provider)
    });
    let model = meta
        .model
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| role_matches.and_then(|d| d.model.clone()))
        .or_else(|| {
            provider_info
                .and_then(|p| resolve_selected_model(p, None))
                .map(|m| m.id.clone())
        });
    let req_effort = meta
        .effort
        .as_deref()
        .or_else(|| role_matches.and_then(|d| d.effort.as_deref()));
    let effort = match provider_info {
        Some(p) => clamp_effort_for_model(p, model.as_deref(), req_effort),
        None => meta.effort.clone(),
    };
    Some(ModelSelection {
        provider: provider_info.map(|p| p.id.clone()).unwrap_or(provider),
        model,
        effort,
    })
}

#[derive(Debug, Clone)]
struct ProjectDefaultModel {
    provider: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

pub struct DeskApp {
    args: Args,
    pub(crate) task_pane: Entity<TaskListPane>,
    pub(crate) thread_pane: Entity<ThreadPane>,
    inbox_pane: Entity<InboxPane>,
    bots_pane: Entity<BotsPane>,
    pub(crate) connections_pane: Entity<ConnectionsPane>,
    agent_config_pane: Entity<AgentConfigPane>,
    pub(crate) diff_pane: Entity<DiffPane>,
    qa_pane: Entity<QaPane>,
    new_session_modal: Entity<NewSessionModal>,
    connect_wizard_modal: Entity<ConnectWizardModal>,
    show_connect_wizard: bool,
    pending_wizard_focus: bool,
    mobile_pairing_view: Entity<MobilePairingView>,
    show_mobile_pairing_modal: bool,
    pending_mobile_pairing_focus: bool,
    latest_connectors: Vec<ExternalConnectorStatus>,
    latest_gate: ConnectorGateState,
    surface_state: SurfaceState,
    connection_mode: ConnectionMode,
    cloud_registry_path: Option<std::path::PathBuf>,
    cloud_hosts_registry: CloudHostsRegistry,
    show_target_switcher_menu: bool,
    remote_attach_progress: Option<RemoteAttachProgress>,
    remote_attach_attempt_gen: Arc<AtomicU64>,
    remote_attach_revision_guard: MonotonicRevisionGuard,
    state_revision_guard: MonotonicRevisionGuard,
    host_status_revision_guard: MonotonicRevisionGuard,
    qa_verdicts_by_run: HashMap<String, OverallQaVerdict>,
    pr_sha_by_run: HashMap<String, String>,
    af_attach_blocked_by_task: HashMap<(String, String), desk_protocol::AfAttachBlocked>,
    active_qa_run: Option<String>,
    show_new_session_modal: bool,
    pending_modal_focus: bool,
    add_bot_modal: Entity<AddBotModal>,
    show_add_bot_modal: bool,
    pending_add_bot_focus: bool,
    add_project_modal: Entity<AddProjectModal>,
    show_add_project_modal: bool,
    pending_add_project_focus: bool,
    routine_modal: Entity<RoutineModal>,
    show_routine_modal: bool,
    pending_routine_focus: bool,
    pub(crate) workflow_modal: Entity<WorkflowModal>,
    show_workflow_modal: bool,
    pending_workflow_focus: bool,
    pub(crate) af_workflow_modal: Entity<AfWorkflowModal>,
    show_af_workflow_modal: bool,
    pending_af_workflow_focus: bool,
    pub af_start_modal: Entity<AfStartTaskModal>,
    pub show_af_start_modal: bool,
    pending_af_start_focus: bool,
    pending_af_start_open_tasks_pr: Arc<AtomicBool>,
    af_compositions_by_project: HashMap<String, desk_protocol::AfCompositionListResponse>,
    add_account_modal: Entity<AddAccountModal>,
    show_add_account_modal: bool,
    pending_add_account_focus: bool,
    pub(crate) provider_accounts_state: ProviderAccountsViewState,
    pending_auth_expired_sessions: PendingAuthExpiredSessions,
    pending_account_reauth_recheck: Option<String>,
    provider_account_probe_request: Option<u64>,
    provider_account_search_state: ProviderAccountSearchState,
    provider_account_search_input: Entity<ProviderAccountSearchInput>,
    pending_account_search_focus: bool,
    provider_accounts_slot: Arc<Mutex<Vec<ProviderAccountWithStatus>>>,
    provider_registry: desk_protocol::ProviderRegistry,
    provider_registry_slot: Arc<Mutex<desk_protocol::ProviderRegistry>>,
    refreshing_usage: bool,
    quota_connection_generation: Arc<AtomicU64>,
    settings_document_connection: Arc<AtomicU64>,
    factory_stop: Entity<FactoryStopControl>,
    status_bar_session_usage_cache: BoundedSessionUsageCache,
    status_bar_today_usage: Option<(String, TokenCountsSummary)>,
    status_bar_last_session_usage_fetch: Option<(String, Instant)>,
    status_bar_last_today_usage_fetch: Option<Instant>,
    hydration: SecondaryHydrationTracker,
    failover_toast: Option<FailoverToastState>,
    resumable_sessions: Vec<ResumableSessionEntry>,
    project_delete_blocker: Option<ProjectDeleteBlockerBannerState>,
    pending_bot_focus: bool,
    pending_thread_focus: bool,
    new_task_draft_mode: bool,
    starting_fresh_home: bool,
    session_slot: Arc<Mutex<Option<String>>>,
    draft_project_slot: Arc<Mutex<Option<String>>>,
    draft_model_slot: Arc<Mutex<Option<ModelSelection>>>,
    draft_models_by_project: Arc<Mutex<HashMap<String, ModelSelection>>>,
    pending_start_submit: Arc<Mutex<Option<NewSessionSubmit>>>,
    pending_session_model_patches: Arc<Mutex<HashMap<String, (u64, ModelSelection)>>>,
    session_model_patch_gen: Arc<AtomicU64>,
    limit_switch_modal: limit_switch_modal::LimitSwitchModal,
    session_roles_slot: Arc<Mutex<HashMap<String, String>>>,
    session_providers_slot: Arc<Mutex<HashMap<String, String>>>,
    session_model_context_slot: Arc<Mutex<HashMap<String, SessionModelContext>>>,
    explicit_model_override_sessions: Arc<Mutex<HashSet<String>>>,
    picker_providers: Vec<PickerProvider>,
    picker_catalog_loaded: bool,
    settings_providers: serde_json::Value,
    pub(crate) sessions_meta: HashMap<String, SessionModelMeta>,
    side_chat_sessions: HashSet<String>,
    slash_commands_scope_key: Option<String>,
    project_defaults: HashMap<String, ProjectDefaultModel>,
    project_paths: HashMap<String, std::path::PathBuf>,
    af_workflow_defaults: HashMap<String, af_workflow_codec::AfWorkflowModelDefault>,
    pending_new_task_project_slot: Arc<Mutex<Option<String>>>,
    thread_active_project_slot: Arc<Mutex<Option<String>>>,
    pending_project_task_slot: PendingProjectTaskSlot,
    workflow_target_project_slot: Arc<Mutex<Option<String>>>,
    schedule_default_bot_slot: Arc<Mutex<Option<String>>>,
    schedule_pane: Entity<SchedulePane>,
    pub(crate) health_studio_pane: Entity<HealthStudioPane>,
    pub(crate) settings_pane: Entity<SettingsPane>,
    reports_pane: Entity<ReportsPane>,
    global_search_modal: Entity<GlobalSearchModal>,
    show_global_search_modal: bool,
    pending_global_search_focus: bool,
    search_return_focus: Option<FocusHandle>,
    settings_page: SettingsPage,
    settings_navigation_scroll: ScrollHandle,
    project_overview: Option<(String, ProjectDetail)>,
    project_overview_scroll: ScrollHandle,
    project_archive_focus: FocusHandle,
    settings_focus: FocusHandle,
    pending_settings_focus: bool,
    automations_pane: Entity<AutomationsPane>,
    factory_incidents_pane: Entity<FactoryIncidentsPane>,
    studios_think_pane: Entity<StudiosThinkPane>,
    mcp_marketplace_pane: Entity<McpMarketplacePane>,
    mcp_install_modal: Entity<McpInstallModal>,
    show_mcp_install_modal: bool,
    pending_mcp_install_focus: bool,
    bot_options: Vec<(String, String)>,
    pub(crate) thread_gen: Arc<AtomicU64>,
    diff_gen: Arc<AtomicU64>,
    files_gen: Arc<AtomicU64>,
    file_content_gen: Arc<AtomicU64>,
    git_status_gen: Arc<AtomicU64>,
    last_active_session_was_running: bool,
    pub center_mode: CenterMode,
    last_workspace_mode: CenterMode,
    pub project_tab: ProjectTab,
    projects: Vec<ProjectOverview>,
    archived_project_ids: HashSet<String>,
    pub active_project_id: Option<String>,
    orchestrator_session_id: Option<String>,
    pub(crate) capabilities: Option<desk_protocol::Capabilities>,
    ensured_orchestrator: bool,
    project_target_epochs: HashMap<String, String>,
    home_mode_active_slot: Arc<AtomicBool>,
    home_project_target_slot:
        Arc<Mutex<Option<ui_components::home_project_request::HomeProjectTarget>>>,
    home_project_request_state: ui_components::home_project_request::HomeProjectRequestUiState,
    project_home_drafts: project_home_starters::IsolatedDraftStore,
    pending_starter_prompt: Option<project_home_starters::PendingStarterPrompt>,
    pending_starter_modal_focus: bool,
    pending_starter_focus_handle: FocusHandle,
    starter_undo_snapshot: Option<project_home_starters::DraftUndoSnapshot>,
    pending_target_suggestion: Option<project_home_confirm::TargetSuggestion>,
    rooms_snapshot: Vec<desk_protocol::RoomSummary>,
    pending_delete_confirm: Option<PendingDeleteConfirm>,
    pending_delete_confirm_focus: bool,
    delete_confirm_focus_handle: FocusHandle,
    pending_removing_project_id: Option<String>,
    pending_archiving_session_ids: HashSet<String>,
    pending_archiving_session_snapshots: HashMap<String, PendingSessionArchiveRollback>,
    action_notice: Option<(String, bool)>,
    pending_bot_composer_prefill: Option<(String, String)>,
    pending_new_project_starter: Option<PendingProjectStarterPrefill>,
    pending_project_draft_prefill: Option<(String, String)>,
    project_tasks_scroll: ScrollHandle,
    settings_scroll: ScrollHandle,
    setup_state: SetupViewState,
    setup_scroll: ScrollHandle,
    factory_settings: Option<desk_protocol::FactorySettings>,
    workflow_records: workflow_progress::WorkflowRecords,
    workflow_drawer: workflow_progress::WorkflowDrawer,
    factory_settings_busy: bool,
    factory_settings_error: Option<String>,
    self_improvement_settings: Option<desk_protocol::SelfImprovementSettings>,
    self_improvement_settings_busy: bool,
    self_improvement_settings_error: Option<String>,
    self_improvement_project_state: Option<desk_protocol::SelfImprovementProjectState>,
    show_sidebar: bool,
    right_panel: RightPanelSlotState,
    diff_manual_override: Option<bool>,
    diff_file_count: usize,
    theme_mode: ThemeMode,
    backend: Arc<BackendController>,
    bench: Arc<Mutex<BenchTracker>>,
    bench_enabled: bool,
    task_ready_scheduled: bool,
    pending_task_ready_seq: Option<u64>,
    diff_loaded_scheduled: bool,
    pending_diff_loaded: Option<(usize, usize)>,
    pub(crate) active_session_id: Option<String>,
    active_bot_id: Option<String>,
    bots_count: usize,
    bot_roster_snapshot_at: Option<Instant>,
    startup_legacy_bot_sync_checked: HashSet<String>,
    bots_estop: bool,
    initial_session_loaded: bool,
    server_error: Option<String>,
    is_standalone_server: bool,
}

#[cfg(feature = "test-support")]
pub(crate) struct QaPaneObservation {
    pub(crate) selected_request_id: Option<String>,
    pub(crate) selected_commit_sha: Option<String>,
    pub(crate) rendered_bounds: std::collections::HashMap<String, gpui::Bounds<gpui::Pixels>>,
    pub(crate) artifact_preview_summary: Option<String>,
    pub(crate) error_message: Option<String>,
}

enum RemoteAttachAttemptEvent {
    Progress(RemoteAttachProgress),
    Connected {
        generation: u64,
        destination: String,
        instance_id: String,
        local_port: u16,
        host_mode: Option<HostMode>,
    },
    Failed(RemoteAttachFailure),
}

impl DeskApp {
    pub fn has_project(&self, id: &str) -> bool {
        self.projects.iter().any(|p| p.id == id)
    }

    pub fn remote_attach_progress(&self) -> Option<&RemoteAttachProgress> {
        self.remote_attach_progress.as_ref()
    }

    pub fn connection_mode(&self) -> &ConnectionMode {
        &self.connection_mode
    }

    pub fn is_connected_health(&self) -> bool {
        self.surface_state.connection.connected
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.toggle_theme(cx);
        }
    }

    pub fn trigger_remote_attach_retry(&mut self, cx: &mut Context<Self>) {
        self.start_remote_attach_retry(cx);
    }

    fn reload_cloud_hosts_registry(&mut self) {
        if let Some(path) = &self.cloud_registry_path {
            self.cloud_hosts_registry = load_registry(path);
        }
    }

    fn persist_cloud_hosts_registry(&self) {
        if let Some(path) = &self.cloud_registry_path {
            let _ = save_registry_atomic(path, &self.cloud_hosts_registry);
        }
    }

    fn is_cloud_target_selected(&self) -> bool {
        self.connection_mode.is_remote()
            || self.remote_attach_progress.is_some()
            || self.args.is_remote_mode()
    }

    fn current_target_pill_label(&self) -> String {
        if !self.is_cloud_target_selected() {
            return "로컬".to_string();
        }
        let dest = self
            .connection_mode
            .remote_destination()
            .or(self.args.remote_ssh.as_deref())
            .unwrap_or_default()
            .trim();
        if let Some(profile) = self.cloud_hosts_registry.profile_for_destination(dest) {
            return format!("클라우드 · {}", profile.label);
        }
        if let Some(profile) = self.cloud_hosts_registry.active_cloud_profile() {
            return format!("클라우드 · {}", profile.label);
        }
        if dest.is_empty() {
            "클라우드".to_string()
        } else {
            format!("클라우드 · {dest}")
        }
    }

    pub fn switch_to_local_target(&mut self, cx: &mut Context<Self>) {
        self.show_target_switcher_menu = false;
        let mut candidate_args = self.args.clone();
        candidate_args.remote_ssh = None;
        candidate_args.remote_ssh_key = None;
        candidate_args.remote_attach_port = DEFAULT_REMOTE_ATTACH_PORT;
        match check_current_process_worktree_guard(&candidate_args) {
            Ok(decision) => {
                candidate_args.apply_worktree_decision(&decision);
            }
            Err(err) => {
                self.action_notice = Some((format!("로컬 모드 전환 거부: {err}"), true));
                cx.notify();
                return;
            }
        }
        self.remote_attach_attempt_gen
            .fetch_add(1, Ordering::AcqRel);
        self.remote_attach_progress = None;
        self.args = candidate_args.clone();
        self.cloud_hosts_registry.set_active_local();
        self.persist_cloud_hosts_registry();
        self.connection_mode = ConnectionMode::Local {
            is_standalone: false,
            identity: None,
        };
        self.surface_state.host_mode.headless_host = false;
        self.action_notice = None;
        self.backend.switch_to_local(candidate_args);
        cx.notify();
    }

    pub fn switch_to_cloud_profile(&mut self, profile: CloudHostProfile, cx: &mut Context<Self>) {
        self.show_target_switcher_menu = false;
        let dest = profile.destination.trim().to_string();
        if dest.is_empty() {
            self.action_notice =
                Some(("클라우드 호스트 목적지가 비어 있습니다.".to_string(), true));
            cx.notify();
            return;
        }
        let mut candidate_args = self.args.clone();
        candidate_args.remote_ssh = Some(dest);
        candidate_args.remote_ssh_key = profile.ssh_key.clone();
        candidate_args.remote_attach_port = if profile.attach_port == 0 {
            DEFAULT_REMOTE_ATTACH_PORT
        } else {
            profile.attach_port
        };
        if let Err(err) = candidate_args.validate_mode() {
            self.action_notice = Some((format!("클라우드 모드 전환 거부: {err}"), true));
            cx.notify();
            return;
        }
        self.args = candidate_args;
        self.cloud_hosts_registry.set_active_cloud(&profile.id);
        self.persist_cloud_hosts_registry();
        self.action_notice = None;
        let backend = self.backend.clone();
        self.backend.runtime.spawn_blocking(move || {
            backend.shutdown_managed_server();
        });
        self.start_remote_attach_retry(cx);
    }

    fn render_target_switcher_overlay(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let is_cloud = self.is_cloud_target_selected();
        let active_dest = self
            .connection_mode
            .remote_destination()
            .or(self.args.remote_ssh.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let unregistered_active_dest = active_dest.as_deref().filter(|dest| {
            self.cloud_hosts_registry
                .profile_for_destination(dest)
                .is_none()
        });

        let mut menu = div()
            .id("header-target-switcher-menu")
            .absolute()
            .top(px(target_switcher::MENU_TOP_OFFSET_PX))
            .left(px(target_switcher::MENU_LEFT_OFFSET_PX))
            .w(px(target_switcher::MENU_WIDTH_PX))
            .p(px(space::S2U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.surface_popover))
            .border_1()
            .border_color(rgba(palette.border_strong))
            .shadow(palette.lift_2())
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        menu = menu.child(
            div()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_tertiary))
                .child("실행 환경 선택"),
        );

        let local_selected = !is_cloud;
        menu = menu.child(
            div()
                .id("header-target-option-local")
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(if local_selected {
                    rgb(palette.surface_elevated)
                } else {
                    transparent()
                })
                .hover(|s| s.bg(rgb(palette.surface_elevated)))
                .border_1()
                .border_color(if local_selected {
                    palette.active_border()
                } else {
                    transparent()
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.is_cloud_target_selected() {
                        this.show_target_switcher_menu = false;
                        cx.notify();
                    } else {
                        this.switch_to_local_target(cx);
                    }
                }))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(icon_svg(
                            IconName::Home,
                            target_switcher::HEADER_ICON_PX,
                            Hsla::from(rgb(if local_selected {
                                palette.text_primary
                            } else {
                                palette.text_secondary
                            })),
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child("이 Mac (로컬)"),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.text_tertiary))
                                        .child("로컬 Desk 서버 및 저장소에서 실행"),
                                ),
                        ),
                )
                .when(local_selected, |row| {
                    row.child(icon_svg(
                        IconName::Check,
                        target_switcher::CHECK_ICON_PX,
                        Hsla::from(rgb(palette.done)),
                    ))
                }),
        );

        for profile in self.cloud_hosts_registry.hosts.clone() {
            let selected = is_cloud
                && (active_dest
                    .as_deref()
                    .is_some_and(|d| d == profile.destination.trim())
                    || self
                        .cloud_hosts_registry
                        .active_cloud_profile()
                        .is_some_and(|p| p.id == profile.id));
            let subtitle = profile.subtitle();
            let row_id =
                gpui::SharedString::from(format!("header-target-option-cloud-{}", profile.id));
            let profile_for_click = profile.clone();
            menu = menu.child(
                div()
                    .id(row_id)
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(if selected {
                        palette.tint_bg(palette.running)
                    } else {
                        transparent()
                    })
                    .hover(|s| s.bg(rgb(palette.surface_elevated)))
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        transparent()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.switch_to_cloud_profile(profile_for_click.clone(), cx);
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(icon_svg(
                                IconName::BotCloud,
                                target_switcher::HEADER_ICON_PX,
                                Hsla::from(rgb(if selected {
                                    palette.running
                                } else {
                                    palette.text_secondary
                                })),
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S0_5U))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(type_scale::legacy::T12))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.text_primary))
                                            .child(profile.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.text_tertiary))
                                            .child(subtitle),
                                    ),
                            ),
                    )
                    .when(selected, |row| {
                        row.child(icon_svg(
                            IconName::Check,
                            target_switcher::CHECK_ICON_PX,
                            Hsla::from(rgb(palette.running)),
                        ))
                    }),
            );
        }

        if let Some(unreg_dest) = unregistered_active_dest.map(str::to_string) {
            let key_clone = self.args.remote_ssh_key.clone();
            let port_val = if self.args.remote_attach_port == 0 {
                DEFAULT_REMOTE_ATTACH_PORT
            } else {
                self.args.remote_attach_port
            };
            menu = menu.child(
                div()
                    .id("header-target-save-current-cloud-btn")
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.sunk))
                    .hover(|s| s.bg(rgb(palette.surface_elevated)))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let profile = CloudHostProfile {
                            id: "cloud-default".to_string(),
                            label: "클라우드 호스트".to_string(),
                            destination: unreg_dest.clone(),
                            ssh_key: key_clone.clone(),
                            attach_port: port_val,
                            provider: None,
                            region: None,
                            gcp_project: None,
                            instance_name: None,
                        };
                        this.cloud_hosts_registry.upsert_profile(profile);
                        this.cloud_hosts_registry.set_active_cloud("cloud-default");
                        this.persist_cloud_hosts_registry();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .child("현재 원격 호스트를 목록에 저장"),
                    )
                    .child(icon_svg(
                        IconName::Plus,
                        target_switcher::CHECK_ICON_PX,
                        Hsla::from(rgb(palette.text_secondary)),
                    )),
            );
        }

        if self.cloud_hosts_registry.hosts.is_empty() {
            menu = menu.child(
                div()
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .child("등록된 클라우드 서버가 없습니다. 아래 명령으로 GCP 서울 서버를 생성·등록하세요."),
                    )
                    .child(
                        div()
                            .id("header-target-copy-provision-cmd-btn")
                            .w_full()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.surface_elevated))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.text_primary))
                            .truncate()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    CLOUD_PROVISION_COMMAND_HINT.to_string(),
                                ));
                                this.show_target_switcher_menu = false;
                                this.action_notice = Some((
                                    "클라우드 서버 구축 명령을 클립보드에 복사했습니다.".to_string(),
                                    false,
                                ));
                                cx.notify();
                            }))
                            .child(CLOUD_PROVISION_COMMAND_HINT),
                    ),
            );
        }

        menu = menu.child(
            div()
                .w_full()
                .pt(px(space::S1U))
                .border_t_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("header-target-refresh-btn")
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::XS))
                        .hover(|s| s.bg(rgb(palette.surface_elevated)))
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reload_cloud_hosts_registry();
                            cx.notify();
                        }))
                        .child(icon_svg(
                            IconName::Refresh,
                            target_switcher::CHEVRON_ICON_PX,
                            Hsla::from(rgb(palette.text_tertiary)),
                        ))
                        .child(
                            div()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.text_tertiary))
                                .child("호스트 목록 새로고침"),
                        ),
                )
                .child(
                    div()
                        .id("header-target-close-btn")
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::XS))
                        .hover(|s| s.bg(rgb(palette.surface_elevated)))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.text_tertiary))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_target_switcher_menu = false;
                            cx.notify();
                        }))
                        .child("닫기"),
                ),
        );

        div()
            .id("header-target-switcher-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_target_switcher_menu = false;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn start_remote_attach_retry(&mut self, cx: &mut Context<Self>) {
        let attempt_gen = self
            .remote_attach_attempt_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        self.remote_attach_revision_guard
            .reset_for_connection_epoch(attempt_gen);
        let mut retry_args = self.args.clone();
        if retry_args.remote_ssh.is_none()
            && let Some(dest) = self.connection_mode.remote_destination()
        {
            retry_args.remote_ssh = Some(dest.to_string());
        }
        let dest = retry_args.remote_ssh.clone().unwrap_or_default();
        let remote_port =
            (retry_args.remote_attach_port != 0).then_some(retry_args.remote_attach_port);
        self.remote_attach_progress =
            Some(RemoteAttachProgress::checking_destination(dest).with_remote_port(remote_port));

        let (ev_tx, ev_rx) = async_channel::unbounded::<RemoteAttachAttemptEvent>();
        let ui_tx = self.backend.ui_tx.clone();
        let backend = self.backend.clone();
        let attempt_counter = self.remote_attach_attempt_gen.clone();

        self.backend.runtime.spawn(async move {
            let ev_tx_progress = ev_tx.clone();
            let outcome = remote_attach::resolve_remote_or_local_with_autostart(
                &retry_args,
                Some(ui_tx),
                move |progress| {
                    let _ = ev_tx_progress.try_send(RemoteAttachAttemptEvent::Progress(progress));
                },
                || async {
                    anyhow::bail!("local autostart is prohibited during remote attach retry")
                },
            )
            .await;

            match outcome {
                Ok(StartupBootstrapOutcome::RemoteConnected(mut attached)) => {
                    if attempt_counter.load(Ordering::Acquire) != attempt_gen {
                        let _ =
                            tokio::task::spawn_blocking(move || attached.tunnel.shutdown()).await;
                        return;
                    }
                    let tunnel = attached.tunnel;
                    let backend_for_tunnel = backend.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        backend_for_tunnel.set_remote_tunnel(Some(tunnel));
                    })
                    .await;
                    backend.connect_client(attached.client);
                    let generation = backend.connection_generation();
                    let _ = ev_tx
                        .send(RemoteAttachAttemptEvent::Connected {
                            generation,
                            destination: attached.destination,
                            instance_id: attached.instance_id,
                            local_port: attached.local_port,
                            host_mode: attached.host_mode,
                        })
                        .await;
                }
                Ok(StartupBootstrapOutcome::RemoteFailed(failure)) => {
                    let _ = ev_tx.send(RemoteAttachAttemptEvent::Failed(failure)).await;
                }
                Ok(StartupBootstrapOutcome::Local(())) => {
                    let _ = ev_tx
                        .send(RemoteAttachAttemptEvent::Failed(RemoteAttachFailure {
                            destination: retry_args.remote_ssh.unwrap_or_default(),
                            local_port: None,
                            remote_port,
                            stage: RemoteAttachFailureStage::Destination,
                            reason: "원격 모드 재시도 중 로컬 모드로 전환할 수 없습니다"
                                .to_string(),
                        }))
                        .await;
                }
                Err(err) => {
                    let _ = ev_tx
                        .send(RemoteAttachAttemptEvent::Failed(RemoteAttachFailure {
                            destination: retry_args.remote_ssh.unwrap_or_default(),
                            local_port: None,
                            remote_port,
                            stage: RemoteAttachFailureStage::Destination,
                            reason: err.to_string(),
                        }))
                        .await;
                }
            }
        });

        let attempt_counter_ui = self.remote_attach_attempt_gen.clone();
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = ev_rx.recv().await {
                if attempt_counter_ui.load(Ordering::Acquire) != attempt_gen {
                    break;
                }
                let keep_going = this.update(cx, |app, cx| {
                    if app.remote_attach_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                        return false;
                    }
                    match ev {
                        RemoteAttachAttemptEvent::Progress(progress) => {
                            let stamp =
                                RevisionStamp::new(attempt_gen, 0, progress.stage_revision());
                            if app.remote_attach_revision_guard.accept_strict(stamp) {
                                app.remote_attach_progress = Some(progress);
                                cx.notify();
                            }
                            true
                        }
                        RemoteAttachAttemptEvent::Connected {
                            generation,
                            destination,
                            instance_id,
                            local_port,
                            host_mode,
                        } => {
                            let _ = app.backend.ui_tx.try_send(BackendMsg::ServerReady {
                                generation,
                                auto_discovered: false,
                                connection_mode: ConnectionMode::Remote {
                                    destination,
                                    instance_id,
                                    local_port,
                                },
                                initial_host_mode: host_mode,
                            });
                            false
                        }
                        RemoteAttachAttemptEvent::Failed(failure) => {
                            app.surface_state
                                .on_transport_closed(failure.reason.clone());
                            app.factory_stop
                                .update(cx, |control, cx| control.bind(None, cx));
                            app.remote_attach_progress = Some(failure.to_progress());
                            app.qa_pane.update(cx, |pane, cx| {
                                pane.connected = false;
                                cx.notify();
                            });
                            cx.notify();
                            false
                        }
                    }
                });
                match keep_going {
                    Ok(true) => {}
                    _ => break,
                }
            }
        })
        .detach();
        cx.notify();
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn qa_pane_observation(&self, cx: &App) -> QaPaneObservation {
        let pane = self.qa_pane.read(cx);
        let selected_req = pane
            .selected_request_id
            .as_deref()
            .and_then(|id| pane.requests.iter().find(|req| req.request_id == id));
        QaPaneObservation {
            selected_request_id: pane.selected_request_id.clone(),
            selected_commit_sha: selected_req.map(|req| req.commit_sha.clone()),
            rendered_bounds: pane.rendered_bounds_snapshot(),
            artifact_preview_summary: pane.artifact_preview_summary(),
            error_message: pane.error_message.clone(),
        }
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn trigger_rendered_qa_click(
        app: &Entity<Self>,
        id: &str,
        expected_bounds: gpui::Bounds<gpui::Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(handler) = app
            .read(cx)
            .qa_pane
            .read(cx)
            .rendered_click_if_in_bounds(id, expected_bounds)
        else {
            return false;
        };
        handler(window, cx);
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        args: &Args,
        backend: Arc<BackendController>,
        bench: Arc<Mutex<BenchTracker>>,
        ui_rx: async_channel::Receiver<BackendMsg>,
        initial_server_error: Option<String>,
        initial_connection_mode: ConnectionMode,
        initial_host_mode: Option<HostMode>,
        initial_remote_attach_progress: Option<RemoteAttachProgress>,
    ) -> Self {
        let client_slot = backend.shared_client_slot();
        let initial_is_standalone = matches!(
            initial_connection_mode,
            ConnectionMode::Local {
                is_standalone: true,
                ..
            }
        );
        let initial_diff_scope = match args.diff_scope {
            CliDiffScope::Session => DiffScopeChoice::Session,
            CliDiffScope::Uncommitted => DiffScopeChoice::Uncommitted,
        };

        let pending_new_task_project_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let thread_active_project_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let pending_project_task_slot: PendingProjectTaskSlot = Arc::new(Mutex::new(None));
        let workflow_target_project_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let schedule_default_bot_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let draft_project_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let draft_model_slot: Arc<Mutex<Option<ModelSelection>>> = Arc::new(Mutex::new(None));
        let draft_models_by_project: Arc<Mutex<HashMap<String, ModelSelection>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_start_submit: Arc<Mutex<Option<NewSessionSubmit>>> = Arc::new(Mutex::new(None));
        let pending_session_model_patches: Arc<Mutex<HashMap<String, (u64, ModelSelection)>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let session_model_patch_gen = Arc::new(AtomicU64::new(0));
        let session_roles_slot: Arc<Mutex<HashMap<String, String>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let session_providers_slot: Arc<Mutex<HashMap<String, String>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let session_model_context_slot: Arc<Mutex<HashMap<String, SessionModelContext>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let explicit_model_override_sessions: Arc<Mutex<HashSet<String>>> =
            Arc::new(Mutex::new(HashSet::new()));

        let task_ui_tx = backend.ui_tx.clone();
        let task_new_tx = backend.ui_tx.clone();
        let task_new_project_slot = pending_new_task_project_slot.clone();
        let task_project_tx = backend.ui_tx.clone();
        let task_project_clear_slot = pending_project_task_slot.clone();
        let task_project_task_tx = backend.ui_tx.clone();
        let task_project_task_slot = pending_project_task_slot.clone();
        let task_project_new_task_tx = backend.ui_tx.clone();
        let task_project_new_task_slot = pending_new_task_project_slot.clone();
        let task_delete_project_tx = backend.ui_tx.clone();
        let task_delete_project_task_tx = backend.ui_tx.clone();
        let task_discard_draft_tx = backend.ui_tx.clone();
        let task_add_project_tx = backend.ui_tx.clone();
        let task_bot_tx = backend.ui_tx.clone();
        let task_delete_bot_tx = backend.ui_tx.clone();
        let task_add_bot_tx = backend.ui_tx.clone();
        let task_home_tx = backend.ui_tx.clone();
        let task_confirm_tx = backend.ui_tx.clone();
        let task_connections_tx = backend.ui_tx.clone();
        let task_workflows_tx = backend.ui_tx.clone();
        let task_workflows_project_slot = workflow_target_project_slot.clone();
        let task_schedule_tx = backend.ui_tx.clone();
        let task_health_studio_tx = backend.ui_tx.clone();
        let task_open_search_tx = backend.ui_tx.clone();
        let task_settings_tx = backend.ui_tx.clone();
        let task_web_tx = backend.ui_tx.clone();
        let task_theme_tx = backend.ui_tx.clone();
        let task_qa_tx = backend.ui_tx.clone();
        let task_room_tx = backend.ui_tx.clone();
        let task_create_room_tx = backend.ui_tx.clone();
        let task_pane = cx.new(|cx| {
            let mut pane = TaskListPane::new(
                cx,
                SidebarCallbacks {
                    on_select_session: Arc::new(move |sid| {
                        let _ = task_ui_tx.try_send(BackendMsg::SelectSession(sid));
                    }),
                    on_new_session: Arc::new(move || {
                        *task_new_project_slot.lock().expect("new_task_proj") = None;
                        let _ = task_new_tx.try_send(BackendMsg::OpenNewSessionModal);
                    }),
                    on_select_project: Arc::new(move |pid| {
                        *task_project_clear_slot.lock().expect("project_task") = None;
                        let _ = task_project_tx.try_send(BackendMsg::SelectProject(pid));
                    }),
                    on_select_project_task: Arc::new(move |pid, sid| {
                        *task_project_task_slot.lock().expect("project_task") =
                            Some((pid.clone(), sid));
                        let _ = task_project_task_tx.try_send(BackendMsg::SelectProject(pid));
                    }),
                    on_new_task_for_project: Arc::new(move |pid| {
                        *task_project_new_task_slot.lock().expect("new_task_proj") = Some(pid);
                        let _ = task_project_new_task_tx.try_send(BackendMsg::OpenNewSessionModal);
                    }),
                    on_delete_project: Arc::new(move |pid| {
                        let _ =
                            task_delete_project_tx.try_send(BackendMsg::RequestRemoveProject(pid));
                    }),
                    on_delete_project_task: Arc::new(move |pid, sid| {
                        let _ = task_delete_project_task_tx.try_send(
                            BackendMsg::RequestArchiveSession {
                                project_id: pid,
                                session_id: sid,
                            },
                        );
                    }),
                    on_discard_draft: Arc::new(move |pid| {
                        let _ =
                            task_discard_draft_tx.try_send(BackendMsg::DiscardProjectDraft(pid));
                    }),
                    on_add_project: Arc::new(move || {
                        let _ = task_add_project_tx.try_send(BackendMsg::OpenAddProjectModal);
                    }),
                    on_select_bot: Arc::new(move |bot_id| {
                        let _ = task_bot_tx.try_send(BackendMsg::SelectBot(bot_id));
                    }),
                    on_delete_bot: Arc::new(move |bot_id| {
                        let _ = task_delete_bot_tx.try_send(BackendMsg::RequestDeleteBot(bot_id));
                    }),
                    on_add_bot: Arc::new(move || {
                        let _ = task_add_bot_tx.try_send(BackendMsg::OpenAddBotModal);
                    }),
                    on_select_home: Arc::new(move || {
                        let _ = task_home_tx.try_send(BackendMsg::NavigateHome);
                    }),
                    on_select_confirm: Arc::new(move || {
                        let _ = task_confirm_tx.try_send(BackendMsg::NavigateConfirm);
                    }),
                    on_select_connections: Arc::new(move || {
                        let _ = task_connections_tx.try_send(BackendMsg::NavigateConnections);
                    }),
                    on_open_workflows: Arc::new(move || {
                        if let Some(project_id) =
                            task_workflows_project_slot.lock().expect("wf_proj").clone()
                        {
                            let _ = task_workflows_tx.try_send(BackendMsg::OpenAfWorkflowModal {
                                project_id,
                                select_id: None,
                            });
                        } else {
                            let _ = task_workflows_tx.try_send(BackendMsg::OpenAddProjectModal);
                        }
                    }),
                    on_select_schedule: Arc::new(move || {
                        let _ = task_schedule_tx.try_send(BackendMsg::SelectSchedule);
                    }),
                    on_select_settings: Arc::new(move || {
                        let _ = task_settings_tx.try_send(BackendMsg::NavigateSettings);
                    }),
                    on_open_web: Arc::new(move || {
                        let _ = task_web_tx.try_send(BackendMsg::OpenWebUi(None));
                    }),
                    on_toggle_theme: Arc::new(move || {
                        let _ = task_theme_tx.try_send(BackendMsg::ToggleTheme);
                    }),
                    on_open_task_qa: Arc::new(move |af_run| {
                        let _ = task_qa_tx.try_send(BackendMsg::OpenTaskQa(af_run));
                    }),
                    on_select_room: Arc::new(move |room_id| {
                        let _ = task_room_tx.try_send(BackendMsg::SelectRoom(room_id));
                    }),
                    on_create_room: Arc::new(move || {
                        let _ = task_create_room_tx.try_send(BackendMsg::OpenCreateRoomModal);
                    }),
                },
            );
            pane.set_on_select_health_studio(Arc::new(move || {
                let _ = task_health_studio_tx.try_send(BackendMsg::SelectHealthStudio);
            }));
            pane.set_on_open_search(Arc::new(move || {
                let _ = task_open_search_tx.try_send(BackendMsg::OpenGlobalSearch);
            }));
            pane
        });

        let session_slot: Arc<Mutex<Option<String>>> =
            Arc::new(Mutex::new(args.session_id.clone()));
        let provider_accounts_slot: Arc<Mutex<Vec<ProviderAccountWithStatus>>> =
            Arc::new(Mutex::new(Vec::new()));
        let provider_registry_slot: Arc<Mutex<desk_protocol::ProviderRegistry>> =
            Arc::new(Mutex::new(Default::default()));

        let quota_connection_generation = Arc::new(AtomicU64::new(0));
        let settings_document_connection = Arc::new(AtomicU64::new(u64::MAX));
        let model_connection = quota_connection_generation.clone();
        let home_mode_active_slot = Arc::new(AtomicBool::new(true));
        let home_project_target_slot: Arc<
            Mutex<Option<ui_components::home_project_request::HomeProjectTarget>>,
        > = Arc::new(Mutex::new(None));
        let home_mode_for_send = home_mode_active_slot.clone();
        let home_target_for_send = home_project_target_slot.clone();
        let backend_for_send = backend.clone();
        let draft_project_for_send = draft_project_slot.clone();
        let draft_model_for_send = draft_model_slot.clone();
        let provider_accounts_for_send = provider_accounts_slot.clone();
        let provider_registry_for_send = provider_registry_slot.clone();
        let backend_for_interrupt = backend.clone();
        let sid_for_interrupt = session_slot.clone();
        let backend_for_stop = backend.clone();
        let backend_for_work_items = backend.clone();
        let sid_for_stop = session_slot.clone();
        let backend_for_model = backend.clone();
        let provider_accounts_for_model = provider_accounts_slot.clone();
        let provider_registry_for_model = provider_registry_slot.clone();
        let draft_model_for_change = draft_model_slot.clone();
        let draft_models_by_project_for_change = draft_models_by_project.clone();
        let draft_project_for_change = draft_project_slot.clone();
        let session_providers_for_change = session_providers_slot.clone();
        let pending_model_patches_for_change = pending_session_model_patches.clone();
        let model_patch_gen_for_change = session_model_patch_gen.clone();
        let backend_for_thread_decide = backend.clone();
        let thread_new_task_tx = backend.ui_tx.clone();
        let thread_new_task_project_slot = pending_new_task_project_slot.clone();
        let thread_active_project_for_new_task = thread_active_project_slot.clone();
        let thread_diff_tx = backend.ui_tx.clone();
        let backend_for_recovery = backend.clone();
        let backend_for_side_chat = backend.clone();
        let backend_for_compact = backend.clone();
        let backend_for_export = backend.clone();
        let thread_pane = cx.new(|cx| {
            let mut pane = ThreadPane::new(
                cx,
                Arc::new(move |intent| {
                    if home_mode_for_send.load(Ordering::Acquire)
                        && intent.content.start.is_none()
                    {
                        let raw_text = intent.content.text.trim();
                        let explicit_target = home_target_for_send
                            .lock()
                            .expect("home_project_target")
                            .clone();
                        let directive = (!raw_text.is_empty() && explicit_target.is_none())
                            .then(|| {
                                ui_components::home_project_request::parse_home_project_directive(
                                    raw_text,
                                )
                            })
                            .flatten();
                        if explicit_target.is_some() || directive.is_some() {
                            if !intent.content.files.is_empty() {
                                let target_label = explicit_target
                                    .as_ref()
                                    .map(|t| t.project_name.clone())
                                    .or_else(|| directive.as_ref().map(|d| d.project_name.clone()))
                                    .unwrap_or_default();
                                let content = directive
                                    .as_ref()
                                    .map(|d| d.content.clone())
                                    .unwrap_or_else(|| raw_text.to_string());
                                let err_msg = ui_components::home_project_request::HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MSG
                                    .to_string();
                                let _ = backend_for_send.ui_tx.try_send(
                                    BackendMsg::ChatSendFinished {
                                        request: intent.id,
                                        result: Err(
                                            thread_pane::chat_send::SendFailure::Rejected(
                                                err_msg.clone(),
                                            ),
                                        ),
                                    },
                                );
                                let _ = backend_for_send.ui_tx.try_send(
                                    BackendMsg::HomeProjectRequestFinished {
                                        generation: intent.generation,
                                        target_label,
                                        content,
                                        model_selection: intent.content.model_selection.clone(),
                                        result: Err(err_msg),
                                    },
                                );
                                return;
                            }
                            let routed = if let Some(target) = explicit_target {
                                (!raw_text.is_empty()).then(|| {
                                    (
                                        target.project_name.clone(),
                                        desk_protocol::HomeProjectRequestBody {
                                            content: raw_text.to_string(),
                                            target_project_id: Some(target.project_id),
                                            project_name: None,
                                            target_epoch: target.target_epoch,
                                            home_message_id: None,
                                            request_id: Some(format!(
                                                "gpui-home-{}-{}",
                                                chrono::Utc::now().timestamp_millis(),
                                                intent.id
                                            )),
                                            when_busy: None,
                                            model_selection: intent.content.model_selection.clone(),
                                        },
                                    )
                                })
                            } else {
                                directive.map(|d| {
                                    (
                                        d.project_name.clone(),
                                        desk_protocol::HomeProjectRequestBody {
                                            content: d.content,
                                            target_project_id: None,
                                            project_name: Some(d.project_name),
                                            target_epoch: None,
                                            home_message_id: None,
                                            request_id: Some(format!(
                                                "gpui-home-{}-{}",
                                                chrono::Utc::now().timestamp_millis(),
                                                intent.id
                                            )),
                                            when_busy: None,
                                            model_selection: intent.content.model_selection.clone(),
                                        },
                                    )
                                })
                            };
                            if let Some((target_label, req)) = routed {
                                let _ = backend_for_send.ui_tx.try_send(
                                    BackendMsg::HomeProjectRequestStarted {
                                        target_label: target_label.clone(),
                                        content: req.content.clone(),
                                    },
                                );
                                backend_for_send.send_home_project_request(
                                    intent.generation,
                                    Some(intent.id),
                                    target_label,
                                    req,
                                );
                                return;
                            }
                        }
                    }
                    backend_for_send.send_chat(intent);
                }),
                Arc::new(move || {
                    if let Some(sid) = sid_for_interrupt.lock().expect("sid").clone() {
                        backend_for_interrupt.interrupt_session(sid);
                    }
                }),
                Arc::new(move || {
                    if let Some(sid) = sid_for_stop.lock().expect("sid").clone() {
                        backend_for_stop.stop_session(sid);
                    }
                }),
            );
            pane.set_start_options(move || {
                let project_id = draft_project_for_send
                    .lock()
                    .expect("draft project")
                    .clone();
                let picked = draft_model_for_send.lock().expect("draft model");
                let provider = picked.as_ref().map(|m| m.provider.clone());
                let registry = provider_registry_for_send
                    .lock()
                    .expect("provider registry")
                    .clone();
                let account_id = resolve_account_id_for_provider(
                    &registry,
                    &provider_accounts_for_send
                        .lock()
                        .expect("provider accounts"),
                    provider.as_deref(),
                    None,
                );
                desk_protocol::StartSessionRequest {
                    project_id,
                    provider,
                    account_id,
                    model: picked.as_ref().and_then(|m| m.model.clone()),
                    effort: picked.as_ref().and_then(|m| m.effort.clone()),
                    create_worktree: Some(false),
                    ..Default::default()
                }
            });
            let provider_accounts_for_msg_model = provider_accounts_slot.clone();
            let provider_registry_for_msg_model = provider_registry_slot.clone();
            let session_model_ctx_for_msg_model = session_model_context_slot.clone();
            let explicit_override_for_msg_model = explicit_model_override_sessions.clone();
            pane.set_model_selection_resolver(
                move |session_id, message_text, selection, picker_providers| {
                    let registry = provider_registry_for_msg_model
                        .lock()
                        .expect("provider_registry")
                        .clone();
                    let accounts = provider_accounts_for_msg_model
                        .lock()
                        .expect("provider_accounts");
                    let ctx_guard = session_model_ctx_for_msg_model
                        .lock()
                        .expect("session_model_context");
                    let session_ctx = session_id.and_then(|sid| ctx_guard.get(sid));
                    let explicit_override = session_id.is_some_and(|sid| {
                        explicit_override_for_msg_model
                            .lock()
                            .expect("explicit_model_override")
                            .contains(sid)
                    });
                    resolve_send_message_model_selection(
                        &registry,
                        &accounts,
                        picker_providers,
                        selection,
                        session_ctx,
                        explicit_override,
                        message_text,
                    )
                },
            );
            pane.set_recovery_handlers(
                Arc::new(move |sid| {
                    backend_for_recovery.resume_session_recovery(sid);
                }),
                Arc::new(|_| {}),
            );
            pane.set_on_side_chat(Arc::new(move |sid, question| {
                backend_for_side_chat.start_side_chat(sid, question);
            }));
            pane.set_on_compact_session(Arc::new(move |sid| {
                backend_for_compact.compact_session(sid);
            }));
            pane.set_on_export_thread(Arc::new(move |sid, format| {
                backend_for_export.export_session(sid, format);
            }));
            pane.set_on_transition_work_item(Arc::new(
                move |sid, item_id, status, evidence_ref| {
                    backend_for_work_items.transition_work_item(sid, item_id, status, evidence_ref);
                },
            ));
            let explicit_override_for_change = explicit_model_override_sessions.clone();
            pane.set_on_change_model(Arc::new(move |session_id, selection| {
                if let Some(sid) = session_id {
                    explicit_override_for_change
                        .lock()
                        .expect("explicit_model_override")
                        .insert(sid.clone());
                    let patch_gen = model_patch_gen_for_change.fetch_add(1, Ordering::Relaxed) + 1;
                    pending_model_patches_for_change
                        .lock()
                        .expect("pending_model_patches")
                        .insert(sid.clone(), (patch_gen, selection.clone()));
                    let mut providers_guard = session_providers_for_change
                        .lock()
                        .expect("session_providers");
                    let current_provider = providers_guard.get(&sid).cloned();
                    let registry = provider_registry_for_model
                        .lock()
                        .expect("provider_registry")
                        .clone();
                    let (next_provider, next_account_id) = resolve_session_model_patch(
                        &registry,
                        current_provider.as_deref(),
                        &selection,
                        &provider_accounts_for_model
                            .lock()
                            .expect("provider_accounts"),
                    );
                    if let Some(ref np) = next_provider {
                        providers_guard.insert(sid.clone(), np.clone());
                    }
                    drop(providers_guard);
                    backend_for_model.update_session_model(
                        model_connection.load(Ordering::Acquire),
                        sid,
                        patch_gen,
                        desk_protocol::UpdateSessionRequest {
                            provider: next_provider,
                            model: Some(selection.model),
                            effort: Some(selection.effort),
                            account_id: next_account_id,
                        },
                        None,
                        registry,
                    );
                } else {
                    *draft_model_for_change.lock().expect("draft_model") = Some(selection.clone());
                    if let Some(pid) = draft_project_for_change
                        .lock()
                        .expect("draft_project")
                        .clone()
                    {
                        draft_models_by_project_for_change
                            .lock()
                            .expect("draft_models_by_project")
                            .insert(pid, selection);
                    } else {
                        backend_for_model.update_role_provider_defaults(
                            "orchestrator",
                            selection.provider,
                            selection.model,
                            selection.effort,
                        );
                    }
                }
            }));
            let thread_decide_tx = backend.ui_tx.clone();
            pane.set_on_decide_approval(Arc::new(move |item, approve| {
                if !item.is_af_managed() {
                    let _ = thread_decide_tx
                        .try_send(BackendMsg::OptimisticRemoveInboxItem(item.id.clone()));
                }
                backend_for_thread_decide.decide_inbox(item, approve);
            }));
            let backend_for_thread_refresh_models = backend.clone();
            pane.on_refresh_models = Some(Arc::new(move |pid| {
                backend_for_thread_refresh_models.refresh_provider_models(pid);
            }));
            let thread_connect_tx = backend.ui_tx.clone();
            pane.on_connect_provider = Some(Arc::new(move |pid| {
                let _ = thread_connect_tx.try_send(BackendMsg::OpenProviderConnect(pid));
            }));
            let thread_open_image_tx = backend.ui_tx.clone();
            pane.on_open_image_preview = Some(Arc::new(move |items, active_index| {
                let _ = thread_open_image_tx.try_send(BackendMsg::OpenImagePreview {
                    items,
                    active_index,
                });
            }));
            let thread_open_url_tx = backend.ui_tx.clone();
            pane.on_open_loopback_url = Some(Arc::new(move |url| {
                let _ = thread_open_url_tx.try_send(BackendMsg::OpenQaBrowserUrl(url));
            }));
            pane.set_context_callbacks(
                Arc::new(move || {
                    let current_pid = thread_active_project_for_new_task
                        .lock()
                        .expect("thread_active_proj")
                        .clone();
                    *thread_new_task_project_slot.lock().expect("new_task_proj") = current_pid;
                    let _ = thread_new_task_tx.try_send(BackendMsg::OpenNewSessionModal);
                }),
                Arc::new(move || {
                    let _ = thread_diff_tx.try_send(BackendMsg::ToggleDiffPane);
                }),
            );
            pane
        });
        cx.subscribe(
            &thread_pane,
            |this, _, request: &thread_pane::InspectWorkflow, cx| {
                if request.0 == this.active_session_id && this.is_workflow_chat() {
                    this.inspect_workflow(cx);
                }
            },
        )
        .detach();

        let backend_for_decide = backend.clone();
        let backend_for_dismiss = backend.clone();
        let backend_for_bot_decide = backend.clone();
        let backend_for_bot_answer = backend.clone();
        let backend_for_attach_retry = backend.clone();
        let jump_ui_tx = backend.ui_tx.clone();
        let inbox_decide_tx = backend.ui_tx.clone();
        let inbox_dismiss_tx = backend.ui_tx.clone();
        let inbox_bot_decide_tx = backend.ui_tx.clone();
        let inbox_bot_answer_tx = backend.ui_tx.clone();
        let inbox_pane = cx.new(|cx| {
            InboxPane::new(
                cx,
                Arc::new(move |item, approve| {
                    if !item.is_af_managed() {
                        let _ = inbox_decide_tx
                            .try_send(BackendMsg::OptimisticRemoveInboxItem(item.id.clone()));
                    }
                    backend_for_decide.decide_inbox(item, approve);
                }),
                Arc::new(move |id| {
                    if !id.starts_with("af:") {
                        let _ = inbox_dismiss_tx
                            .try_send(BackendMsg::OptimisticRemoveInboxItem(id.clone()));
                    }
                    backend_for_dismiss.dismiss_inbox(id);
                }),
                Arc::new(move |sid| {
                    let _ = jump_ui_tx.try_send(BackendMsg::SelectSession(sid));
                }),
                Arc::new(move |card, approve| {
                    let _ = inbox_bot_decide_tx.try_send(BackendMsg::OptimisticRemoveBotApproval(
                        card.card_id.clone(),
                    ));
                    backend_for_bot_decide.decide_bot_approval_card(card, approve);
                }),
            )
            .with_bot_question_answer_handler(Arc::new(move |card, selected_option| {
                let _ = inbox_bot_answer_tx.try_send(BackendMsg::OptimisticRemoveBotApproval(
                    card.card_id.clone(),
                ));
                backend_for_bot_answer.answer_bot_approval_card(card, selected_option);
            }))
            .with_attach_retry_handler(Arc::new(move |item_id, target| {
                backend_for_attach_retry.retry_af_attach(item_id, target);
            }))
        });

        let backend_for_bot_run = backend.clone();
        let backend_for_bot_state = backend.clone();
        let backend_for_bot_approval = backend.clone();
        let backend_for_bot_estop = backend.clone();
        let backend_for_bot_refresh = backend.clone();
        let backend_for_bot_resync = backend.clone();
        let backend_for_bot_genui = backend.clone();
        let backend_for_bot_browser_caps = backend.clone();
        let backend_for_bot_browser_wall = backend.clone();
        let backend_for_bot_mcp = backend.ui_tx.clone();
        let bot_delete_tx = backend.ui_tx.clone();
        let backend_for_rt_toggle = backend.clone();
        let backend_for_rt_del = backend.clone();
        let backend_for_rt_dry = backend.clone();
        let backend_for_wf_dry = backend.clone();
        let backend_for_wf_run = backend.clone();
        let backend_for_wf_del = backend.clone();
        let backend_for_wf_inspect = backend.clone();
        let backend_for_wf_cancel = backend.clone();
        let backend_for_wf_handoff = backend.clone();
        let backend_for_upsert_bind = backend.clone();
        let backend_for_delete_bind = backend.clone();
        let backend_for_approve_send = backend.clone();
        let backend_for_decide_bot_approval = backend.clone();
        let backend_for_bot_deny_approval = backend.clone();
        let backend_for_bot_avatar = backend.clone();
        let backend_for_bot_model = backend.clone();
        let backend_for_bot_mode = backend.clone();
        let bot_instructions_tx = backend.ui_tx.clone();
        let backend_for_bot_qa_approve = backend.clone();
        let backend_for_bot_qa_discard = backend.clone();
        let backend_for_bot_qa_rerun = backend.clone();
        let backend_for_room_send = backend.clone();
        let backend_for_room_advance = backend.clone();
        let backend_for_room_halt = backend.clone();
        let backend_for_room_update = backend.clone();
        let backend_for_room_archive = backend.clone();
        let bot_open_qa_tx = backend.ui_tx.clone();
        let bot_open_connections_tx = backend.ui_tx.clone();
        let bot_add_modal_tx = backend.ui_tx.clone();
        let bot_confirm_tx = backend.ui_tx.clone();
        let bot_new_session_tx = backend.ui_tx.clone();
        let bot_new_session_project_slot = pending_new_task_project_slot.clone();
        let bot_routine_modal_tx = backend.ui_tx.clone();
        let bot_workflow_modal_tx = backend.ui_tx.clone();
        let bot_send_preview_tx = backend.ui_tx.clone();
        let bot_decide_tx = backend.ui_tx.clone();
        let bot_deny_tx = backend.ui_tx.clone();
        let backend_for_bots_refresh_models = backend.clone();
        let backend_for_bot_subagents = backend.clone();
        let backend_for_bot_computer_takeover = backend.clone();
        let backend_for_bot_computer_stop = backend.clone();
        let bots_pane = cx.new(|cx| {
            let mut pane = BotsPane::new(
                cx,
                BotsPaneCallbacks {
                    on_run_prompt: Arc::new(move |bot_id, prompt| {
                        backend_for_bot_run.run_bot_prompt(bot_id, prompt);
                    }),
                    on_toggle_state: Arc::new(move |bot_id, next_state| {
                        backend_for_bot_state.toggle_bot_state(bot_id, next_state);
                    }),
                    on_set_approval_mode: Arc::new(move |bot_id, approval_mode, autonomy_level| {
                        backend_for_bot_approval.update_bot_approval_mode(
                            bot_id,
                            approval_mode,
                            autonomy_level,
                        );
                    }),
                    on_toggle_estop: Arc::new(move |active| {
                        backend_for_bot_estop.toggle_bots_estop(active);
                    }),
                    on_refresh: Arc::new(move || {
                        backend_for_bot_refresh.refresh_bots();
                    }),
                    on_resync_bot: Arc::new(move |bot_id| {
                        backend_for_bot_resync.refresh_bots();
                        backend_for_bot_resync.refresh_bot_scope(bot_id);
                    }),
                    on_open_web_bots: Arc::new(move || {
                        let _ = bot_add_modal_tx.try_send(BackendMsg::OpenAddBotModal);
                    }),
                    on_open_confirm: Arc::new(move || {
                        let _ = bot_confirm_tx.try_send(BackendMsg::NavigateConfirm);
                    }),
                    on_open_new_session: Arc::new(move || {
                        *bot_new_session_project_slot.lock().expect("new_task_proj") = None;
                        let _ = bot_new_session_tx.try_send(BackendMsg::OpenNewSessionModal);
                    }),
                    on_submit_genui: Arc::new(move |bot_id, block_id, values| {
                        backend_for_bot_genui.submit_bot_genui(bot_id, block_id, values);
                    }),
                    on_set_browser_capabilities: Arc::new(
                        move |bot_id, read_enabled, interact_enabled| {
                            backend_for_bot_browser_caps.update_bot_browser_capabilities(
                                bot_id,
                                read_enabled,
                                interact_enabled,
                            );
                        },
                    ),
                    on_resolve_browser_wall: Arc::new(move |bot_id, action, run_id| {
                        backend_for_bot_browser_wall
                            .resolve_bot_browser_wall(bot_id, action, run_id);
                    }),
                    on_open_mcp_settings: Arc::new(move || {
                        let _ = backend_for_bot_mcp.try_send(BackendMsg::NavigateSettings);
                    }),
                    on_open_routine_modal: Arc::new(move |bot_id, routine| {
                        let _ = bot_routine_modal_tx
                            .try_send(BackendMsg::OpenRoutineModal { bot_id, routine });
                    }),
                    on_toggle_routine_paused: Arc::new(move |bot_id, routine_id, paused| {
                        backend_for_rt_toggle.patch_bot_routine(
                            bot_id,
                            routine_id,
                            desk_protocol::PatchBotRoutineRequest {
                                paused: Some(paused),
                                ..Default::default()
                            },
                            false,
                        );
                    }),
                    on_delete_routine: Arc::new(move |bot_id, routine_id| {
                        backend_for_rt_del.delete_bot_routine(bot_id, routine_id, false);
                    }),
                    on_dry_run_routine: Arc::new(move |bot_id, routine_id| {
                        backend_for_rt_dry.dry_run_bot_routine(bot_id, routine_id);
                    }),
                    on_open_workflow_modal: Arc::new(move |bot_id, workflow| {
                        let _ = bot_workflow_modal_tx
                            .try_send(BackendMsg::OpenWorkflowModal { bot_id, workflow });
                    }),
                    on_dry_run_workflow: Arc::new(move |bot_id, workflow_id| {
                        backend_for_wf_dry.dry_run_bot_workflow(bot_id, workflow_id);
                    }),
                    on_run_workflow: Arc::new(move |bot_id, workflow_id| {
                        backend_for_wf_run.run_bot_workflow(bot_id, workflow_id);
                    }),
                    on_delete_workflow: Arc::new(move |bot_id, workflow_id| {
                        backend_for_wf_del.delete_bot_workflow(bot_id, workflow_id);
                    }),
                    on_inspect_workflow_run: Arc::new(move |run_id| {
                        backend_for_wf_inspect.inspect_workflow_run(run_id);
                    }),
                    on_cancel_workflow_run: Arc::new(move |bot_id, run_id| {
                        backend_for_wf_cancel.cancel_workflow_run(bot_id, run_id);
                    }),
                    on_complete_workflow_handoff: Arc::new(
                        move |bot_id, run_id, handoff_id, approved| {
                            backend_for_wf_handoff
                                .complete_workflow_handoff(bot_id, run_id, handoff_id, approved);
                        },
                    ),
                    on_upsert_binding: Arc::new(
                        move |bot_id, connector_id, mode, owner_only_chat| {
                            backend_for_upsert_bind.upsert_bot_binding(
                                bot_id,
                                connector_id,
                                mode,
                                owner_only_chat,
                            );
                        },
                    ),
                    on_delete_binding: Arc::new(move |bot_id, connector_id| {
                        backend_for_delete_bind.delete_bot_binding(bot_id, connector_id);
                    }),
                    on_approve_send_preview: Arc::new(move |card| {
                        let _ = bot_send_preview_tx.try_send(
                            BackendMsg::OptimisticRemoveBotApproval(card.card_id.clone()),
                        );
                        backend_for_approve_send.execute_outbound_send_approval(card);
                    }),
                    on_decide_bot_approval: Arc::new(move |card, approve| {
                        let _ = bot_decide_tx.try_send(BackendMsg::OptimisticRemoveBotApproval(
                            card.card_id.clone(),
                        ));
                        backend_for_decide_bot_approval.decide_bot_approval_card(card, approve);
                    }),
                    on_deny_bot_approval: Arc::new(move |card| {
                        let _ = bot_deny_tx.try_send(BackendMsg::OptimisticRemoveBotApproval(
                            card.card_id.clone(),
                        ));
                        backend_for_bot_deny_approval.deny_bot_approval_card(card);
                    }),
                    on_update_execution_mode: Arc::new(move |bot_id, mode| {
                        backend_for_bot_mode.patch_bot_settings(
                            bot_id,
                            desk_protocol::BotPatchRequest {
                                execution_mode: Some(mode.as_str().to_string()),
                                ..Default::default()
                            },
                        );
                    }),
                    on_edit_bot_instructions: Arc::new(move |bot_id, instructions| {
                        let _ = bot_instructions_tx.try_send(BackendMsg::OpenBotInstructions {
                            bot_id,
                            instructions,
                        });
                    }),
                    on_update_bot_avatar: Arc::new(move |bot_id, avatar_seed| {
                        backend_for_bot_avatar.update_bot_avatar_seed(bot_id, avatar_seed);
                    }),
                    on_update_bot_model: Arc::new(move |bot_id, harness, model| {
                        backend_for_bot_model.patch_bot_model(bot_id, Some(harness), model);
                    }),
                    on_delete_bot: Arc::new(move |bot_id| {
                        let _ = bot_delete_tx.try_send(BackendMsg::RequestDeleteBot(bot_id));
                    }),
                    on_open_connections: Arc::new(move || {
                        let _ = bot_open_connections_tx.try_send(BackendMsg::NavigateConnections);
                    }),
                    on_approve_qa_request: Arc::new(move |req_id, sha| {
                        backend_for_bot_qa_approve.approve_qa_request(req_id, sha);
                    }),
                    on_discard_qa_request: Arc::new(move |req_id| {
                        backend_for_bot_qa_discard.discard_qa_request(req_id);
                    }),
                    on_rerun_qa_job: Arc::new(move |req_id, platform| {
                        backend_for_bot_qa_rerun.rerun_qa_job(req_id, platform);
                    }),
                    on_open_task_qa: Arc::new(move |af_run| {
                        let _ = bot_open_qa_tx.try_send(BackendMsg::OpenTaskQa(af_run));
                    }),
                    on_send_room_message: Arc::new(move |room_id, content, turn_seq| {
                        backend_for_room_send.send_room_message(room_id, content, turn_seq);
                    }),
                    on_advance_room: Arc::new(move |room_id, turn_seq| {
                        backend_for_room_advance.advance_room(room_id, turn_seq);
                    }),
                    on_halt_room: Arc::new(move |room_id| {
                        backend_for_room_halt.stop_room(room_id);
                    }),
                    on_update_room: Arc::new(move |room_id, req| {
                        backend_for_room_update.update_room(room_id, req);
                    }),
                    on_archive_room: Arc::new(move |room_id| {
                        backend_for_room_archive.archive_room(room_id);
                    }),
                    on_open_image_preview: {
                        let tx = backend.ui_tx.clone();
                        Arc::new(move |items, active_index| {
                            let _ = tx.try_send(BackendMsg::OpenImagePreview {
                                items,
                                active_index,
                            });
                        })
                    },
                    on_open_loopback_url: {
                        let tx = backend.ui_tx.clone();
                        Arc::new(move |url| {
                            let _ = tx.try_send(BackendMsg::OpenQaBrowserUrl(url));
                        })
                    },
                },
            );
            let backend_for_room_send_opts = backend.clone();
            let backend_for_bot_prompt_opts = backend.clone();
            let backend_for_bot_prompt_attachments = backend.clone();
            let backend_for_bot_write_mode = backend.clone();
            let backend_for_bot_stop_conv = backend.clone();
            let backend_for_room_send_attachments = backend.clone();
            let backend_for_room_halt_bot = backend.clone();
            let backend_for_room_card_commit = backend.clone();
            let backend_for_bot_page = backend.clone();
            let backend_for_room_page = backend.clone();
            let backend_for_tool_blob = backend.clone();
            let backend_for_bot_instructions_upgrade = backend.clone();
            let backend_for_room_summarize_chain = backend.clone();
            let backend_for_room_delete_queue = backend.clone();
            let bots_connect_tx = backend.ui_tx.clone();
            pane.on_refresh_models = Some(Arc::new(move |pid| {
                backend_for_bots_refresh_models.refresh_provider_models(pid);
            }));
            pane.on_connect_provider = Some(Arc::new(move |pid| {
                let _ = bots_connect_tx.try_send(BackendMsg::OpenProviderConnect(pid));
            }));
            pane.on_summarize_room_chain = Some(Arc::new(move |rid, stop_active| {
                backend_for_room_summarize_chain.summarize_room_chain(rid, stop_active);
            }));
            pane.on_delete_room_queue_item = Some(Arc::new(move |rid, qid| {
                backend_for_room_delete_queue.delete_room_queue_item(rid, qid);
            }));
            pane.on_save_subagent_config = Some(Arc::new(move |bot_id, config| {
                backend_for_bot_subagents.patch_bot_subagent_config(bot_id, config);
            }));
            pane.on_computer_takeover = Some(Arc::new(move |bot_id, mode| {
                backend_for_bot_computer_takeover.set_bot_computer_takeover(bot_id, mode);
            }));
            pane.on_computer_stop = Some(Arc::new(move |bot_id| {
                backend_for_bot_computer_stop.stop_bot_computer(bot_id);
            }));
            pane.on_run_prompt_with_deep_drill =
                Some(Arc::new(move |bot_id, prompt, deep_drill| {
                    backend_for_bot_prompt_opts
                        .run_bot_prompt_with_options(bot_id, prompt, deep_drill);
                }));
            pane.on_run_prompt_with_attachments =
                Some(Arc::new(move |bot_id, prompt, deep_drill, attachments| {
                    backend_for_bot_prompt_attachments.run_bot_prompt_with_options_and_attachments(
                        bot_id,
                        prompt,
                        deep_drill,
                        attachments,
                    );
                }));
            pane.on_set_write_mode = Some(Arc::new(move |bot_id, write_mode| {
                backend_for_bot_write_mode.update_bot_write_mode(bot_id, write_mode);
            }));
            pane.on_stop_bot_conversation = Some(Arc::new(move |bot_id, conv_id| {
                backend_for_bot_stop_conv.stop_bot_conversation(bot_id, conv_id);
            }));
            pane.on_send_room_message_options = Some(Arc::new(move |room_id, req| {
                backend_for_room_send_opts.send_room_message_with_options(room_id, req);
            }));
            pane.on_send_room_message_with_attachments =
                Some(Arc::new(move |room_id, req, attachments| {
                    backend_for_room_send_attachments
                        .send_room_message_with_options_and_attachments(room_id, req, attachments);
                }));
            pane.on_halt_room_bot = Some(Arc::new(move |room_id, bot_id| {
                backend_for_room_halt_bot.halt_room_bot(room_id, bot_id);
            }));
            pane.on_commit_room_card = Some(Arc::new(move |click| {
                backend_for_room_card_commit.commit_room_card(
                    click.room_id,
                    click.card_id,
                    desk_protocol::CommitRoomCardRequest {
                        action_kind: click.action_kind.as_str().to_string(),
                        option_id: click.option_id,
                        params: click.params,
                    },
                    click.bot_id,
                );
            }));
            pane.on_load_bot_messages_page = Some(Arc::new(move |req| {
                backend_for_bot_page.load_bot_messages_page(
                    req.bot_id,
                    req.conversation_id,
                    req.before_seq,
                    req.limit,
                    req.request_generation,
                );
            }));
            pane.on_load_room_messages_page = Some(Arc::new(move |room_id, before_seq, limit| {
                backend_for_room_page.load_room_messages_page(room_id, before_seq, limit);
            }));
            pane.on_load_tool_output_blob = Some(Arc::new(move |blob_id| {
                backend_for_tool_blob.load_tool_output_blob(blob_id);
            }));
            pane.on_upgrade_bot_instructions = Some(Arc::new(move |upgrades| {
                for (bot_id, instructions) in upgrades {
                    backend_for_bot_instructions_upgrade.patch_bot_settings(
                        bot_id,
                        desk_protocol::BotPatchRequest {
                            instructions_md: Some(instructions),
                            ..Default::default()
                        },
                    );
                }
            }));
            let backend_for_skill_import = backend.clone();
            pane.on_import_bot_skill_zip = Some(Arc::new(move |bot_id, zip_base64, filename| {
                backend_for_skill_import.import_bot_skill_zip(bot_id, zip_base64, filename);
            }));
            let backend_for_skill_unpin = backend.clone();
            pane.on_unpin_bot_skill = Some(Arc::new(move |bot_id, skill_id| {
                backend_for_skill_unpin.unpin_bot_skill(bot_id, skill_id);
            }));
            let backend_for_tone_upload = backend.clone();
            pane.on_upload_bot_tone = Some(Arc::new(move |bot_id, filename, content| {
                backend_for_tone_upload.upload_bot_tone_file(bot_id, filename, content);
            }));
            let backend_for_tone_remove = backend.clone();
            pane.on_remove_bot_tone = Some(Arc::new(move |bot_id| {
                backend_for_tone_remove.remove_bot_tone_file(bot_id);
            }));
            pane
        });

        let backend_conn_refresh = backend.clone();
        let backend_conn_test = backend.clone();
        let backend_conn_sync = backend.clone();
        let backend_conn_delete = backend.clone();
        let conn_wizard_tx = backend.ui_tx.clone();
        let conn_mobile_tx = backend.ui_tx.clone();
        let conn_client_slot = client_slot.clone();
        let conn_runtime = backend.runtime.clone();
        let connections_pane = cx.new(|cx| {
            let mut pane = ConnectionsPane::new(
                cx,
                ConnectionsPaneCallbacks {
                    on_refresh: Arc::new(move || {
                        backend_conn_refresh.refresh_connectors();
                    }),
                    on_open_wizard: Arc::new(move |kind| {
                        let _ = conn_wizard_tx.try_send(BackendMsg::OpenConnectWizard(kind));
                    }),
                    on_open_mobile_pairing: Arc::new(move || {
                        let _ = conn_mobile_tx.try_send(BackendMsg::OpenMobilePairing);
                    }),
                    on_test_connector: Arc::new(move |id| {
                        backend_conn_test.test_connector(id);
                    }),
                    on_sync_connector: Arc::new(move |id| {
                        backend_conn_sync.sync_connector(id);
                    }),
                    on_delete_connector: Arc::new(move |id| {
                        backend_conn_delete.delete_connector(id);
                    }),
                },
            );
            pane.set_backend_context(conn_client_slot, conn_runtime, cx);
            pane
        });

        let agent_cfg_client_slot = client_slot.clone();
        let agent_cfg_runtime = backend.runtime.clone();
        let agent_cfg_back_tx = backend.ui_tx.clone();
        let agent_cfg_style_tx = backend.ui_tx.clone();
        let agent_cfg_sync_backend = backend.clone();
        let agent_config_pane = cx.new(|cx| {
            let mut pane = AgentConfigPane::new(cx);
            pane.set_on_back_to_settings(Arc::new(move |_, _| {
                let _ = agent_cfg_back_tx.try_send(BackendMsg::NavigateSettings);
            }));
            pane.set_on_open_response_style_settings(Arc::new(move |_, _| {
                let _ = agent_cfg_style_tx.try_send(BackendMsg::NavigateSettingsGeneral);
            }));
            pane.set_on_sync_cli(Arc::new(move |project_id| {
                agent_cfg_sync_backend.sync_agent_config_to_cli(project_id, None);
            }));
            pane.set_backend_context(agent_cfg_client_slot, agent_cfg_runtime, cx);
            pane
        });

        let mobile_refresh_backend = backend.clone();
        let mobile_pair_backend = backend.clone();
        let mobile_pair_gen_backend = backend.clone();
        let mobile_ts_toggle_backend = backend.clone();
        let mobile_ts_toggle_scoped_backend = backend.clone();
        let mobile_ts_pair_backend = backend.clone();
        let mobile_ts_pair_gen_backend = backend.clone();
        let mobile_revoke_backend = backend.clone();
        let mobile_revoke_all_backend = backend.clone();
        let mobile_close_tx = backend.ui_tx.clone();
        let mobile_pairing_view = cx.new(|cx| {
            let mut view = MobilePairingView::new(
                cx,
                MobilePairingCallbacks {
                    on_refresh: Arc::new(move || {
                        mobile_refresh_backend.refresh_network_status();
                    }),
                    on_issue_mobile_pair: Arc::new(move |scope| {
                        mobile_pair_backend.issue_mobile_pair(Some(scope));
                    }),
                    on_toggle_tailscale: Arc::new(move |enabled| {
                        mobile_ts_toggle_backend.set_tailscale_enabled(
                            enabled,
                            desk_protocol::MobileScope::MobileStandard,
                        );
                    }),
                    on_issue_tailscale_pair: Arc::new(move |scope| {
                        mobile_ts_pair_backend.issue_tailscale_pair(scope);
                    }),
                    on_revoke_device: Arc::new(move |device_id| {
                        mobile_revoke_backend.revoke_network_device(device_id);
                    }),
                    on_revoke_all_devices: Arc::new(move || {
                        mobile_revoke_all_backend.revoke_all_network_devices();
                    }),
                    on_close: Arc::new(move || {
                        let _ = mobile_close_tx.try_send(BackendMsg::CloseMobilePairing);
                    }),
                },
            );
            view.set_scoped_callbacks(
                Arc::new(move |enabled, scope, req_gen| {
                    mobile_ts_toggle_scoped_backend
                        .set_tailscale_enabled_with_gen(enabled, scope, req_gen);
                }),
                Arc::new(move |scope, allow_loopback, req_gen| {
                    mobile_pair_gen_backend.issue_mobile_pair_with_loopback_gen(
                        Some(scope),
                        allow_loopback,
                        req_gen,
                    );
                }),
                Arc::new(move |scope, req_gen| {
                    mobile_ts_pair_gen_backend.issue_tailscale_pair_with_gen(scope, req_gen);
                }),
            );
            view
        });

        let diff_backend_reload = backend.clone();
        let diff_backend_refresh = backend.clone();
        let diff_backend_read = backend.clone();
        let sid_for_diff_reload = session_slot.clone();
        let sid_for_diff_refresh = session_slot.clone();
        let diff_gen = Arc::new(AtomicU64::new(0));
        let files_gen = Arc::new(AtomicU64::new(0));
        let file_content_gen = Arc::new(AtomicU64::new(0));
        let git_status_gen = Arc::new(AtomicU64::new(0));
        let diff_gen_reload = diff_gen.clone();
        let files_gen_reload = files_gen.clone();
        let git_gen_reload = git_status_gen.clone();
        let diff_gen_refresh = diff_gen.clone();
        let files_gen_refresh = files_gen.clone();
        let git_gen_refresh = git_status_gen.clone();
        let file_content_gen_cb = file_content_gen.clone();
        let diff_client_slot = client_slot.clone();
        let diff_runtime = backend.runtime.clone();
        let diff_runtime_for_browser = diff_runtime.clone();
        let initial_client = backend.current_desk_client();
        let diff_pane = cx.new(|cx| {
            let mut pane = DiffPane::new(
                cx,
                initial_diff_scope,
                diff_runtime,
                DiffPaneCallbacks {
                    on_browser_request: Arc::new(|_, _| {}),
                    on_reload: Arc::new(move |scope_choice, turn_id| {
                        if let Some(sid) = sid_for_diff_reload.lock().expect("sid").clone() {
                            let d_gen = diff_gen_reload.fetch_add(1, Ordering::Relaxed) + 1;
                            let f_gen = files_gen_reload.fetch_add(1, Ordering::Relaxed) + 1;
                            let g_gen = git_gen_reload.fetch_add(1, Ordering::Relaxed) + 1;
                            let scope = to_proto_scope(scope_choice, turn_id);
                            diff_backend_reload.request_diff(sid.clone(), d_gen, scope);
                            diff_backend_reload.load_session_files(sid.clone(), f_gen);
                            diff_backend_reload.load_session_git_status(sid, g_gen);
                        }
                    }),
                    on_refresh_all: Arc::new(move |scope_choice, turn_id| {
                        if let Some(sid) = sid_for_diff_refresh.lock().expect("sid").clone() {
                            let d_gen = diff_gen_refresh.fetch_add(1, Ordering::Relaxed) + 1;
                            let f_gen = files_gen_refresh.fetch_add(1, Ordering::Relaxed) + 1;
                            let g_gen = git_gen_refresh.fetch_add(1, Ordering::Relaxed) + 1;
                            let scope = to_proto_scope(scope_choice, turn_id);
                            diff_backend_refresh.request_diff(sid.clone(), d_gen, scope);
                            diff_backend_refresh.load_session_files(sid.clone(), f_gen);
                            diff_backend_refresh.load_session_git_status(sid, g_gen);
                        }
                    }),
                    on_read_file: Arc::new(move |sid, path| {
                        let c_gen = file_content_gen_cb.fetch_add(1, Ordering::Relaxed) + 1;
                        diff_backend_read.read_session_file(sid, path, c_gen);
                    }),
                },
            );
            pane.set_browser_backend_context(diff_client_slot, diff_runtime_for_browser, cx);
            pane.set_workbench_client(initial_client, cx);
            pane
        });

        let backend_for_modal = backend.clone();
        let backend_for_modal_refresh_models = backend.clone();
        let pending_start_for_modal = pending_start_submit.clone();
        let modal_close_tx = backend.ui_tx.clone();
        let new_session_modal = cx.new(|cx| {
            let mut modal = NewSessionModal::new(
                cx,
                Arc::new(move |submit| {
                    *pending_start_for_modal.lock().expect("pending_start") = Some(submit.clone());
                    backend_for_modal.start_session(submit);
                }),
                Arc::new(move || {
                    let _ = modal_close_tx
                        .try_send(BackendMsg::SessionStarted(Ok(StartSessionOutcome::Skipped)));
                }),
            );
            let modal_connect_tx = backend.ui_tx.clone();
            modal.on_refresh_models = Some(Arc::new(move |pid| {
                backend_for_modal_refresh_models.refresh_provider_models(pid);
            }));
            modal.on_connect_provider = Some(Arc::new(move |pid| {
                let _ = modal_connect_tx.try_send(BackendMsg::OpenProviderConnect(pid));
            }));
            modal
        });

        let qa_refresh_tx = backend.ui_tx.clone();
        let qa_backend_create = backend.clone();
        let qa_backend_approve = backend.clone();
        let qa_backend_cancel = backend.clone();
        let qa_backend_rerun = backend.clone();
        let qa_backend_discard = backend.clone();
        let qa_browser_open = backend.ui_tx.clone();
        let qa_client_slot = client_slot.clone();
        let qa_runtime = backend.runtime.clone();
        let qa_pane = cx.new(|cx| {
            let mut pane = QaPane::new(QaPaneCallbacks {
                on_open_browser: Arc::new(move || {
                    let _ = qa_browser_open.try_send(BackendMsg::OpenQaBrowser);
                }),
                on_refresh: Arc::new(move |pid, run| {
                    let _ = qa_refresh_tx.try_send(BackendMsg::RequestQaRefresh {
                        project_id: pid,
                        af_run: run,
                    });
                }),
                on_create_request: Arc::new(move |pid, run, platforms| {
                    qa_backend_create.create_qa_request(pid, run, platforms);
                }),
                on_approve_request: Arc::new(move |req_id, sha| {
                    qa_backend_approve.approve_qa_request(req_id, sha);
                }),
                on_cancel_job: Arc::new(move |req_id, platform, attempt| {
                    qa_backend_cancel.cancel_qa_job(req_id, platform, attempt);
                }),
                on_rerun_job: Arc::new(move |req_id, platform| {
                    qa_backend_rerun.rerun_qa_job(req_id, platform);
                }),
                on_discard_request: Arc::new(move |req_id| {
                    qa_backend_discard.discard_qa_request(req_id);
                }),
            });
            pane.set_backend_context(qa_client_slot, qa_runtime, cx);
            pane
        });

        let mut surface_state = SurfaceState::default();
        if initial_server_error.is_some() || initial_remote_attach_progress.is_some() {
            surface_state.on_transport_closed(
                initial_server_error
                    .clone()
                    .unwrap_or_else(|| "원격 서버에 붙지 못했습니다".to_string()),
            );
        } else {
            surface_state.on_heartbeat_ok(current_hms());
        }
        if let Some(mode) = initial_host_mode {
            surface_state.set_host_mode(mode, initial_connection_mode.is_remote(), None);
        }

        let backend_for_add_bot = backend.clone();
        let backend_for_create_room = backend.clone();
        let backend_for_create_room_preset = backend.clone();
        let backend_for_save_instructions = backend.clone();
        let backend_for_modal_subagents = backend.clone();
        let backend_for_add_bot_refresh_models = backend.clone();
        let backend_for_load_tpl = backend.clone();
        let backend_for_preview_tpl = backend.clone();
        let backend_for_preview_link = backend.clone();
        let backend_for_preview_bundle = backend.clone();
        let backend_for_commit_import = backend.clone();
        let add_bot_close_tx = backend.ui_tx.clone();
        let add_bot_open_tx = backend.ui_tx.clone();
        let add_bot_modal = cx.new(|cx| {
            let mut modal = AddBotModal::new(
                cx,
                Arc::new(move |req| {
                    backend_for_add_bot.create_bot(req);
                }),
                Arc::new(move || {
                    let _ = add_bot_close_tx.try_send(BackendMsg::CloseAddBotModal);
                }),
            );
            modal.set_on_save_instructions(Arc::new(move |bot_id, instructions| {
                backend_for_save_instructions.patch_bot_settings(
                    bot_id,
                    desk_protocol::BotPatchRequest {
                        instructions_md: Some(instructions),
                        ..Default::default()
                    },
                );
            }));
            modal.set_on_save_subagent_config(Arc::new(move |bot_id, config| {
                backend_for_modal_subagents.patch_bot_subagent_config(bot_id, config);
            }));
            modal.set_on_refresh_models(Arc::new(move |pid| {
                backend_for_add_bot_refresh_models.refresh_provider_models(pid);
            }));
            modal.set_on_create_room(Arc::new(move |req| {
                backend_for_create_room.create_room(req);
            }));
            modal.set_on_create_room_preset(Arc::new(move |plan| {
                backend_for_create_room_preset.create_room_with_preset_bots(plan);
            }));
            modal.set_on_open_bot(Arc::new(move |bot_id| {
                let _ = add_bot_open_tx.try_send(BackendMsg::CloseAddBotModal);
                let _ = add_bot_open_tx.try_send(BackendMsg::SelectBot(bot_id));
            }));
            modal.set_import_handlers(AddBotImportHandlers {
                on_load_templates: Some(Arc::new(move || {
                    backend_for_load_tpl.load_bot_templates();
                })),
                on_preview_template: Some(Arc::new(move |template_id, pack_version| {
                    backend_for_preview_tpl.preview_bot_template(template_id, pack_version);
                })),
                on_preview_link: Some(Arc::new(move |url, sha, slug| {
                    backend_for_preview_link.preview_link_import(url, sha, slug);
                })),
                on_preview_bundle: Some(Arc::new(move |raw, file_name, slug| {
                    backend_for_preview_bundle.preview_bundle_import(raw, file_name, slug);
                })),
                on_commit_import: Some(Arc::new(move |preview, files, epoch| {
                    backend_for_commit_import.approve_and_commit_bot_import(preview, files, epoch);
                })),
            });
            modal
        });
        let backend_for_add_project = backend.clone();
        let add_project_close_tx = backend.ui_tx.clone();
        let add_project_modal = cx.new(|cx| {
            AddProjectModal::new(
                cx,
                Arc::new(move |source| {
                    backend_for_add_project.add_project(source);
                }),
                Arc::new(move || {
                    let _ = add_project_close_tx.try_send(BackendMsg::CloseAddProjectModal);
                }),
            )
        });
        let mcp_refresh_backend = backend.clone();
        let mcp_open_tx = backend.ui_tx.clone();
        let mcp_connector_open_tx = backend.ui_tx.clone();
        let mcp_test_backend = backend.clone();
        let mcp_toggle_backend = backend.clone();
        let mcp_uninstall_backend = backend.clone();
        let mcp_marketplace_pane = cx.new(|cx| {
            McpMarketplacePane::new(
                cx,
                McpMarketplaceCallbacks {
                    on_refresh: Arc::new(move || {
                        mcp_refresh_backend.refresh_mcp_marketplace();
                        mcp_refresh_backend.refresh_connectors();
                    }),
                    on_open_install: Arc::new(move |entry, existing| {
                        let _ = mcp_open_tx.try_send(BackendMsg::OpenMcpMarketplaceInstall {
                            entry: Box::new(entry),
                            existing: existing.map(Box::new),
                        });
                    }),
                    on_test_install: Arc::new(move |install_id| {
                        mcp_test_backend.test_mcp_marketplace_install(install_id);
                    }),
                    on_toggle_install: Arc::new(move |install_id, enabled| {
                        mcp_toggle_backend.toggle_mcp_marketplace_install(install_id, enabled);
                    }),
                    on_uninstall: Arc::new(move |install_id| {
                        mcp_uninstall_backend.uninstall_mcp_marketplace(install_id);
                    }),
                    on_open_connector_wizard: Arc::new(move |kind| {
                        let _ = mcp_connector_open_tx
                            .try_send(BackendMsg::OpenConnectWizard(Some(kind)));
                    }),
                },
            )
        });
        let mcp_preview_backend = backend.clone();
        let mcp_preview_test_backend = backend.clone();
        let mcp_confirm_backend = backend.clone();
        let mcp_close_tx = backend.ui_tx.clone();
        let mcp_install_modal = cx.new(|cx| {
            McpInstallModal::new(
                cx,
                McpInstallCallbacks {
                    on_request_preview: Arc::new(move |req| {
                        mcp_preview_backend.preview_mcp_marketplace(req);
                    }),
                    on_test_preview: Arc::new(move |req| {
                        mcp_preview_test_backend.preview_test_mcp_marketplace(req);
                    }),
                    on_confirm_install: Arc::new(move |req| {
                        mcp_confirm_backend.install_mcp_marketplace(req);
                    }),
                    on_close: Arc::new(move || {
                        let _ = mcp_close_tx.try_send(BackendMsg::CloseMcpMarketplaceInstall);
                    }),
                },
            )
        });
        let backend_for_routine_save = backend.clone();
        let routine_close_tx = backend.ui_tx.clone();
        let routine_modal = cx.new(|cx| {
            RoutineModal::new(
                cx,
                Arc::new(move |payload| match payload {
                    RoutineSavePayload::Create { bot_id, request } => {
                        backend_for_routine_save.create_bot_routine(bot_id, request);
                    }
                    RoutineSavePayload::Patch {
                        bot_id,
                        routine_id,
                        patch,
                    } => {
                        backend_for_routine_save.patch_bot_routine(bot_id, routine_id, patch, true);
                    }
                    RoutineSavePayload::Delete { bot_id, routine_id } => {
                        backend_for_routine_save.delete_bot_routine(bot_id, routine_id, true);
                    }
                }),
                Arc::new(move || {
                    let _ = routine_close_tx.try_send(BackendMsg::CloseRoutineModal);
                }),
            )
        });
        let backend_for_workflow_save = backend.clone();
        let workflow_close_tx = backend.ui_tx.clone();
        let workflow_modal = cx.new(|cx| {
            WorkflowModal::new(
                cx,
                Arc::new(move |payload| match payload {
                    WorkflowSavePayload::Create { bot_id, request } => {
                        backend_for_workflow_save.create_bot_workflow(bot_id, request);
                    }
                    WorkflowSavePayload::Patch {
                        bot_id,
                        workflow_id,
                        patch,
                    } => {
                        backend_for_workflow_save.patch_bot_workflow(bot_id, workflow_id, patch);
                    }
                }),
                Arc::new(move || {
                    let _ = workflow_close_tx.try_send(BackendMsg::CloseWorkflowModal);
                }),
            )
        });

        let backend_af_wf_refresh = backend.clone();
        let backend_af_wf_refresh_models = backend.clone();
        let backend_af_wf_check = backend.clone();
        let backend_af_wf_save = backend.clone();
        let backend_af_wf_delete = backend.clone();
        let backend_af_wf_kit = backend.clone();
        let backend_af_wf_model_default = backend.clone();
        let backend_af_wf_apply_all = backend.clone();
        let af_wf_save_registry = provider_registry_slot.clone();
        let af_wf_comp_save_registry = provider_registry_slot.clone();
        let af_wf_bulk_registry = provider_registry_slot.clone();
        let af_wf_close_tx = backend.ui_tx.clone();
        let af_workflow_modal = cx.new(|cx| {
            AfWorkflowModal::new(
                cx,
                AfWorkflowModalCallbacks {
                    on_refresh: Arc::new(move |connection, pid| {
                        backend_af_wf_refresh.list_af_compositions(connection, pid);
                    }),
                    on_refresh_models: Arc::new(move |provider_id| {
                        backend_af_wf_refresh_models.refresh_provider_models(provider_id);
                    }),
                    on_check: Arc::new(move |pid, yaml| {
                        backend_af_wf_check.check_af_composition(pid, yaml);
                    }),
                    on_save: Arc::new(move |save, req| {
                        let registry = af_wf_comp_save_registry
                            .lock()
                            .expect("provider_registry")
                            .clone();
                        backend_af_wf_save.save_af_composition(save, req, registry);
                    }),
                    on_delete: Arc::new(move |pid, id| {
                        backend_af_wf_delete.delete_af_composition(pid, id);
                    }),
                    on_install_kit: Arc::new(move |pid| {
                        backend_af_wf_kit.install_project_kit(pid);
                    }),
                    on_save_model_default: Arc::new(move |connection, key, default| {
                        let registry = af_wf_save_registry
                            .lock()
                            .expect("provider_registry")
                            .clone();
                        let normalized = default
                            .map(|d| d.normalized_with_registry(&registry))
                            .filter(|d| !d.is_empty());
                        let patch =
                            af_workflow_codec::build_workflow_default_settings_patch_with_registry(
                                &registry,
                                &key,
                                normalized.as_ref(),
                            );
                        backend_af_wf_model_default.save_af_workflow_model_defaults(
                            connection,
                            vec![key],
                            normalized,
                            false,
                            patch,
                        );
                    }),
                    on_apply_all_model_defaults: Arc::new(move |connection, keys, default| {
                        let registry = af_wf_bulk_registry
                            .lock()
                            .expect("provider_registry")
                            .clone();
                        let normalized = default
                            .map(|d| d.normalized_with_registry(&registry))
                            .filter(|d| !d.is_empty());
                        let patch = af_workflow_codec::build_bulk_workflow_defaults_settings_patch(
                            &registry,
                            &keys,
                            normalized.as_ref(),
                        );
                        backend_af_wf_apply_all.save_af_workflow_model_defaults(
                            connection, keys, normalized, true, patch,
                        );
                    }),
                    on_close: Arc::new(move || {
                        let _ = af_wf_close_tx.try_send(BackendMsg::CloseAfWorkflowModal);
                    }),
                },
            )
        });
        let backend_review_refresh = backend.clone();
        let backend_review_save = backend.clone();
        let backend_review_floor = backend.clone();
        af_workflow_modal.update(cx, |modal, _| {
            modal.set_review_callbacks(ReviewPanelCallbacks {
                on_refresh: Arc::new(move |connection, project_id| {
                    backend_review_refresh.refresh_af_review_status(connection, project_id);
                }),
                on_save_config: Arc::new(move |connection, req| {
                    backend_review_save.update_af_review_config(connection, req);
                }),
                on_set_floor: Arc::new(move |connection, req| {
                    backend_review_floor.set_af_review_floor(connection, req);
                }),
            });
        });

        let pending_af_start_open_tasks_pr = Arc::new(AtomicBool::new(false));
        let af_start_callbacks =
            build_af_start_modal_callbacks(&backend, &pending_af_start_open_tasks_pr);
        let af_start_modal = cx.new(|cx| AfStartTaskModal::new(cx, af_start_callbacks));

        let backend_wiz_upsert = backend.clone();
        let backend_wiz_oauth_start = backend.clone();
        let backend_wiz_oauth_complete = backend.clone();
        let wizard_close_tx = backend.ui_tx.clone();
        let connect_wizard_modal = cx.new(|cx| {
            ConnectWizardModal::new(
                cx,
                ConnectWizardCallbacks {
                    on_submit_upsert: Arc::new(move |req| {
                        backend_wiz_upsert.upsert_and_test_connector(req);
                    }),
                    on_start_oauth: Arc::new(move |id, req| {
                        backend_wiz_oauth_start.start_connector_oauth(id, req);
                    }),
                    on_complete_oauth: Arc::new(move |id, req| {
                        backend_wiz_oauth_complete.complete_connector_oauth(id, req);
                    }),
                    on_open_url: Arc::new(move |url| {
                        let trimmed = url.trim();
                        if trimmed.starts_with("https://")
                            || crate::backend::is_allowed_local_browser_url(trimmed)
                        {
                            #[cfg(target_os = "macos")]
                            {
                                let _ = std::process::Command::new("open").arg(trimmed).spawn();
                            }
                        }
                    }),
                    on_close: Arc::new(move || {
                        let _ = wizard_close_tx.try_send(BackendMsg::CloseConnectWizard);
                    }),
                },
            )
        });
        let add_account_modal = Self::new_account_modal(&backend, 0, cx);
        let backend_sched_reload = backend.clone();
        let backend_sched_edit = backend.clone();
        let backend_sched_run = backend.clone();
        let backend_sched_pause = backend.clone();
        let backend_sched_delete = backend.clone();
        let backend_hs_refresh = backend.clone();
        let hs_client_slot = client_slot.clone();
        let hs_runtime = backend.runtime.clone();
        let backend_hs_hill_climb = backend.clone();
        let health_studio_pane = cx.new(|cx| {
            let mut pane = HealthStudioPane::new(
                ThemeMode::Dark,
                HealthStudioCallbacks {
                    on_refresh: Arc::new(move |days, request_gen| {
                        backend_hs_refresh.fetch_health_studio(days, request_gen);
                    }),
                    on_create_repro_plan: Arc::new(|_| {}),
                    on_decide_repro_plan: Arc::new(|_, _| {}),
                    on_start_hill_climb: Arc::new(move |req| {
                        backend_hs_hill_climb.start_hill_climb_run(req);
                    }),
                },
                cx,
            );
            pane.set_backend_context(hs_client_slot, hs_runtime);
            pane
        });
        let sched_new_tx = backend.ui_tx.clone();
        let sched_open_bot_tx = backend.ui_tx.clone();
        let sched_open_auto_tx = backend.ui_tx.clone();
        let sched_default_bot_slot = schedule_default_bot_slot.clone();
        let schedule_pane = cx.new(|cx| {
            SchedulePane::new(
                cx,
                SchedulePaneCallbacks {
                    on_reload_range: Arc::new(
                        move |request_gen, start_ms, end_ms, tz_offset_minutes| {
                            backend_sched_reload.load_schedule_calendar(
                                request_gen,
                                start_ms,
                                end_ms,
                                tz_offset_minutes,
                                25,
                            );
                        },
                    ),
                    on_new_schedule: Arc::new(move || {
                        if let Some(bot_id) =
                            sched_default_bot_slot.lock().expect("sched_bot").clone()
                        {
                            let _ = sched_new_tx.try_send(BackendMsg::OpenRoutineModal {
                                bot_id,
                                routine: None,
                            });
                        } else {
                            let _ = sched_new_tx.try_send(BackendMsg::OpenAddBotModal);
                        }
                    }),
                    on_edit_routine: Arc::new(move |bot_id, routine_id| {
                        backend_sched_edit.open_schedule_routine_for_edit(bot_id, routine_id);
                    }),
                    on_run_routine: Arc::new(move |bot_id, routine_id| {
                        backend_sched_run.run_bot_routine(bot_id, routine_id);
                    }),
                    on_toggle_pause: Arc::new(move |bot_id, routine_id, paused| {
                        backend_sched_pause.patch_bot_routine(
                            bot_id,
                            routine_id,
                            desk_protocol::PatchBotRoutineRequest {
                                paused: Some(paused),
                                ..Default::default()
                            },
                            false,
                        );
                    }),
                    on_delete_routine: Arc::new(move |bot_id, routine_id| {
                        backend_sched_delete.delete_bot_routine(bot_id, routine_id, false);
                    }),
                    on_open_bot: Arc::new(move |bot_id| {
                        let _ = sched_open_bot_tx.try_send(BackendMsg::SelectBot(bot_id));
                    }),
                    on_open_automations: Arc::new(move || {
                        let _ = sched_open_auto_tx.try_send(BackendMsg::NavigateAutomations);
                    }),
                },
            )
        });

        let auto_sched_tx = backend.ui_tx.clone();
        let auto_sess_tx = backend.ui_tx.clone();
        let auto_runtime = backend.runtime.clone();
        let automations_pane = cx.new(|cx| {
            AutomationsPane::new(
                cx,
                auto_runtime,
                AutomationsPaneCallbacks {
                    on_open_schedule: Arc::new(move || {
                        let _ = auto_sched_tx.try_send(BackendMsg::SelectSchedule);
                    }),
                    on_open_session: Arc::new(move |sid| {
                        let _ = auto_sess_tx.try_send(BackendMsg::SelectSession(sid));
                    }),
                },
            )
        });

        let fi_runtime = backend.runtime.clone();
        let control_backend = backend.clone();
        let factory_stop = cx.new(|_| {
            FactoryStopControl::new(move |request| control_backend.request_factory_control(request))
        });
        let factory_incidents_pane =
            cx.new(|cx| FactoryIncidentsPane::new(cx, fi_runtime, factory_stop.clone()));

        let st_sess_tx = backend.ui_tx.clone();
        let st_runtime = backend.runtime.clone();
        let studios_think_pane = cx.new(|cx| {
            StudiosThinkPane::new(
                cx,
                st_runtime,
                StudiosThinkCallbacks {
                    on_open_session: Arc::new(move |sid| {
                        let _ = st_sess_tx.try_send(BackendMsg::SelectSession(sid));
                    }),
                },
            )
        });

        let settings_pane = Self::new_settings_pane(
            &backend,
            0,
            &settings_document_connection,
            factory_stop.clone(),
            cx,
        );

        let backend_search = backend.clone();
        let search_jump_tx = backend.ui_tx.clone();
        let search_jump_close_tx = backend.ui_tx.clone();
        let search_close_tx = backend.ui_tx.clone();
        let global_search_modal = cx.new(|cx| {
            GlobalSearchModal::new(
                cx,
                GlobalSearchCallbacks {
                    on_search: Arc::new(move |request_gen, query, append| {
                        backend_search.search_transcripts(request_gen, query, append);
                    }),
                    on_jump: Arc::new(move |session_id, thread_id, anchor_item_id| {
                        let _ = search_jump_close_tx.try_send(BackendMsg::CloseGlobalSearchModal);
                        let _ = search_jump_tx.try_send(BackendMsg::JumpToSearchHit {
                            session_id,
                            thread_id,
                            anchor_item_id,
                        });
                    }),
                    on_close: Arc::new(move || {
                        let _ = search_close_tx.try_send(BackendMsg::CloseGlobalSearchModal);
                    }),
                },
            )
        });

        let backend_rep_report = backend.clone();
        let backend_rep_bd = backend.clone();
        let backend_rep_lim = backend.clone();
        let backend_rep_bud = backend.clone();
        let backend_rep_set = backend.clone();
        let backend_rep_save = backend.clone();
        let backend_rep_sess = backend.clone();
        let backend_rep_proj = backend.clone();
        let backend_rep_csv = backend.clone();
        let rep_open_sess_tx = backend.ui_tx.clone();
        let rep_back_tx = backend.ui_tx.clone();
        let reports_pane = cx.new(|cx| {
            ReportsPane::new(
                cx,
                ReportsPaneCallbacks {
                    on_load_report: Arc::new(move |request_gen, query| {
                        backend_rep_report.load_usage_report(request_gen, query);
                    }),
                    on_load_breakdown: Arc::new(move |request_gen, req| {
                        backend_rep_bd.load_usage_breakdown(request_gen, req);
                    }),
                    on_load_limits: Arc::new(move || {
                        backend_rep_lim.load_usage_server_limits();
                    }),
                    on_load_budgets: Arc::new(move |tz_offset_minutes| {
                        backend_rep_bud.load_usage_budgets(tz_offset_minutes);
                    }),
                    on_load_settings: Arc::new(move || {
                        backend_rep_set.load_usage_settings();
                    }),
                    on_save_settings: Arc::new(move |settings| {
                        backend_rep_save.save_usage_settings(settings);
                    }),
                    on_load_session: Arc::new(move |request_gen, sid, query| {
                        backend_rep_sess.load_usage_session(request_gen, sid, query);
                    }),
                    on_load_project: Arc::new(move |pid| {
                        backend_rep_proj.load_usage_project(pid);
                    }),
                    on_export_csv: Arc::new(move |query| {
                        backend_rep_csv.export_usage_csv(query);
                    }),
                    on_open_session: Arc::new(move |sid| {
                        let _ = rep_open_sess_tx.try_send(BackendMsg::SelectSession(sid));
                    }),
                    on_back_to_settings: Arc::new(move || {
                        let _ = rep_back_tx.try_send(BackendMsg::NavigateSettings);
                    }),
                },
            )
        });

        let search_change_tx = backend.ui_tx.clone();
        let search_clear_tx = backend.ui_tx.clone();
        let provider_account_search_input = cx.new(|cx| {
            ProviderAccountSearchInput::new(
                cx,
                Arc::new(move |query| {
                    let _ = search_change_tx.try_send(BackendMsg::ProviderAccountSearch(
                        ProviderAccountSearchAction::SetQuery(query),
                    ));
                }),
                Arc::new(move || {
                    let _ = search_clear_tx.try_send(BackendMsg::ProviderAccountSearch(
                        ProviderAccountSearchAction::ClearQuery,
                    ));
                }),
            )
        });

        let center_mode = CenterMode::Home;

        let bench_enabled = bench.lock().expect("bench").has_output_path();
        let thread_gen = Arc::new(AtomicU64::new(0));
        let initial_show_diff = args.bench_report.is_some();
        let initial_generation = backend.connection_generation();

        let mut app = Self {
            args: args.clone(),
            task_pane,
            thread_pane,
            inbox_pane,
            bots_pane,
            connections_pane,
            agent_config_pane,
            diff_pane,
            qa_pane,
            new_session_modal,
            connect_wizard_modal,
            show_connect_wizard: false,
            pending_wizard_focus: false,
            mobile_pairing_view,
            show_mobile_pairing_modal: false,
            pending_mobile_pairing_focus: false,
            latest_connectors: Vec::new(),
            latest_gate: ConnectorGateState::default(),
            surface_state,
            connection_mode: initial_connection_mode,
            cloud_registry_path: resolve_registry_path(args.home.as_deref()),
            cloud_hosts_registry: resolve_registry_path(args.home.as_deref())
                .as_deref()
                .map(load_registry)
                .unwrap_or_default(),
            show_target_switcher_menu: false,
            remote_attach_progress: initial_remote_attach_progress,
            remote_attach_attempt_gen: Arc::new(AtomicU64::new(0)),
            remote_attach_revision_guard: MonotonicRevisionGuard::new(),
            state_revision_guard: MonotonicRevisionGuard::with_connection_epoch(initial_generation),
            host_status_revision_guard: MonotonicRevisionGuard::with_connection_epoch(
                initial_generation,
            ),
            qa_verdicts_by_run: HashMap::new(),
            pr_sha_by_run: HashMap::new(),
            af_attach_blocked_by_task: HashMap::new(),
            active_qa_run: None,
            show_new_session_modal: false,
            pending_modal_focus: false,
            add_bot_modal,
            show_add_bot_modal: false,
            pending_add_bot_focus: false,
            add_project_modal,
            show_add_project_modal: false,
            pending_add_project_focus: false,
            routine_modal,
            show_routine_modal: false,
            pending_routine_focus: false,
            workflow_modal,
            show_workflow_modal: false,
            pending_workflow_focus: false,
            af_workflow_modal,
            show_af_workflow_modal: false,
            pending_af_workflow_focus: false,
            af_start_modal,
            show_af_start_modal: false,
            pending_af_start_focus: false,
            pending_af_start_open_tasks_pr,
            af_compositions_by_project: HashMap::new(),
            add_account_modal,
            show_add_account_modal: false,
            pending_add_account_focus: false,
            provider_accounts_state: ProviderAccountsViewState::default(),
            pending_auth_expired_sessions: HashMap::new(),
            pending_account_reauth_recheck: None,
            provider_account_probe_request: None,
            provider_account_search_state: ProviderAccountSearchState::default(),
            provider_account_search_input,
            pending_account_search_focus: false,
            provider_accounts_slot,
            refreshing_usage: false,
            quota_connection_generation,
            settings_document_connection,
            factory_stop,
            status_bar_session_usage_cache: BoundedSessionUsageCache::new(
                MAX_SESSION_USAGE_CACHE_ENTRIES,
            ),
            status_bar_today_usage: None,
            status_bar_last_session_usage_fetch: None,
            status_bar_last_today_usage_fetch: None,
            hydration: SecondaryHydrationTracker::default(),
            failover_toast: None,
            resumable_sessions: Vec::new(),
            project_delete_blocker: None,
            pending_bot_focus: false,
            pending_thread_focus: false,
            new_task_draft_mode: false,
            starting_fresh_home: false,
            session_slot: session_slot.clone(),
            draft_project_slot,
            draft_model_slot,
            draft_models_by_project,
            pending_start_submit,
            pending_session_model_patches,
            session_model_patch_gen,
            limit_switch_modal: limit_switch_modal::LimitSwitchModal::new(cx),
            session_roles_slot,
            session_providers_slot,
            session_model_context_slot,
            explicit_model_override_sessions,
            picker_providers: Vec::new(),
            picker_catalog_loaded: false,
            settings_providers: serde_json::Value::Null,
            provider_registry: Default::default(),
            provider_registry_slot,
            sessions_meta: HashMap::new(),
            side_chat_sessions: HashSet::new(),
            slash_commands_scope_key: None,
            project_defaults: HashMap::new(),
            project_paths: HashMap::new(),
            af_workflow_defaults: HashMap::new(),
            pending_new_task_project_slot,
            thread_active_project_slot,
            pending_project_task_slot,
            workflow_target_project_slot,
            schedule_default_bot_slot,
            schedule_pane,
            health_studio_pane,
            settings_pane,
            reports_pane,
            global_search_modal,
            show_global_search_modal: false,
            pending_global_search_focus: false,
            search_return_focus: None,
            settings_page: SettingsPage::Native(SettingsTab::General),
            settings_navigation_scroll: ScrollHandle::new(),
            project_overview: None,
            project_overview_scroll: ScrollHandle::new(),
            project_archive_focus: cx.focus_handle(),
            settings_focus: cx.focus_handle(),
            pending_settings_focus: false,
            automations_pane,
            factory_incidents_pane,
            studios_think_pane,
            mcp_marketplace_pane,
            mcp_install_modal,
            show_mcp_install_modal: false,
            pending_mcp_install_focus: false,
            bot_options: Vec::new(),
            thread_gen,
            diff_gen,
            files_gen,
            file_content_gen,
            git_status_gen,
            last_active_session_was_running: false,
            center_mode,
            last_workspace_mode: center_mode,
            project_tab: ProjectTab::Chat,
            projects: Vec::new(),
            archived_project_ids: HashSet::new(),
            active_project_id: None,
            orchestrator_session_id: None,
            capabilities: None,
            ensured_orchestrator: false,
            project_target_epochs: HashMap::new(),
            home_mode_active_slot,
            home_project_target_slot,
            home_project_request_state:
                ui_components::home_project_request::HomeProjectRequestUiState::Idle,
            project_home_drafts: project_home_starters::IsolatedDraftStore::new(),
            pending_starter_prompt: None,
            pending_starter_modal_focus: false,
            pending_starter_focus_handle: cx.focus_handle(),
            starter_undo_snapshot: None,
            pending_target_suggestion: None,
            rooms_snapshot: Vec::new(),
            pending_delete_confirm: None,
            pending_delete_confirm_focus: false,
            delete_confirm_focus_handle: cx.focus_handle(),
            pending_removing_project_id: None,
            pending_archiving_session_ids: HashSet::new(),
            pending_archiving_session_snapshots: HashMap::new(),
            action_notice: None,
            pending_bot_composer_prefill: None,
            pending_new_project_starter: None,
            pending_project_draft_prefill: None,
            project_tasks_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            setup_state: SetupViewState::default(),
            setup_scroll: ScrollHandle::new(),
            factory_settings: None,
            workflow_records: Default::default(),
            workflow_drawer: Default::default(),
            factory_settings_busy: false,
            factory_settings_error: None,
            self_improvement_settings: None,
            self_improvement_settings_busy: false,
            self_improvement_settings_error: None,
            self_improvement_project_state: None,
            show_sidebar: true,
            right_panel: RightPanelSlotState::new(initial_show_diff),
            diff_manual_override: None,
            diff_file_count: 0,
            theme_mode: ThemeMode::Dark,
            backend: backend.clone(),
            bench: bench.clone(),
            bench_enabled,
            task_ready_scheduled: false,
            pending_task_ready_seq: None,
            diff_loaded_scheduled: false,
            pending_diff_loaded: None,
            active_session_id: args.session_id.clone(),
            active_bot_id: None,
            bots_count: 0,
            bot_roster_snapshot_at: None,
            startup_legacy_bot_sync_checked: HashSet::new(),
            bots_estop: false,
            initial_session_loaded: args.session_id.is_some(),
            server_error: initial_server_error.clone(),
            is_standalone_server: initial_is_standalone,
        };

        if let Some(sid) = args.session_id.clone()
            && initial_server_error.is_none()
        {
            app.load_session_surfaces(&sid, cx);
        }

        app.sync_factory_stop(cx);
        if initial_server_error.is_none() && app.remote_attach_progress.is_none() {
            app.backend.refresh_bots_summary();
            app.backend.fetch_host_status();
            app.backend.refresh_factory_settings();
            app.backend.refresh_self_improvement_settings();
            app.sync_status_bar_usage(true);
            let initial_generation = app.quota_connection_generation.load(Ordering::Acquire);
            app.setup_state.loading = true;
            app.backend.fetch_setup_status(initial_generation, false);
        }

        match app.center_mode {
            CenterMode::Home | CenterMode::Project => {
                app.thread_pane.read(cx).focus_handle.focus(window)
            }
            CenterMode::Confirm => app.inbox_pane.read(cx).focus_handle.focus(window),
            CenterMode::Bots => {
                app.bots_pane
                    .update(cx, |p, cx| p.focus_composer(window, cx));
            }
            CenterMode::Connections => app.connections_pane.read(cx).focus_handle.focus(window),
            CenterMode::AgentConfig => app.agent_config_pane.read(cx).focus_handle.focus(window),
            CenterMode::Schedule => app.schedule_pane.read(cx).focus_handle.focus(window),
            CenterMode::HealthStudio => app.health_studio_pane.read(cx).focus_handle.focus(window),
            CenterMode::Reports => app.reports_pane.read(cx).focus_handle.focus(window),
            CenterMode::Automations => app.automations_pane.read(cx).focus_handle.focus(window),
            CenterMode::FactoryIncidents => app
                .factory_incidents_pane
                .read(cx)
                .focus_handle
                .focus(window),
            CenterMode::StudiosThink => app.studios_think_pane.read(cx).focus_handle.focus(window),
            CenterMode::Settings | CenterMode::WorkspaceEmpty | CenterMode::Setup => {}
        }

        cx.spawn(async move |this, cx| {
            while let Ok(msg) = ui_rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.handle_backend_msg(msg, &session_slot, cx);
                    app.sync_bot_computer_stream(cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |app, cx| {
                    let now_ms = now_epoch_ms();
                    let before = app.surface_state.abort_entries.clone();
                    app.surface_state.on_tick(now_ms);
                    let mut changed = app.surface_state.abort_entries != before;
                    if let Some(toast) = app.failover_toast.as_mut() {
                        toast.advance(now_ms);
                        if toast.is_expired(now_ms) {
                            app.failover_toast = None;
                            changed = true;
                        }
                    }
                    if let Some(blocker) = app.project_delete_blocker.as_mut() {
                        blocker.timer.advance(now_ms);
                        if blocker.timer.is_expired(now_ms) {
                            app.project_delete_blocker = None;
                            changed = true;
                        }
                    }
                    let recovery_changed = app
                        .thread_pane
                        .update(cx, |pane, _| pane.tick_recovery_timer(now_ms));
                    if changed || recovery_changed {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let alive = this.update(cx, |app, _| {
                    if app.surface_state.connection.connected {
                        app.backend.refresh_usage_limits();
                        if app.center_mode == CenterMode::Reports {
                            app.backend.load_usage_server_limits();
                        }
                        app.sync_status_bar_usage(false);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        if let Some(quit_ms) = args.auto_quit_after_ms {
            let bench_on_quit = bench.clone();
            let backend_on_quit = backend.clone();
            cx.spawn(async move |_this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(quit_ms))
                    .await;
                bench_on_quit.lock().expect("bench").flush();
                backend_on_quit.shutdown();
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        }

        app
    }

    fn schedule_workspace_focus(&mut self) {
        match self.center_mode {
            CenterMode::Home | CenterMode::Project => {
                self.pending_thread_focus = true;
            }
            CenterMode::Bots => {
                self.pending_bot_focus = true;
            }
            _ => {}
        }
    }

    fn sync_thread_resumable_session(&mut self, cx: &mut Context<Self>) {
        let active_sid = self.active_session_id.as_deref();
        let draft_pid = self.active_draft_project_id();
        let active_pid = self
            .active_project_id
            .as_deref()
            .or(draft_pid.as_deref())
            .filter(|s| !s.is_empty());
        let candidate = active_sid
            .and_then(|sid| self.resumable_sessions.iter().find(|r| r.id == sid))
            .or_else(|| {
                active_pid.and_then(|pid| {
                    self.resumable_sessions
                        .iter()
                        .find(|r| r.project_id.as_deref() == Some(pid))
                })
            })
            .or_else(|| {
                if self.center_mode == CenterMode::Home {
                    self.resumable_sessions.first()
                } else {
                    None
                }
            })
            .cloned();
        let now_ms = now_epoch_ms();
        self.thread_pane.update(cx, |pane, cx| {
            pane.set_resumable_session(candidate, now_ms, cx);
        });
    }

    fn begin_new_project_task(
        &mut self,
        project_id: Option<String>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.surface_state.can_start_work() {
            self.server_error = Some(if !self.surface_state.connection.connected {
                "연결이 끊겨 새 작업을 시작할 수 없습니다.".to_string()
            } else {
                "재개 대기 또는 격리 모드에서는 새 작업을 시작할 수 없습니다. 먼저 재개해 주세요."
                    .to_string()
            });
            cx.notify();
            return false;
        }
        let target_pid = resolve_new_task_target_project(
            project_id,
            self.active_project_id.as_deref(),
            &self.projects,
        );
        let project_name = target_pid
            .as_deref()
            .and_then(|pid| self.projects.iter().find(|p| p.id == pid))
            .map(|p| p.name.clone());

        self.show_new_session_modal = false;
        self.new_task_draft_mode = true;
        self.active_project_id = target_pid.clone();
        self.sync_self_improvement_project_scope();
        self.active_session_id = None;
        *self.session_slot.lock().expect("sid") = None;
        *self.draft_project_slot.lock().expect("draft_project") = target_pid.clone();
        *self.draft_model_slot.lock().expect("draft_model") = None;
        self.center_mode = if target_pid.is_some() {
            CenterMode::Project
        } else {
            CenterMode::Home
        };
        self.last_workspace_mode = self.center_mode;
        self.project_tab = ProjectTab::Chat;
        self.diff_manual_override = None;
        if !self.bench_enabled {
            self.right_panel.set_diff_open(false);
        }
        self.pending_thread_focus = true;

        self.task_pane.update(cx, |pane, cx| {
            pane.active_session_id = None;
            pane.active_draft_project_id = target_pid.clone();
            if let Some(pid) = &target_pid {
                pane.collapsed_projects.remove(pid);
            }
            cx.notify();
        });
        self.thread_pane.update(cx, |pane, cx| {
            pane.begin_new_task_draft(project_name);
            if let Some(w) = window {
                pane.focus_composer(w, cx);
            } else {
                cx.notify();
            }
        });
        self.sync_sidebar_projects(cx);
        self.sync_thread_pending_approvals(cx);
        self.sync_sidebar_selection(cx);
        self.sync_thread_model_picker(cx);
        self.backend.refresh_mcp_preview(target_pid, None);
        self.sync_thread_resumable_session(cx);
        self.sync_thread_side_chat_context(cx);
        self.refresh_thread_slash_commands(cx);
        cx.notify();
        true
    }

    fn active_draft_project_id(&self) -> Option<String> {
        if !self.new_task_draft_mode {
            return None;
        }
        self.draft_project_slot
            .lock()
            .expect("draft_project")
            .clone()
            .or_else(|| self.active_project_id.clone())
    }

    fn build_sidebar_projects(&self) -> Vec<ProjectSidebarItem> {
        build_sidebar_project_items(&self.projects, self.active_draft_project_id().as_deref())
    }

    fn sync_sidebar_projects(&self, cx: &mut Context<Self>) {
        let sidebar_projects = self.build_sidebar_projects();
        let active_sid = self.active_session_id.clone();
        let active_draft_pid = self.active_draft_project_id();
        *self.workflow_target_project_slot.lock().expect("wf_proj") = self
            .active_project_id
            .clone()
            .or_else(|| self.projects.first().map(|p| p.id.clone()));
        self.task_pane.update(cx, |pane, cx| {
            pane.projects = sidebar_projects;
            pane.active_session_id = active_sid;
            pane.active_draft_project_id = active_draft_pid;
            cx.notify();
        });
    }

    fn open_project_delete_confirm(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(project) = self.projects.iter().find(|p| p.id == project_id) else {
            return;
        };
        let workspace_count = count_project_workspaces(project);
        self.pending_delete_confirm = Some(PendingDeleteConfirm::Project {
            project_id: project.id.clone(),
            project_name: project.name.clone(),
            is_af_managed: project.is_af_managed,
            workspace_count,
        });
        self.pending_delete_confirm_focus = true;
        cx.notify();
    }

    fn open_task_delete_confirm(
        &mut self,
        project_id: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.projects.iter().find(|p| p.id == project_id) else {
            return;
        };
        let Some(first_task) = project
            .tasks
            .iter()
            .find(|t| t.session_id.as_deref() == Some(session_id))
        else {
            return;
        };
        self.pending_delete_confirm = Some(PendingDeleteConfirm::Task {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            task_title: first_task.title.clone(),
        });
        self.pending_delete_confirm_focus = true;
        cx.notify();
    }

    fn auto_upgrade_legacy_template_bots(
        &mut self,
        verified_bot_ids: &[String],
        cx: &mut Context<Self>,
    ) {
        if verified_bot_ids.is_empty() {
            return;
        }
        let verified_set: HashSet<&str> = verified_bot_ids.iter().map(String::as_str).collect();
        let bots_snapshot = self.bots_pane.read(cx).bots().to_vec();
        let candidates: Vec<BotListItemView> = bots_snapshot
            .into_iter()
            .filter(|bot| {
                verified_set.contains(bot.bot_id.as_str())
                    && self
                        .startup_legacy_bot_sync_checked
                        .insert(bot.bot_id.clone())
            })
            .collect();
        for (bot_id, latest) in crate::bots_pane::legacy_upgradeable_bots(&candidates) {
            self.backend.patch_bot_settings(
                bot_id,
                desk_protocol::BotPatchRequest {
                    instructions_md: Some(latest.to_string()),
                    ..Default::default()
                },
            );
        }
    }

    fn open_bot_delete_confirm(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        let bot_name = self
            .bots_pane
            .read(cx)
            .bot_display_name(bot_id)
            .or_else(|| {
                self.bot_options
                    .iter()
                    .find(|(id, _)| id == bot_id)
                    .map(|(_, name)| name.clone())
            });
        let Some(bot_name) = bot_name else {
            return;
        };
        self.pending_delete_confirm = Some(PendingDeleteConfirm::Bot {
            bot_id: bot_id.to_string(),
            bot_name,
        });
        self.pending_delete_confirm_focus = true;
        cx.notify();
    }

    fn confirm_pending_delete(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.pending_delete_confirm.take() else {
            return;
        };
        self.action_notice = None;
        match resolve_delete_confirm_action(confirm) {
            DeleteConfirmBackendAction::RemoveProject {
                project_id,
                is_af_managed,
            } => {
                self.pending_removing_project_id = Some(project_id.clone());
                self.backend.remove_project(project_id, is_af_managed);
            }
            DeleteConfirmBackendAction::ArchiveSession {
                project_id,
                session_id,
            } => {
                let prev_center_mode = self.center_mode;
                let prev_last_workspace_mode = self.last_workspace_mode;
                let prev_active_project_id = self.active_project_id.clone();
                let prev_active_session_id = self.active_session_id.clone();
                let prev_diff_open = self.right_panel.diff_open;
                let remaining_session = begin_optimistic_session_archive(
                    &mut self.pending_archiving_session_ids,
                    &mut self.projects,
                    &project_id,
                    &session_id,
                );
                let session_slot = self.session_slot.clone();
                self.finish_local_session_removal(
                    &project_id,
                    &session_id,
                    remaining_session,
                    &session_slot,
                    cx,
                );
                self.pending_archiving_session_snapshots.insert(
                    session_id.clone(),
                    PendingSessionArchiveRollback {
                        prev_center_mode,
                        prev_last_workspace_mode,
                        prev_active_project_id,
                        prev_active_session_id,
                        prev_diff_open,
                        post_center_mode: self.center_mode,
                        post_active_project_id: self.active_project_id.clone(),
                        post_active_session_id: self.active_session_id.clone(),
                    },
                );
                self.backend.archive_session(project_id, session_id);
            }
            DeleteConfirmBackendAction::DeleteBot { bot_id } => {
                self.backend.delete_bot(bot_id);
            }
        }
        self.schedule_workspace_focus();
        cx.notify();
    }

    fn finish_local_session_removal(
        &mut self,
        project_id: &str,
        session_id: &str,
        remaining_session: Option<String>,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        self.sessions_meta.remove(session_id);
        self.session_roles_slot
            .lock()
            .expect("session_roles")
            .remove(session_id);
        self.session_providers_slot
            .lock()
            .expect("session_providers")
            .remove(session_id);
        self.session_model_context_slot
            .lock()
            .expect("session_model_context")
            .remove(session_id);
        self.explicit_model_override_sessions
            .lock()
            .expect("explicit_model_override")
            .remove(session_id);
        self.pending_session_model_patches
            .lock()
            .expect("pending_model_patches")
            .remove(session_id);
        self.task_pane.update(cx, |pane, _| {
            pane.sessions.retain(|s| s.id != session_id);
        });
        prune_pending_delete_confirm(&mut self.pending_delete_confirm, &self.projects);
        if self.active_session_id.as_deref() == Some(session_id) {
            let next_for_view = remaining_session.or_else(|| {
                self.active_project_id
                    .as_deref()
                    .filter(|pid| *pid != project_id)
                    .and_then(|pid| next_session_for_project(&self.projects, pid, Some(session_id)))
            });
            if let Some(next_sid) = next_for_view {
                self.active_session_id = Some(next_sid.clone());
                *session_slot.lock().expect("sid") = Some(next_sid.clone());
                self.load_session_surfaces(&next_sid, cx);
            } else if self.center_mode == CenterMode::Project {
                self.right_panel.set_diff_open(false);
                self.enter_workspace_empty(session_slot, cx);
                return;
            } else {
                self.clear_active_session_surfaces(session_slot, cx);
            }
        } else if self.active_session_id.is_none()
            && !self.new_task_draft_mode
            && remaining_session.is_none()
            && resolve_empty_project_session_fallback(
                self.center_mode,
                self.active_project_id.as_deref(),
                Some(project_id),
            ) == EmptyProjectSessionFallback::EnterWorkspaceEmpty
        {
            self.right_panel.set_diff_open(false);
            self.enter_workspace_empty(session_slot, cx);
            return;
        }
        self.sync_sidebar_projects(cx);
        self.sync_thread_pending_approvals(cx);
        self.sync_sidebar_selection(cx);
    }

    fn render_delete_confirm_modal(
        &self,
        confirm: &PendingDeleteConfirm,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let copy = build_delete_confirm_copy(confirm);
        let highlight_style = HighlightStyle {
            color: Some(rgb(palette.fg).into()),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };

        let (on_danger_fg, danger_bg) = palette.danger_solid_colors();
        render_modal_scrim(
            palette,
            div()
                .id("delete-confirm-dialog")
                .track_focus(&self.delete_confirm_focus_handle)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" && this.pending_delete_confirm.is_some() {
                        this.pending_delete_confirm = None;
                        this.schedule_workspace_focus();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.delete_confirm_focus_handle.focus(window);
                    }),
                )
                .w(px(400.0))
                .max_w(px(420.0))
                .p(px(22.0))
                .rounded(px(14.0))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line2))
                .shadow(palette.lift_2())
                .flex()
                .flex_col()
                .gap(px(space::S3_5U))
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(copy.title),
                )
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13_5))
                        .line_height(px(21.0))
                        .text_color(rgb(palette.fg2))
                        .child(
                            StyledText::new(copy.body)
                                .with_highlights([(copy.highlight_range, highlight_style)]),
                        ),
                )
                .when_some(copy.secondary_body, |d, extra| {
                    d.child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
                            .line_height(px(20.0))
                            .text_color(rgb(palette.fg2))
                            .child(extra),
                    )
                })
                .child(
                    div()
                        .mt(px(space::S1_5U))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .id("delete-confirm-cancel")
                                .px(px(space::S4U))
                                .py(px(space::S2U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T13))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pending_delete_confirm = None;
                                    this.schedule_workspace_focus();
                                    cx.notify();
                                }))
                                .child("취소"),
                        )
                        .child(
                            div()
                                .id("delete-confirm-submit")
                                .px(px(space::S4U))
                                .py(px(space::S2U))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .text_size(px(type_scale::legacy::T13))
                                .text_color(on_danger_fg)
                                .font_weight(FontWeight::SEMIBOLD)
                                .shadow(palette.lift_1())
                                .hover(|s| s.shadow(palette.lift_2()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_pending_delete(cx);
                                }))
                                .child(copy.confirm_label),
                        ),
                ),
        )
        .id("delete-confirm-scrim")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.pending_delete_confirm = None;
                this.schedule_workspace_focus();
                cx.stop_propagation();
                cx.notify();
            }),
        )
    }

    fn sync_thread_pending_approvals(&mut self, cx: &mut Context<Self>) {
        let matching = filter_session_pending_approvals(
            &self.inbox_pane.read(cx).open_items,
            self.active_session_id.as_deref(),
        );
        self.thread_pane.update(cx, |pane, cx| {
            if pane.pending_approvals != matching {
                pane.pending_approvals = matching;
                cx.notify();
            }
        });
    }

    fn clear_active_session_surfaces(
        &mut self,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        self.active_session_id = None;
        *session_slot.lock().expect("sid") = None;
        self.diff_file_count = 0;
        self.diff_manual_override = None;
        self.last_active_session_was_running = false;
        if !self.bench_enabled {
            self.right_panel.set_diff_open(false);
        }
        self.thread_pane.update(cx, |pane, cx| {
            pane.begin_new_task_draft(None);
            pane.new_task_draft = false;
            pane.session_status = "idle".to_string();
            cx.notify();
        });
        self.diff_pane.update(cx, |pane, cx| {
            pane.clear_session();
            cx.notify();
        });
        self.sync_thread_model_picker(cx);
    }

    fn enter_workspace_empty(
        &mut self,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        let keep_diff_open = self.right_panel.diff_open;
        self.active_project_id = None;
        self.sync_self_improvement_project_scope();
        self.new_task_draft_mode = false;
        *self.draft_project_slot.lock().expect("draft_project") = None;
        *self.draft_model_slot.lock().expect("draft_model") = None;
        self.center_mode = CenterMode::WorkspaceEmpty;
        self.last_workspace_mode = CenterMode::WorkspaceEmpty;
        self.clear_active_session_surfaces(session_slot, cx);
        self.right_panel.set_diff_open(keep_diff_open);
        self.sync_sidebar_projects(cx);
        self.sync_thread_pending_approvals(cx);
        self.sync_sidebar_selection(cx);
    }

    fn refresh_health_studio_if_open(&mut self, cx: &mut Context<Self>) {
        if self.center_mode != CenterMode::HealthStudio {
            return;
        }
        let days = self.health_studio_pane.read(cx).window_days();
        let request_gen = self
            .health_studio_pane
            .update(cx, |pane, cx| pane.begin_loading(cx));
        self.backend.fetch_health_studio(days, request_gen);
    }

    fn is_provider_disabled(&self, id: &str) -> bool {
        self.provider_accounts_state.is_provider_disabled(id)
    }

    fn enabled_picker_providers(&self) -> Vec<PickerProvider> {
        self.picker_providers
            .iter()
            .filter(|p| !self.is_provider_disabled(&p.id))
            .cloned()
            .collect()
    }

    fn resolve_role_default(&self, role: &str) -> Option<ModelSelection> {
        let key = if role == "pm" {
            "pm"
        } else if role == "agent" {
            "agent"
        } else {
            "orchestrator"
        };
        let enabled_providers = self.enabled_picker_providers();
        let entry = self.settings_providers.get(key);
        let provider = entry
            .and_then(|v| v.get("provider"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
            .filter(|s| !self.is_provider_disabled(s))
            .map(ToOwned::to_owned)
            .or_else(|| enabled_providers.first().map(|p| p.id.clone()))?;
        let model = entry
            .and_then(|v| v.get("model"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let effort = entry
            .and_then(|v| v.get("effort"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let provider_info = enabled_providers.iter().find(|p| p.id == provider);
        let resolved_model = model.or_else(|| {
            provider_info
                .and_then(|p| resolve_selected_model(p, None))
                .map(|m| m.id.clone())
        });
        let resolved_effort = provider_info
            .and_then(|p| clamp_effort_for_model(p, resolved_model.as_deref(), effort.as_deref()));
        Some(ModelSelection {
            provider,
            model: resolved_model,
            effort: resolved_effort,
        })
    }

    fn sync_thread_model_picker(&mut self, cx: &mut Context<Self>) {
        let enabled_providers = self.enabled_picker_providers();
        let is_active_session = self.active_session_id.is_some();
        let selection = if let Some(sid) = self.active_session_id.as_deref() {
            if let Some(pending) = self
                .pending_session_model_patches
                .lock()
                .expect("pending_model_patches")
                .get(sid)
                .map(|(_, sel)| sel.clone())
            {
                Some(pending)
            } else if let Some(meta) = self.sessions_meta.get(sid) {
                let role_def = self.resolve_role_default(&meta.role);
                resolve_active_session_selection(
                    &self.provider_registry,
                    meta,
                    &self.picker_providers,
                    role_def.as_ref(),
                )
            } else {
                None
            }
        } else if self.center_mode == CenterMode::Project
            && let Some(pid) = self.active_project_id.as_deref()
        {
            *self.draft_project_slot.lock().expect("draft_project") = Some(pid.to_string());
            let saved_project_draft = self
                .draft_models_by_project
                .lock()
                .expect("draft_models_by_project")
                .get(pid)
                .cloned();
            if let Some(saved) = saved_project_draft {
                Some(saved)
            } else {
                let role_def = self.resolve_role_default("pm");
                let proj_def = self.project_defaults.get(pid);
                let provider = proj_def
                    .and_then(|d| d.provider.clone())
                    .filter(|p| !self.is_provider_disabled(p))
                    .or_else(|| role_def.as_ref().map(|d| d.provider.clone()))
                    .or_else(|| enabled_providers.first().map(|p| p.id.clone()));
                provider.map(|prov| {
                    let provider_info = enabled_providers.iter().find(|p| p.id == prov);
                    let role_matches = role_def.as_ref().filter(|d| d.provider == prov);
                    let model = proj_def
                        .and_then(|d| d.model.clone())
                        .or_else(|| role_matches.and_then(|d| d.model.clone()))
                        .or_else(|| {
                            provider_info
                                .and_then(|p| resolve_selected_model(p, None))
                                .map(|m| m.id.clone())
                        });
                    let req_effort = proj_def
                        .and_then(|d| d.effort.as_deref())
                        .or_else(|| role_matches.and_then(|d| d.effort.as_deref()));
                    let effort = provider_info
                        .and_then(|p| clamp_effort_for_model(p, model.as_deref(), req_effort));
                    ModelSelection {
                        provider: prov,
                        model,
                        effort,
                    }
                })
            }
        } else {
            *self.draft_project_slot.lock().expect("draft_project") = None;
            let saved_home_draft = self.draft_model_slot.lock().expect("draft_model").clone();
            saved_home_draft.or_else(|| self.resolve_role_default("orchestrator"))
        };

        if !is_active_session {
            *self.draft_model_slot.lock().expect("draft_model") = selection.clone();
        }
        let auth_needed = self.auth_needed_picker_providers();
        let thread_registry = self.provider_registry.clone();
        let catalog = self.picker_catalog_loaded.then_some(enabled_providers);
        let scope = if let Some(sid) = &self.active_session_id {
            thread_pane::PickerScope::Session(sid.clone())
        } else if self.center_mode == CenterMode::Project
            && let Some(pid) = &self.active_project_id
        {
            thread_pane::PickerScope::Project(pid.clone())
        } else {
            thread_pane::PickerScope::Home
        };
        self.thread_pane.update(cx, |pane, cx| {
            pane.set_provider_registry(thread_registry, cx);
            pane.set_model_picker_state(scope, catalog, selection, false, cx);
            pane.set_auth_needed_providers(auth_needed, cx);
        });
    }

    fn provider_reauth_info(&self, provider_id: &str) -> (bool, Option<String>) {
        let norm = self.provider_registry.normalize_or_raw(provider_id);
        self.provider_accounts_state
            .provider_toggle_rows()
            .into_iter()
            .find(|row| {
                row.id.eq_ignore_ascii_case(provider_id)
                    || (!norm.is_empty() && row.id.eq_ignore_ascii_case(&norm))
            })
            .map(|row| (row.needs_login, row.reauth_account_id))
            .unwrap_or((false, None))
    }

    fn setup_unready_for_provider(&self, provider_id: &str) -> bool {
        let norm = self.provider_registry.normalize_or_raw(provider_id);
        self.setup_state.status.as_ref().is_some_and(|status| {
            status.checks.iter().any(|check| {
                let check_norm = self.provider_registry.normalize_or_raw(&check.id);
                (check.id.eq_ignore_ascii_case(provider_id)
                    || (!norm.is_empty() && check_norm.eq_ignore_ascii_case(&norm)))
                    && (!matches!(
                        check.state,
                        desk_protocol::SetupCheckState::Ok
                            | desk_protocol::SetupCheckState::Warning
                    ) || check.logged_in == Some(false))
            })
        })
    }

    fn auth_needed_picker_providers(&self) -> HashSet<String> {
        self.picker_providers
            .iter()
            .filter(|p| {
                self.provider_reauth_info(&p.id).0 || self.setup_unready_for_provider(&p.id)
            })
            .map(|p| p.id.clone())
            .collect()
    }

    fn sync_picker_auth_needed(&mut self, cx: &mut Context<Self>) {
        let auth_needed = self.auth_needed_picker_providers();
        self.thread_pane.update(cx, |pane, cx| {
            pane.set_auth_needed_providers(auth_needed.clone(), cx);
        });
        self.bots_pane.update(cx, |pane, cx| {
            pane.set_auth_needed_providers(auth_needed.clone(), cx);
        });
        self.new_session_modal.update(cx, |modal, cx| {
            modal.set_auth_needed_providers(auth_needed, cx);
        });
    }

    fn resolve_workspace_context_for_session(
        &self,
        sid: &str,
    ) -> (Option<String>, Option<String>, Option<String>) {
        let meta = self.sessions_meta.get(sid);
        let project_name = meta
            .and_then(|m| m.project_id.as_deref())
            .and_then(|pid| self.projects.iter().find(|p| p.id == pid))
            .map(|p| p.name.clone())
            .or_else(|| self.active_project().map(|p| p.name.clone()))
            .or_else(|| {
                meta.and_then(|m| {
                    m.cwd
                        .trim()
                        .trim_end_matches(['/', '\\'])
                        .rsplit(['/', '\\'])
                        .next()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
            });
        let branch = meta.and_then(|m| m.branch.clone());
        let worktree_path = meta.and_then(|m| m.worktree_path.clone());
        (project_name, branch, worktree_path)
    }

    fn sync_status_bar_usage(&mut self, force: bool) {
        if !self.surface_state.connection.connected {
            return;
        }
        let now = Instant::now();
        if self.center_mode == CenterMode::Project
            && let Some(sid) = self.active_session_id.as_deref()
        {
            let recently_fetched = !force
                && self
                    .status_bar_last_session_usage_fetch
                    .as_ref()
                    .is_some_and(|(last_sid, ts)| {
                        last_sid == sid && now.duration_since(*ts) < Duration::from_secs(3)
                    });
            if !recently_fetched {
                self.status_bar_last_session_usage_fetch = Some((sid.to_string(), now));
                self.backend
                    .refresh_status_bar_session_usage(sid.to_string());
            }
        }
        let throttled_with_cached_date = !force
            && self.status_bar_today_usage.is_some()
            && self
                .status_bar_last_today_usage_fetch
                .is_some_and(|ts| now.duration_since(ts) < Duration::from_secs(15));
        if throttled_with_cached_date {
            return;
        }
        let today = format_ymd(local_today_civil());
        let date_changed = self
            .status_bar_today_usage
            .as_ref()
            .is_none_or(|(cached_date, _)| cached_date != &today);
        let recently_fetched_today = !force
            && !date_changed
            && self
                .status_bar_last_today_usage_fetch
                .is_some_and(|ts| now.duration_since(ts) < Duration::from_secs(15));
        if !recently_fetched_today {
            self.status_bar_last_today_usage_fetch = Some(now);
            self.backend
                .refresh_status_bar_today_usage(today, local_tz_offset_minutes());
        }
    }

    fn ensure_qa_hydrated(&mut self, project_id: Option<String>, af_run: Option<String>) {
        if self.hydration.needs_qa_hydration(&project_id, &af_run) {
            self.hydration
                .mark_qa_hydrated(project_id.clone(), af_run.clone());
            self.backend.refresh_qa_requests(project_id, af_run);
        }
    }

    fn ensure_connections_hydrated(&mut self, force: bool) {
        if force || !self.hydration.connections_hydrated {
            self.hydration.connections_hydrated = true;
            self.backend.refresh_connectors();
        }
    }

    fn ensure_mcp_marketplace_hydrated(&mut self, force: bool) {
        if force || !self.hydration.mcp_marketplace_hydrated {
            self.hydration.mcp_marketplace_hydrated = true;
            self.backend.refresh_mcp_marketplace();
        }
    }

    fn hydrate_diff_if_needed(&mut self, cx: &mut Context<Self>) {
        let _ = self.hydration.pending_diff_session_id.take();
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        self.refresh_active_workspace_inspector(&sid, cx);
    }

    fn refresh_active_workspace_inspector(&mut self, sid: &str, cx: &mut Context<Self>) {
        if !SecondaryHydrationTracker::should_hydrate_diff_now(
            self.right_panel.diff_open,
            self.bench_enabled,
        ) {
            self.hydration.pending_diff_session_id = Some(sid.to_string());
            return;
        }
        self.hydration.pending_diff_session_id = None;
        let d_gen = self.diff_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let f_gen = self.files_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let g_gen = self.git_status_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let (scope_choice, turn_id, open_file) = self.diff_pane.read(cx).pipe_inspector_refresh();
        self.backend.request_diff(
            sid.to_string(),
            d_gen,
            to_proto_scope(scope_choice, turn_id),
        );
        self.backend.load_session_files(sid.to_string(), f_gen);
        self.backend.load_session_git_status(sid.to_string(), g_gen);
        if let Some(path) = open_file {
            let c_gen = self.file_content_gen.fetch_add(1, Ordering::Relaxed) + 1;
            self.backend.read_session_file(sid.to_string(), path, c_gen);
        }
    }

    fn load_session_surfaces(&mut self, sid: &str, cx: &mut Context<Self>) {
        self.diff_gen.fetch_add(1, Ordering::Relaxed);
        self.files_gen.fetch_add(1, Ordering::Relaxed);
        self.git_status_gen.fetch_add(1, Ordering::Relaxed);
        self.file_content_gen.fetch_add(1, Ordering::Relaxed);
        let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.diff_file_count = 0;
        self.diff_manual_override = None;
        self.last_active_session_was_running = self
            .sessions_meta
            .get(sid)
            .is_some_and(|m| is_active_turn_status(&m.status));
        if !self.bench_enabled {
            self.right_panel.set_diff_open(false);
        }
        let (repo_label, branch, worktree_path) = self.resolve_workspace_context_for_session(sid);
        let scope_choice = self.diff_pane.update(cx, |pane, cx| {
            pane.begin_session_load(sid);
            pane.set_workspace_context(repo_label, branch, worktree_path);
            cx.notify();
            pane.scope
        });
        self.thread_pane.update(cx, |pane, cx| {
            pane.begin_session_load(sid);
            cx.notify();
        });
        self.sync_thread_model_picker(cx);
        if SecondaryHydrationTracker::should_hydrate_diff_now(
            self.right_panel.diff_open,
            self.bench_enabled,
        ) {
            self.hydration.pending_diff_session_id = None;
            let d_gen = self.diff_gen.load(Ordering::Relaxed);
            let f_gen = self.files_gen.load(Ordering::Relaxed);
            let g_gen = self.git_status_gen.load(Ordering::Relaxed);
            self.backend
                .request_diff(sid.to_string(), d_gen, to_proto_scope(scope_choice, None));
            self.backend.load_session_files(sid.to_string(), f_gen);
            self.backend.load_session_git_status(sid.to_string(), g_gen);
        } else {
            self.hydration.pending_diff_session_id = Some(sid.to_string());
        }
        self.backend.request_thread(sid.to_string(), t_gen);
        let pid = resolve_thread_new_task_project_id(
            Some(sid),
            &self.sessions_meta,
            self.active_project_id.as_deref(),
        );
        *self
            .thread_active_project_slot
            .lock()
            .expect("thread_active_proj") = pid.clone();
        self.backend.refresh_mcp_preview(pid, None);
        self.sync_thread_resumable_session(cx);
        self.sync_status_bar_usage(true);
        self.sync_thread_side_chat_context(cx);
        self.refresh_thread_slash_commands(cx);
    }

    fn sync_thread_side_chat_context(&self, cx: &mut Context<Self>) {
        let is_side_chat = self
            .active_session_id
            .as_deref()
            .is_some_and(|sid| self.side_chat_sessions.contains(sid));
        let workflow_btw_priority = self.selected_workflow().is_some();
        self.thread_pane.update(cx, |pane, cx| {
            pane.set_side_chat_context(is_side_chat, workflow_btw_priority, cx);
        });
    }

    fn refresh_thread_slash_commands(&mut self, _cx: &mut Context<Self>) {
        if let Some(sid) = self.active_session_id.clone() {
            let key = format!("session:{sid}");
            if self.slash_commands_scope_key.as_deref() != Some(key.as_str()) {
                self.slash_commands_scope_key = Some(key.clone());
                self.backend.load_session_slash_commands(key, sid);
            }
        } else if let Some(pid) = self
            .draft_project_slot
            .lock()
            .expect("draft_project")
            .clone()
            .or_else(|| self.active_project_id.clone())
        {
            let provider = self
                .project_defaults
                .get(&pid)
                .and_then(|d| d.provider.clone())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "claude".to_string());
            let key = format!("project:{pid}:{provider}");
            if self.slash_commands_scope_key.as_deref() != Some(key.as_str()) {
                self.slash_commands_scope_key = Some(key.clone());
                self.backend.load_project_slash_commands(key, pid, provider);
            }
        } else {
            let key = "global".to_string();
            if self.slash_commands_scope_key.as_deref() != Some(key.as_str()) {
                self.slash_commands_scope_key = Some(key.clone());
                self.backend.load_global_slash_commands(key, None);
            }
        }
    }

    fn activate_home_session(
        &mut self,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        self.new_task_draft_mode = false;
        *self.draft_project_slot.lock().expect("draft_project") = None;
        *self.draft_model_slot.lock().expect("draft_model") = None;
        if let Some(sid) = self.orchestrator_session_id.clone() {
            self.active_session_id = Some(sid.clone());
            *session_slot.lock().expect("sid") = Some(sid.clone());
            self.initial_session_loaded = true;
            self.load_session_surfaces(&sid, cx);
        } else {
            self.clear_active_session_surfaces(session_slot, cx);
            if self.surface_state.can_start_work() && !self.ensured_orchestrator {
                self.ensured_orchestrator = true;
                self.backend.ensure_orchestrator();
            }
        }
        self.sync_sidebar_projects(cx);
        self.sync_thread_pending_approvals(cx);
        self.sync_sidebar_selection(cx);
        self.sync_thread_model_picker(cx);
        self.sync_thread_side_chat_context(cx);
        self.refresh_thread_slash_commands(cx);
    }

    fn start_fresh_home_conversation(&mut self, cx: &mut Context<Self>) {
        if self.starting_fresh_home {
            return;
        }
        if !self.surface_state.can_start_work() {
            self.action_notice = Some((
                if !self.surface_state.connection.connected {
                    "연결이 끊겨 새 대화를 시작할 수 없습니다.".to_string()
                } else {
                    "재개 대기 또는 격리 모드에서는 새 대화를 시작할 수 없습니다. 먼저 재개해 주세요."
                        .to_string()
                },
                true,
            ));
            cx.notify();
            return;
        }
        self.starting_fresh_home = true;
        self.action_notice = None;
        self.backend.start_fresh_orchestrator();
        cx.notify();
    }

    fn recalculate_confirm_counts(&mut self, cx: &mut Context<Self>) {
        let (actionable_count, open_items) = self.inbox_pane.read_with(cx, |pane, _| {
            (pane.actionable_count(), pane.open_items.clone())
        });
        for project in &mut self.projects {
            let pid = project.id.as_str();
            let task_sessions: HashSet<&str> = project
                .tasks
                .iter()
                .filter_map(|t| t.session_id.as_deref())
                .collect();
            project.pending_confirm_count = open_items
                .iter()
                .filter(|item| {
                    item.is_actionable()
                        && (item.project_id.as_deref() == Some(pid)
                            || item
                                .session_id
                                .as_deref()
                                .is_some_and(|sid| task_sessions.contains(sid)))
                })
                .count();
        }
        self.bench
            .lock()
            .expect("bench")
            .set_inbox_open_count(actionable_count);
        self.task_pane.update(cx, |pane, cx| {
            pane.confirm_count = actionable_count;
            cx.notify();
        });
        self.sync_sidebar_projects(cx);
        self.sync_thread_pending_approvals(cx);
    }

    fn optimistically_remove_inbox_item(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let removed = self.inbox_pane.update(cx, |pane, cx| {
            let before = pane.open_items.len();
            pane.open_items.retain(|it| it.id != item_id);
            if pane.selected_item_id.as_deref() == Some(item_id) {
                pane.selected_item_id = None;
            }
            let changed = pane.open_items.len() != before;
            if changed {
                cx.notify();
            }
            changed
        });
        let thread_removed = self.thread_pane.update(cx, |pane, cx| {
            let before = pane.pending_approvals.len();
            pane.pending_approvals.retain(|it| it.id != item_id);
            let changed = pane.pending_approvals.len() != before;
            if changed {
                cx.notify();
            }
            changed
        });
        if removed || thread_removed {
            self.recalculate_confirm_counts(cx);
            cx.notify();
        }
    }

    fn optimistically_remove_bot_approval(&mut self, card_id: &str, cx: &mut Context<Self>) {
        let inbox_changed = self.inbox_pane.update(cx, |pane, cx| {
            let before = pane.bot_approvals.len();
            pane.bot_approvals.retain(|c| c.card_id != card_id);
            let changed = pane.bot_approvals.len() != before;
            if changed {
                cx.notify();
            }
            changed
        });
        self.bots_pane.update(cx, |pane, cx| {
            pane.remove_bot_approval_card_optimistic(card_id, cx);
        });
        if inbox_changed {
            self.recalculate_confirm_counts(cx);
            cx.notify();
        }
    }

    fn open_directory(
        &mut self,
        title: &'static str,
        entries: Vec<DirectoryEntry>,
        pick: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.show_global_search_modal
            || self.show_mobile_pairing_modal
            || self.show_connect_wizard
            || self.show_new_session_modal
            || self.show_add_bot_modal
            || self.show_add_project_modal
            || self.show_routine_modal
            || self.show_workflow_modal
            || self.show_af_workflow_modal
            || self.show_af_start_modal
            || self.show_add_account_modal
            || self.show_mcp_install_modal
            || self.pending_delete_confirm.is_some()
        {
            return false;
        }
        let host = cx.weak_entity();
        let generation = self.backend.connection_generation();
        self.global_search_modal.update(cx, |modal, cx| {
            modal.set_theme_mode(self.theme_mode, cx);
            modal.open_directory(
                title,
                entries,
                Some(std::rc::Rc::new(move |id, window, app| {
                    let _ = host.update(app, |this, cx| {
                        if generation == this.backend.connection_generation() {
                            pick(this, id, window, cx);
                        }
                    });
                })),
                cx,
            );
        });
        self.show_global_search_modal = true;
        self.pending_global_search_focus = true;
        cx.notify();
        true
    }

    fn pick_project(&mut self, picker: ProjectPicker, cx: &mut Context<Self>) {
        let entries = project_directory(&self.settings_pane.read(cx).projects, picker);
        let title = match picker {
            ProjectPicker::Recipient => "받는 곳 선택",
            ProjectPicker::Switch => "프로젝트 전환",
            ProjectPicker::Environment => "환경을 편집할 프로젝트",
        };
        self.open_directory(
            title,
            entries,
            move |this, id, _, cx| {
                if !id.is_empty() && !this.has_project(id) {
                    return;
                }
                match picker {
                    ProjectPicker::Recipient if this.center_mode == CenterMode::Home => {
                        let target = this.projects.iter().find(|p| p.id == id).map(|p| {
                            ui_components::home_project_request::HomeProjectTarget {
                                project_id: p.id.clone(),
                                project_name: p.name.clone(),
                                target_epoch: this.project_target_epochs.get(id).cloned(),
                            }
                        });
                        *this
                            .home_project_target_slot
                            .lock()
                            .expect("home_project_target") = target;
                        this.pending_thread_focus = true;
                    }
                    ProjectPicker::Switch if !id.is_empty() => {
                        this.search_return_focus = None;
                        let _ = this
                            .backend
                            .ui_tx
                            .try_send(BackendMsg::SelectProject(id.to_owned()));
                    }
                    ProjectPicker::Environment if !id.is_empty() => {
                        this.open_project_environment(id, cx);
                    }
                    _ => return,
                }
                cx.notify();
            },
            cx,
        );
    }

    fn open_project_environment(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.has_project(id) {
            return;
        }
        self.settings_pane.update(cx, |pane, cx| {
            pane.selected_project_id = Some(id.to_owned());
            cx.notify();
        });
        self.navigate_to_settings(Some(SettingsTab::Environment), cx);
    }

    fn choose_settings_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.settings_page = page;
        self.settings_scroll.set_offset(Point::default());
        self.pending_settings_focus = true;
        self.settings_pane.update(cx, |pane, cx| {
            pane.active_field = None;
            if let SettingsPage::Native(tab) = page {
                pane.active_tab = tab;
                pane.refresh_active_tab_data();
            }
            cx.notify();
        });
        cx.notify();
    }

    fn find_settings(&mut self, cx: &mut Context<Self>) {
        let entries = SETTINGS_LINKS
            .iter()
            .map(|link| DirectoryEntry {
                id: link.title.into(),
                title: link.title.into(),
                detail: format!("{} · {}", link.group, link.detail),
            })
            .collect();
        self.open_directory(
            "설정 검색",
            entries,
            |this, id, _, cx| {
                if let Some(link) = SETTINGS_LINKS.iter().find(|link| link.title == id) {
                    this.choose_settings_page(link.page, cx);
                }
            },
            cx,
        );
    }

    fn navigate_to_settings(
        &mut self,
        target_tab: Option<crate::settings_pane::SettingsTab>,
        cx: &mut Context<Self>,
    ) {
        self.center_mode = CenterMode::Settings;
        self.choose_settings_page(SettingsPage::Native(target_tab.unwrap_or_default()), cx);
        self.ensure_mcp_marketplace_hydrated(true);
        self.ensure_connections_hydrated(true);
        self.backend.refresh_network_status();
        self.backend.refresh_provider_accounts();
        self.backend.refresh_usage_limits();
        self.backend.refresh_factory_settings();
        self.backend.refresh_self_improvement_settings();
        self.factory_stop
            .update(cx, |control, cx| control.refresh(cx));
        self.backend.refresh_settings_document();
        self.backend.refresh_computer_status();
        self.sync_sidebar_selection(cx);
        cx.notify();
    }

    fn sync_factory_stop(&self, cx: &mut Context<Self>) {
        let connection = self.backend.factory_connection();
        self.factory_stop
            .update(cx, |control, cx| control.bind(connection, cx));
    }

    fn new_settings_pane(
        backend: &Arc<BackendController>,
        connection: u64,
        settings_document_connection: &Arc<AtomicU64>,
        factory_stop: Entity<FactoryStopControl>,
        cx: &mut Context<Self>,
    ) -> Entity<SettingsPane> {
        let b_theme = backend.ui_tx.clone();
        let b_patch = backend.clone();
        let b_proj = backend.clone();
        let b_refresh_models = backend.clone();
        let b_refresh_secrets = backend.clone();
        let b_put_secret = backend.clone();
        let b_del_secret = backend.clone();
        let patch_connection = settings_document_connection.clone();
        let b_af_state = backend.clone();
        let b_comp_status = backend.clone();
        let b_updates = backend.clone();
        let b_upd_notes = backend.clone();
        let settings_client_slot = backend.client_slot.clone();
        let settings_runtime = backend.runtime.clone();
        let b_img_engines = backend.clone();
        let b_img_test = backend.clone();
        let b_voice = backend.clone();
        let b_github = backend.clone();
        let b_net_pw = backend.clone();
        let b_net_upd = backend.clone();
        let b_net_dev_refresh = backend.clone();
        let b_net_dev_revoke = backend.clone();
        let b_net_dev_revoke_all = backend.clone();
        let b_wf = backend.ui_tx.clone();
        cx.new(|cx| {
            let mut pane = SettingsPane::new(
                cx,
                factory_stop,
                SettingsPaneCallbacks {
                    on_toggle_theme: Arc::new(move || {
                        let _ = b_theme.try_send(BackendMsg::ToggleTheme);
                    }),
                    on_patch_settings: Arc::new(move |patch| {
                        if patch_connection.load(Ordering::Acquire) == connection {
                            b_patch.patch_settings_document(connection, patch);
                            true
                        } else {
                            false
                        }
                    }),
                    on_patch_project: Arc::new(move |pid, patch| {
                        b_proj.patch_project_settings(pid, patch);
                    }),
                    on_refresh_provider_models: Arc::new(move |pid| {
                        b_refresh_models.refresh_provider_models_detail(pid);
                    }),
                    on_refresh_secrets: Arc::new(move || {
                        b_refresh_secrets.refresh_secrets();
                    }),
                    on_put_secret: Arc::new(move |k, v| {
                        b_put_secret.put_secret(k, v);
                    }),
                    on_delete_secret: Arc::new(move |k| {
                        b_del_secret.delete_secret(k);
                    }),
                    on_refresh_af_state: Arc::new(move || {
                        b_af_state.refresh_af_state();
                    }),
                    on_refresh_computer_status: Arc::new(move || {
                        b_comp_status.refresh_computer_status();
                    }),
                    on_open_computer_permissions: Arc::new(|_| {}),
                    on_reset_computer_permissions: Arc::new(|| {}),
                    on_refresh_updates: Arc::new(move |refresh| {
                        b_updates.refresh_updates(refresh);
                    }),
                    on_fetch_update_notes: Arc::new(move |ver| {
                        b_upd_notes.fetch_update_notes(ver);
                    }),
                    on_install_update: Arc::new(|| {}),
                    on_restart_update: Arc::new(|| {}),
                    on_rollback_update: Arc::new(|| {}),
                    on_refresh_image_engines: Arc::new(move |pid| {
                        b_img_engines.refresh_image_engines(pid);
                    }),
                    on_test_image_generation: Arc::new(move |pid| {
                        b_img_test.test_image_generation(pid);
                    }),
                    on_refresh_voice: Arc::new(move || {
                        b_voice.refresh_voice_inventory();
                    }),
                    on_refresh_github: Arc::new(move || {
                        b_github.refresh_github_connection();
                    }),
                    on_set_network_password: Arc::new(move |pw| {
                        b_net_pw.set_network_password(pw);
                    }),
                    on_update_network: Arc::new(move |req| {
                        b_net_upd.update_network_settings(req);
                    }),
                    on_refresh_network_devices: Arc::new(move || {
                        b_net_dev_refresh.refresh_network_status();
                    }),
                    on_revoke_network_device: Arc::new(move |device_id| {
                        b_net_dev_revoke.revoke_network_device(device_id);
                    }),
                    on_revoke_all_network_devices: Arc::new(move || {
                        b_net_dev_revoke_all.revoke_all_network_devices();
                    }),
                    on_open_af_workflow: Arc::new(move |project_id| {
                        let _ = b_wf.try_send(BackendMsg::OpenAfWorkflowModal {
                            project_id,
                            select_id: None,
                        });
                    }),
                },
            );
            pane.grouped_navigation = true;
            pane.set_backend_context(settings_client_slot, settings_runtime);
            pane
        })
    }

    fn new_account_modal(
        backend: &Arc<BackendController>,
        connection: u64,
        cx: &mut Context<Self>,
    ) -> Entity<AddAccountModal> {
        let backend = backend.clone();
        let close_tx = backend.ui_tx.clone();
        cx.new(move |cx| {
            AddAccountModal::new(
                cx,
                Arc::new(move |req| backend.create_provider_account(connection, req)),
                Arc::new(move || {
                    let _ = close_tx.try_send(BackendMsg::CloseAddAccountModal(connection));
                }),
            )
        })
    }

    pub(crate) fn handle_backend_msg(
        &mut self,
        msg: BackendMsg,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        let generation = self.backend.connection_generation();
        if self.quota_connection_generation.load(Ordering::Acquire) != generation {
            self.quota_connection_generation
                .store(generation, Ordering::Release);
            self.state_revision_guard
                .reset_for_connection_epoch(generation);
            self.host_status_revision_guard
                .reset_for_connection_epoch(generation);
            self.thread_pane.update(cx, |pane, _| {
                pane.archive_project_id = None;
                pane.suspend_send();
            });
            self.thread_gen.fetch_add(1, Ordering::Relaxed);
            self.settings_document_connection
                .store(u64::MAX, Ordering::Release);
            self.capabilities = None;
            self.health_studio_pane
                .update(cx, |pane, cx| pane.set_capabilities(None, cx));
            self.connections_pane
                .update(cx, |pane, cx| pane.set_capabilities(None, cx));
            self.diff_pane
                .update(cx, |pane, cx| pane.set_capabilities(None, cx));
            self.task_pane
                .update(cx, |pane, cx| pane.set_capabilities(None, cx));
            self.workflow_modal
                .update(cx, |m, _| m.state.set_capabilities(None));
            self.af_compositions_by_project.clear();
            self.af_workflow_defaults.clear();
            self.show_af_workflow_modal = false;
            self.pending_af_workflow_focus = false;
            self.af_workflow_modal
                .update(cx, |m, _| m.state = Default::default());
            self.show_af_start_modal = false;
            self.pending_af_start_focus = false;
            self.pending_af_start_open_tasks_pr
                .store(false, Ordering::Release);
            self.af_start_modal
                .update(cx, |m, _| m.state = Default::default());
            self.show_add_account_modal = false;
            self.pending_add_account_focus = false;
            self.failover_toast = None;
            self.limit_switch_modal = limit_switch_modal::LimitSwitchModal::new(cx);
            self.pending_session_model_patches
                .lock()
                .expect("pending model patches")
                .clear();
            self.session_model_context_slot
                .lock()
                .expect("session_model_context")
                .clear();
            self.explicit_model_override_sessions
                .lock()
                .expect("explicit_model_override")
                .clear();
            self.pending_archiving_session_ids.clear();
            self.pending_archiving_session_snapshots.clear();
            self.home_project_request_state.dismiss();
            *self
                .home_project_target_slot
                .lock()
                .expect("home_project_target") = None;
            self.project_target_epochs.clear();
            self.factory_settings = None;
            self.factory_settings_busy = false;
            self.factory_settings_error = None;
            self.self_improvement_settings = None;
            self.self_improvement_settings_busy = false;
            self.self_improvement_settings_error = None;
            self.self_improvement_project_state = None;
            let active_tab = self.settings_pane.read(cx).active_tab;
            self.sync_factory_stop(cx);
            self.settings_pane = Self::new_settings_pane(
                &self.backend,
                generation,
                &self.settings_document_connection,
                self.factory_stop.clone(),
                cx,
            );
            self.settings_pane.update(cx, |p, _| {
                p.active_tab = active_tab;
                p.theme_mode = self.theme_mode;
            });
            self.refreshing_usage = false;
            self.provider_registry = Default::default();
            *self
                .provider_registry_slot
                .lock()
                .expect("provider_registry") = Default::default();
            self.setup_state.registry = Default::default();
            self.provider_accounts_state = Default::default();
            self.pending_auth_expired_sessions.clear();
            self.pending_account_reauth_recheck = None;
            self.provider_account_probe_request = None;
            self.provider_accounts_slot
                .lock()
                .expect("provider accounts")
                .clear();
            self.new_session_modal.update(cx, |m, _| {
                m.state.set_registry(Default::default());
                m.state.sync_accounts(Vec::new());
            });
            self.add_bot_modal.update(cx, |m, cx| {
                m.state.sync_accounts(Vec::new());
                m.set_registry(Default::default(), cx);
            });
            self.bots_pane
                .update(cx, |pane, cx| pane.set_registry(Default::default(), cx));
            self.agent_config_pane.update(cx, |pane, cx| {
                pane.set_registry(Default::default());
                pane.set_response_style(desk_protocol::ResponseStyleSettings::default(), cx);
            });
            self.show_global_search_modal = false;
            self.pending_global_search_focus = false;
            self.search_return_focus = None;
            self.project_overview = None;
            self.global_search_modal
                .update(cx, |modal, cx| modal.reset_connection(cx));
            self.reports_pane.update(cx, |pane, cx| {
                pane.set_registry(Default::default());
                pane.clear_connection_quota(cx);
            });
            self.af_start_modal
                .update(cx, |m, _| m.state.set_registry(Default::default()));
            self.af_workflow_modal
                .update(cx, |m, _| m.state.set_registry(Default::default()));
            self.add_account_modal
                .update(cx, |m, _| m.state.set_registry(Default::default()));
            self.mcp_install_modal
                .update(cx, |m, _| m.state.set_registry(Default::default()));
            cx.notify();
        }
        if msg.is_from_previous_quota_connection(generation)
            || self.backend.superseded_quota_request(&msg)
        {
            return;
        }
        match msg {
            BackendMsg::ServerReady {
                generation: _,
                auto_discovered,
                connection_mode,
                initial_host_mode,
            } => {
                self.workflow_records = Default::default();
                self.workflow_drawer = Default::default();
                self.factory_settings = None;
                self.factory_settings_busy = false;
                self.factory_settings_error = None;
                self.self_improvement_settings = None;
                self.self_improvement_settings_busy = false;
                self.self_improvement_settings_error = None;
                self.self_improvement_project_state = None;
                self.server_error = None;
                self.remote_attach_progress = None;
                self.is_standalone_server = matches!(
                    connection_mode,
                    ConnectionMode::Local {
                        is_standalone: true,
                        ..
                    }
                );
                let is_remote = connection_mode.is_remote();
                self.connection_mode = connection_mode;
                self.surface_state.on_heartbeat_ok(current_hms());
                self.sync_factory_stop(cx);
                if let Some(mode) = initial_host_mode {
                    self.surface_state.set_host_mode(mode, is_remote, None);
                }
                self.qa_pane.update(cx, |pane, cx| {
                    pane.connected = true;
                    cx.notify();
                });
                let ready_client = self.backend.current_desk_client();
                self.diff_pane.update(cx, |pane, cx| {
                    pane.set_workbench_client(ready_client, cx);
                });
                self.bench
                    .lock()
                    .expect("bench")
                    .mark_auto_discovered(auto_discovered);
                if self.center_mode == CenterMode::Bots {
                    self.backend.refresh_bots();
                    self.hydration.bots_dirty = false;
                } else {
                    self.backend.refresh_bots_summary();
                    self.hydration.bots_dirty = true;
                }
                if SecondaryHydrationTracker::should_hydrate_connections_now(
                    self.center_mode,
                    self.show_connect_wizard,
                ) {
                    self.ensure_connections_hydrated(true);
                } else {
                    self.hydration.connections_hydrated = false;
                }
                self.backend.refresh_provider_accounts();
                self.backend.refresh_usage_limits();
                self.backend.fetch_host_status();
                self.setup_state.reset_for_new_connection();
                self.setup_state.loading = true;
                self.backend.fetch_setup_status(generation, false);
                if SecondaryHydrationTracker::should_hydrate_qa_now(
                    self.center_mode,
                    self.project_tab,
                ) {
                    self.ensure_qa_hydrated(
                        self.active_project_id.clone(),
                        self.active_qa_run.clone(),
                    );
                } else {
                    self.hydration.qa_dirty = true;
                }
                if SecondaryHydrationTracker::should_hydrate_mcp_marketplace_now(self.center_mode) {
                    self.ensure_mcp_marketplace_hydrated(true);
                }
                self.backend.refresh_resumable_sessions();
                self.backend
                    .refresh_mcp_preview(self.active_project_id.clone(), None);
                self.backend.refresh_rooms(None);
                self.backend.refresh_factory_settings();
                self.backend.refresh_self_improvement_settings();
                self.sync_status_bar_usage(true);
                if self.center_mode == CenterMode::Connections
                    && self.connections_pane.read(cx).active_tab
                        != crate::connections_pane::ConnectionsTab::Connectors
                {
                    self.connections_pane.update(cx, |pane, cx| {
                        pane.reload_ops(cx);
                    });
                }
                if self.center_mode == CenterMode::AgentConfig {
                    self.agent_config_pane.update(cx, |pane, cx| {
                        pane.reload_all(cx);
                    });
                }
                self.refresh_health_studio_if_open(cx);
                cx.notify();
            }
            BackendMsg::ServerDiscoveryFailed(err) => {
                self.server_error = Some(err.clone());
                self.surface_state.on_transport_closed(err);
                self.factory_stop
                    .update(cx, |control, cx| control.bind(None, cx));
                self.qa_pane.update(cx, |pane, cx| {
                    pane.connected = false;
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::RemoteTunnelExited { reason } => {
                if self.backend.has_live_remote_tunnel() {
                    return;
                }
                self.surface_state.on_transport_closed(reason.clone());
                self.factory_stop
                    .update(cx, |control, cx| control.bind(None, cx));
                let (dest, port) = match &self.connection_mode {
                    ConnectionMode::Remote {
                        destination,
                        local_port,
                        ..
                    } => (destination.clone(), Some(*local_port)),
                    ConnectionMode::Local { .. } => {
                        (self.args.remote_ssh.clone().unwrap_or_default(), None)
                    }
                };
                self.remote_attach_progress =
                    Some(RemoteAttachProgress::forward_failed(dest, port, reason));
                self.qa_pane.update(cx, |pane, cx| {
                    pane.connected = false;
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::RemoteAttachFailed {
                destination,
                reason,
            } => {
                self.surface_state.on_transport_closed(reason.clone());
                self.factory_stop
                    .update(cx, |control, cx| control.bind(None, cx));
                let remote_port =
                    (self.args.remote_attach_port != 0).then_some(self.args.remote_attach_port);
                self.remote_attach_progress = Some(
                    RemoteAttachFailure::from_message(destination, None, remote_port, reason)
                        .to_progress(),
                );
                self.qa_pane.update(cx, |pane, cx| {
                    pane.connected = false;
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::HeartbeatAck => {
                if !self.surface_state.connection.connected {
                    self.sync_factory_stop(cx);
                    self.factory_stop
                        .update(cx, |control, cx| control.refresh(cx));
                }
                self.surface_state.on_heartbeat_ok(current_hms());
                self.qa_pane.update(cx, |pane, cx| {
                    pane.connected = true;
                    cx.notify();
                });
                let ready_client = self.backend.current_desk_client();
                self.diff_pane.update(cx, |pane, cx| {
                    pane.set_workbench_client(ready_client, cx);
                });
                cx.notify();
            }
            BackendMsg::HeartbeatMissed => {
                self.surface_state.on_heartbeat_missed();
                let is_connected = self.surface_state.connection.connected;
                if !is_connected {
                    self.factory_stop
                        .update(cx, |control, cx| control.lost_transport(cx));
                }
                self.qa_pane.update(cx, |pane, cx| {
                    pane.connected = is_connected;
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::RealtimeConnectionChanged(conn_state) => {
                match conn_state {
                    ConnectionState::Open => {
                        let was_disconnected = !self.surface_state.connection.connected;
                        self.surface_state.on_heartbeat_ok(current_hms());
                        self.sync_factory_stop(cx);
                        self.factory_stop
                            .update(cx, |control, cx| control.refresh(cx));
                        if let Some(bot_id) = self.active_bot_id.clone() {
                            self.backend.refresh_bot_scope(bot_id);
                        }
                        if was_disconnected {
                            if let Some(active_sid) = self.active_session_id.clone() {
                                let pane_active = {
                                    let pane = self.thread_pane.read(cx);
                                    pane.awaiting_turn_confirmation
                                        || pane.sending()
                                        || is_active_turn_status(&pane.session_status)
                                };
                                if self.last_active_session_was_running || pane_active {
                                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                                    self.backend.request_thread(active_sid, t_gen);
                                }
                            }
                            if let Some(active_rid) =
                                self.bots_pane.read(cx).active_room_id().map(str::to_string)
                            {
                                self.backend.load_room(active_rid);
                            }
                        }
                    }
                    ConnectionState::Disconnected => {
                        self.ensured_orchestrator = false;
                        self.surface_state
                            .on_transport_closed("realtime disconnected");
                        self.home_project_request_state.dismiss();
                        self.factory_stop
                            .update(cx, |control, cx| control.lost_transport(cx));
                        self.bots_pane
                            .update(cx, |pane, _| pane.reset_chat_streams());
                        self.mobile_pairing_view.update(cx, |view, cx| {
                            view.on_connection_generation_changed(cx);
                        });
                    }
                    ConnectionState::Connecting => {}
                }
                let is_connected = self.surface_state.connection.connected;
                self.qa_pane.update(cx, |pane, cx| {
                    pane.connected = is_connected;
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::RequestQaRefresh { project_id, af_run } => {
                self.hydration
                    .mark_qa_hydrated(project_id.clone(), af_run.clone());
                self.backend.refresh_qa_requests(project_id, af_run);
            }
            BackendMsg::QaResultUpdated { project_id, af_run } => {
                if let Some((req_pid, req_run)) = resolve_qa_result_updated_scope(
                    &mut self.hydration,
                    self.center_mode,
                    self.project_tab,
                    &self.active_project_id,
                    &self.active_qa_run,
                    &project_id,
                    &af_run,
                ) {
                    self.backend.refresh_qa_requests(req_pid, req_run);
                }
                self.refresh_health_studio_if_open(cx);
            }
            BackendMsg::HostStatusLoaded {
                connection,
                resync_epoch,
                request_seq,
                result,
            } => {
                let stamp = RevisionStamp::new(connection, resync_epoch, request_seq);
                if let Ok(st) = result
                    && self.host_status_revision_guard.accept_strict(stamp)
                {
                    self.surface_state
                        .set_host_mode(st.mode, st.headless_host, st.reason);
                    self.sync_safety_gates(cx);
                    cx.notify();
                }
            }
            BackendMsg::HostModeChanged(mode) => {
                let host_epoch = self.backend.bump_host_status_epoch();
                self.host_status_revision_guard
                    .advance_resync_epoch(generation, host_epoch);
                let headless =
                    self.surface_state.host_mode.headless_host || self.connection_mode.is_remote();
                self.surface_state.set_host_mode(mode, headless, None);
                self.sync_safety_gates(cx);
                cx.notify();
            }
            BackendMsg::HostResumeResult(res) => {
                match res {
                    Ok(resp) => {
                        let host_epoch = self.backend.bump_host_status_epoch();
                        self.host_status_revision_guard
                            .advance_resync_epoch(generation, host_epoch);
                        self.surface_state.host_mode.resume_in_flight = false;
                        self.surface_state.host_mode.resume_error = None;
                        self.surface_state.set_host_mode(
                            resp.mode,
                            self.surface_state.host_mode.headless_host,
                            None,
                        );
                    }
                    Err(err) => {
                        self.surface_state.host_mode.resume_in_flight = false;
                        self.surface_state.host_mode.resume_error = Some(err);
                    }
                }
                self.sync_safety_gates(cx);
                cx.notify();
            }
            BackendMsg::AbortOutcome { card_key, outcome } => {
                self.surface_state.on_abort_response(&card_key, outcome);
                cx.notify();
            }
            BackendMsg::RetryPinnedAbort(card_key) => {
                if let Some(target) = self.surface_state.retry_abort(&card_key, now_epoch_ms()) {
                    self.backend.post_af_abort(card_key, target);
                }
                cx.notify();
            }
            BackendMsg::RetryRemoteAttach => {
                if self.args.is_remote_mode()
                    || self.args.remote_ssh.is_some()
                    || self.connection_mode.is_remote()
                {
                    self.start_remote_attach_retry(cx);
                } else {
                    self.backend.retry_discovery(self.args.clone());
                    cx.notify();
                }
            }
            BackendMsg::SwitchToLocalTarget => {
                self.switch_to_local_target(cx);
            }
            BackendMsg::QaRequestsLoaded {
                project_id,
                af_run,
                result,
            } => {
                if !self
                    .hydration
                    .should_apply_qa_requests(&project_id, &af_run)
                {
                    return;
                }
                match result {
                    Ok(reqs) => {
                        let mut by_run: HashMap<String, OverallQaVerdict> = HashMap::new();
                        for req in &reqs {
                            let v =
                                compute_qa_overall_verdict(&req.required_platforms, &req.attempts);
                            by_run.insert(req.af_run.clone(), v);
                        }
                        self.qa_verdicts_by_run = by_run.clone();
                        cap_qa_verdicts_cache(&mut self.qa_verdicts_by_run);
                        self.task_pane.update(cx, |pane, cx| {
                            for run in &mut pane.runs {
                                run.qa_verdict = by_run.get(&run.run_id).copied();
                            }
                            cx.notify();
                        });
                        let reqs_for_bots = reqs.clone();
                        self.qa_pane.update(cx, |pane, cx| {
                            pane.error_message = None;
                            pane.set_requests(reqs, cx);
                        });
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.set_qa_requests(reqs_for_bots, cx);
                        });
                    }
                    Err(err) => {
                        self.qa_pane.update(cx, |pane, cx| {
                            pane.busy = false;
                            pane.error_message = Some(err);
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::QaActionResult(res) => {
                self.qa_pane.update(cx, |pane, cx| {
                    pane.busy = false;
                    pane.error_message = res.err();
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::QaNodesLoaded(res) => {
                if let Ok(resp) = res {
                    self.qa_pane.update(cx, |pane, cx| {
                        pane.set_nodes(resp, cx);
                    });
                }
            }
            BackendMsg::ResumableSessionsLoaded(sessions) => {
                self.resumable_sessions = sessions;
                self.sync_thread_resumable_session(cx);
            }
            BackendMsg::SessionResumeRecoveryResult { session_id, result } => match result {
                Ok(resp) => {
                    let target_sid = if resp.session_id.trim().is_empty() {
                        session_id
                    } else {
                        resp.session_id
                    };
                    if resp.ok {
                        self.resumable_sessions.retain(|r| r.id != target_sid);
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.set_resumable_session(None, now_epoch_ms(), cx);
                        });
                        let msg = if resp.already_queued {
                            "이미 재개 대기열에 등록된 대화를 이어받았습니다."
                        } else {
                            "중단된 대화를 이어서 재개했습니다."
                        };
                        self.action_notice = Some((msg.to_string(), false));
                        if !target_sid.is_empty() {
                            let _ = self
                                .backend
                                .ui_tx
                                .try_send(BackendMsg::SelectSession(target_sid));
                        }
                    } else {
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.set_resuming_recovery(false, cx);
                        });
                    }
                    cx.notify();
                }
                Err(err) => {
                    self.thread_pane.update(cx, |pane, cx| {
                        pane.set_resuming_recovery(false, cx);
                    });
                    self.action_notice = Some((err, true));
                    cx.notify();
                }
            },
            BackendMsg::McpPreviewLoaded {
                project_id,
                bot_id,
                servers,
            } => {
                if let Some(bid) = bot_id {
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_mcp_preview_for_bot(&bid, servers.clone(), cx);
                    });
                } else {
                    let draft_pid = self.active_draft_project_id();
                    let current_pid = self.active_project_id.as_deref().or(draft_pid.as_deref());
                    let matches_thread = project_id.as_deref() == current_pid;
                    if matches_thread {
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.set_mcp_preview(servers, cx);
                        });
                    }
                }
            }
            BackendMsg::OpenTaskQa(af_run) => {
                self.active_qa_run = Some(af_run.clone());
                self.center_mode = CenterMode::Project;
                self.last_workspace_mode = CenterMode::Project;
                self.project_tab = ProjectTab::Qa;
                let pid = self.active_project_id.clone();
                let pr_sha = self.pr_sha_by_run.get(&af_run).cloned();
                self.qa_pane.update(cx, |pane, cx| {
                    pane.set_context(pid.clone(), Some(af_run.clone()), pr_sha, cx);
                });
                self.ensure_qa_hydrated(pid, Some(af_run));
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::ConnectionSnapshotUpdated(connection, state) => {
                let stamp = RevisionStamp::new(connection, state.resync_count, state.last_seq);
                if !self.state_revision_guard.accept_at_least(stamp) {
                    return;
                }
                let bind = state.snapshot.is_some()
                    && self.thread_pane.read(cx).send_connection() != Some(connection);
                let prior_session = bind.then(|| self.active_session_id.clone()).flatten();
                if bind
                    && let Some(server) = self
                        .backend
                        .chat_server_identity(connection, &self.connection_mode)
                {
                    self.thread_pane
                        .update(cx, |pane, _| pane.set_send_connection(connection, server));
                }
                self.apply_desk_state(*state, session_slot, cx);
                if let Some(sid) = prior_session
                    && self.active_session_id.as_deref() == Some(&sid)
                {
                    self.load_session_surfaces(&sid, cx);
                }
            }
            BackendMsg::StateUpdated(state) => {
                let stamp = RevisionStamp::new(generation, state.resync_count, state.last_seq);
                if !self.state_revision_guard.accept_at_least(stamp) {
                    return;
                }
                self.apply_desk_state(*state, session_slot, cx);
            }
            BackendMsg::StateError(err) => {
                self.task_pane.update(cx, |pane, cx| {
                    pane.error_message = Some(err);
                    cx.notify();
                });
            }
            BackendMsg::RealtimeResynced => {
                if let Some(sid) = self.active_session_id.clone() {
                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    self.backend.request_thread(sid.clone(), t_gen);
                    if self.right_panel.diff_open {
                        self.refresh_active_workspace_inspector(&sid, cx);
                    }
                }
                if let Some(pid) = self.active_project_id.clone() {
                    let modal_open = self.show_af_workflow_modal || self.show_af_start_modal;
                    if SecondaryHydrationTracker::should_fetch_project_compositions(
                        self.center_mode,
                        self.active_project_id.as_deref(),
                        modal_open,
                        &pid,
                    ) {
                        self.backend.list_af_compositions(generation, pid);
                    } else {
                        self.af_compositions_by_project.remove(&pid);
                    }
                }
                match self.center_mode {
                    CenterMode::Schedule => {
                        self.schedule_pane.update(cx, |pane, cx| {
                            pane.reload_current_range(cx);
                        });
                    }
                    CenterMode::HealthStudio => {
                        self.refresh_health_studio_if_open(cx);
                    }
                    CenterMode::AgentConfig => {
                        self.agent_config_pane.update(cx, |pane, cx| {
                            pane.reload_all(cx);
                        });
                    }
                    CenterMode::Automations => {
                        self.automations_pane.update(cx, |pane, cx| {
                            pane.reload(cx);
                        });
                    }
                    CenterMode::Connections => {
                        self.backend.refresh_connectors();
                        self.connections_pane.update(cx, |pane, cx| {
                            pane.reload_ops(cx);
                        });
                    }
                    CenterMode::FactoryIncidents => {
                        self.factory_incidents_pane.update(cx, |pane, cx| {
                            pane.reload(cx);
                        });
                    }
                    CenterMode::Settings => {
                        self.backend.refresh_settings_document();
                    }
                    CenterMode::Reports => {
                        self.reports_pane.update(cx, |pane, cx| {
                            pane.reload_all(cx);
                        });
                    }
                    CenterMode::Project if self.project_tab == ProjectTab::Qa => {
                        self.ensure_qa_hydrated(
                            self.active_project_id.clone(),
                            self.active_qa_run.clone(),
                        );
                    }
                    _ => {}
                }
                if self.center_mode == CenterMode::Bots {
                    let active_room = self.bots_pane.read(cx).active_room_id().map(str::to_string);
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.reset_chat_streams();
                        pane.notify_wake(cx);
                    });
                    self.backend.refresh_bots();
                    self.backend.refresh_rooms(None);
                    if let Some(room_id) = active_room {
                        self.backend.load_room(room_id);
                    } else if let Some(bot_id) = self.active_bot_id.clone() {
                        self.backend.load_bot_scope(bot_id);
                    }
                    self.hydration.bots_dirty = false;
                } else {
                    self.backend.refresh_bots_summary();
                    self.backend.refresh_rooms(None);
                    self.hydration.bots_dirty = true;
                }
                self.sync_status_bar_usage(false);
            }
            BackendMsg::ProvidersUpdated { reason, .. } => {
                if reason.as_deref() == Some("account_changed")
                    || self.center_mode == CenterMode::Settings
                {
                    self.backend.refresh_provider_accounts();
                }
            }
            BackendMsg::ScheduleUpdated { bot_id } => {
                if self.center_mode == CenterMode::Schedule {
                    self.schedule_pane.update(cx, |pane, cx| {
                        pane.reload_current_range(cx);
                    });
                }
                if let Some(bid) = bot_id {
                    if SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                        self.center_mode,
                        self.active_bot_id.as_deref(),
                        &bid,
                    ) {
                        self.backend.load_bot_scope(bid);
                    } else {
                        self.hydration.bots_dirty = true;
                    }
                }
                cx.notify();
            }
            BackendMsg::AfCompositionsUpdated {
                connection,
                project_id,
            } => {
                let target_pid = project_id.or_else(|| self.active_project_id.clone());
                if let Some(pid) = target_pid {
                    self.af_compositions_by_project.remove(&pid);
                    let modal_open = self.show_af_workflow_modal || self.show_af_start_modal;
                    if SecondaryHydrationTracker::should_fetch_project_compositions(
                        self.center_mode,
                        self.active_project_id.as_deref(),
                        modal_open,
                        &pid,
                    ) {
                        self.backend.list_af_compositions(connection, pid);
                    }
                }
                cx.notify();
            }
            BackendMsg::BotsEstopUpdated(active) => {
                if let Some(estop) = active {
                    self.bots_estop = estop;
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_estop(estop, cx);
                    });
                    self.sync_safety_gates(cx);
                }
                if self.center_mode == CenterMode::Bots {
                    self.backend.refresh_bots();
                    self.hydration.bots_dirty = false;
                } else {
                    self.backend.refresh_bots_summary();
                    self.hydration.bots_dirty = true;
                }
                if self.center_mode == CenterMode::Schedule {
                    self.schedule_pane.update(cx, |pane, cx| {
                        pane.reload_current_range(cx);
                    });
                }
                self.refresh_health_studio_if_open(cx);
                cx.notify();
            }
            BackendMsg::BotsListChanged { bot_id } => {
                if self.center_mode == CenterMode::Bots {
                    self.backend.refresh_bots();
                    if let Some(bid) = bot_id
                        && SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                            self.center_mode,
                            self.active_bot_id.as_deref(),
                            &bid,
                        )
                    {
                        self.backend.load_bot_scope(bid);
                    }
                    self.hydration.bots_dirty = false;
                } else {
                    self.backend.refresh_bots_summary();
                    self.hydration.bots_dirty = true;
                }
                if self.center_mode == CenterMode::Schedule {
                    self.schedule_pane.update(cx, |pane, cx| {
                        pane.reload_current_range(cx);
                    });
                }
                self.refresh_health_studio_if_open(cx);
                cx.notify();
            }
            BackendMsg::BotApprovalsChanged { bot_id } => {
                if self.center_mode == CenterMode::Bots {
                    self.backend.refresh_bots();
                    if let Some(bid) = bot_id
                        && SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                            self.center_mode,
                            self.active_bot_id.as_deref(),
                            &bid,
                        )
                    {
                        self.backend.load_bot_scope(bid);
                    }
                    self.hydration.bots_dirty = false;
                } else {
                    self.backend.refresh_bot_approvals();
                    self.hydration.bots_dirty = true;
                }
                self.refresh_health_studio_if_open(cx);
                cx.notify();
            }
            BackendMsg::AutomationsChanged => {
                if self.center_mode == CenterMode::Automations {
                    self.automations_pane.update(cx, |pane, cx| {
                        pane.reload(cx);
                    });
                }
                if self.center_mode == CenterMode::Schedule {
                    self.schedule_pane.update(cx, |pane, cx| {
                        pane.reload_current_range(cx);
                    });
                }
                cx.notify();
            }
            BackendMsg::ConnectorsChanged => {
                self.backend.refresh_connectors();
                if self.center_mode == CenterMode::Bots
                    && let Some(bot_id) = self.active_bot_id.clone()
                {
                    self.backend.refresh_bot_scope(bot_id);
                }
                cx.notify();
            }
            BackendMsg::WorkflowChanged { bot_id, run_id } => {
                if self.center_mode == CenterMode::Bots {
                    let target_bot = bot_id.or_else(|| self.active_bot_id.clone());
                    if let Some(bid) = target_bot
                        && SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                            self.center_mode,
                            self.active_bot_id.as_deref(),
                            &bid,
                        )
                    {
                        self.backend.refresh_bot_scope(bid);
                    }
                    if let Some(rid) = run_id
                        && self.bots_pane.read(cx).has_loaded_workflow_trace(&rid)
                    {
                        self.backend.refresh_workflow_run_trace(rid);
                    }
                } else {
                    self.hydration.bots_dirty = true;
                }
                cx.notify();
            }
            BackendMsg::OrchestratorStartedFresh(result) => {
                self.starting_fresh_home = false;
                match result {
                    Ok(new_sid) => {
                        self.new_task_draft_mode = false;
                        *self.draft_project_slot.lock().expect("draft_project") = None;
                        *self.draft_model_slot.lock().expect("draft_model") = None;
                        self.center_mode = CenterMode::Home;
                        self.last_workspace_mode = CenterMode::Home;
                        self.action_notice = None;
                        if let Some(sid) = new_sid {
                            self.orchestrator_session_id = Some(sid.clone());
                            self.active_session_id = Some(sid.clone());
                            *session_slot.lock().expect("sid") = Some(sid.clone());
                            self.initial_session_loaded = true;
                            self.pending_thread_focus = true;
                            self.load_session_surfaces(&sid, cx);
                        } else {
                            self.orchestrator_session_id = None;
                            self.clear_active_session_surfaces(session_slot, cx);
                        }
                        self.sync_sidebar_projects(cx);
                        self.sync_thread_pending_approvals(cx);
                        self.sync_sidebar_selection(cx);
                        self.sync_thread_model_picker(cx);
                    }
                    Err(err) => {
                        self.action_notice = Some((err, true));
                    }
                }
                cx.notify();
            }
            BackendMsg::SlashCommandsLoaded {
                scope_key,
                commands,
            } => {
                if self.slash_commands_scope_key.as_deref() == Some(scope_key.as_str()) {
                    self.thread_pane.update(cx, |pane, cx| {
                        pane.set_slash_commands(commands, cx);
                    });
                }
            }
            BackendMsg::SideChatStarted {
                parent_session_id,
                result,
            } => {
                match result {
                    Ok(side_session_id) => {
                        self.side_chat_sessions.insert(side_session_id.clone());
                        let _ = self
                            .backend
                            .ui_tx
                            .try_send(BackendMsg::SelectSession(side_session_id));
                    }
                    Err(err) => {
                        if self.active_session_id.as_deref() == Some(parent_session_id.as_str()) {
                            self.thread_pane.update(cx, |pane, cx| {
                                pane.error_message = Some(err);
                                cx.notify();
                            });
                        }
                    }
                }
                cx.notify();
            }
            BackendMsg::SessionCompacted { session_id, result } => {
                match result {
                    Ok(()) => {
                        if self.active_session_id.as_deref() == Some(session_id.as_str()) {
                            let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                            self.backend.request_thread(session_id, t_gen);
                        }
                    }
                    Err(err) => {
                        if self.active_session_id.as_deref() == Some(session_id.as_str()) {
                            self.thread_pane.update(cx, |pane, cx| {
                                pane.error_message = Some(err);
                                cx.notify();
                            });
                        }
                    }
                }
                cx.notify();
            }
            BackendMsg::SessionExported {
                session_id,
                format,
                result,
            } => {
                if self.active_session_id.as_deref() == Some(session_id.as_str()) {
                    self.thread_pane.update(cx, |pane, cx| {
                        pane.apply_session_export_result(format, result, cx);
                    });
                }
                cx.notify();
            }
            BackendMsg::JumpToSearchHit {
                session_id,
                thread_id,
                anchor_item_id,
            } => {
                self.thread_pane.update(cx, |pane, _| {
                    pane.request_jump_to_item(session_id.clone(), thread_id, anchor_item_id);
                });
                let _ = self
                    .backend
                    .ui_tx
                    .try_send(BackendMsg::SelectSession(session_id));
                cx.notify();
            }
            BackendMsg::HomeProjectRequestStarted {
                target_label,
                content,
            } => {
                self.home_project_request_state
                    .begin_send(target_label, content);
                cx.notify();
            }
            BackendMsg::HomeProjectRequestFinished {
                generation,
                target_label,
                content,
                model_selection,
                result,
            } => {
                if generation != self.backend.connection_generation() {
                    return;
                }
                let names: HashMap<String, String> = self
                    .projects
                    .iter()
                    .map(|p| (p.id.clone(), p.name.clone()))
                    .collect();
                self.home_project_request_state.apply_request_result(
                    target_label,
                    content,
                    model_selection,
                    result,
                    |pid| names.get(pid).cloned(),
                );
                let ambiguous_first = match &self.home_project_request_state {
                    ui_components::home_project_request::HomeProjectRequestUiState::Ambiguous {
                        candidates,
                        ..
                    } => candidates
                        .first()
                        .map(|c| (c.project_id.clone(), c.project_name.clone())),
                    _ => None,
                };
                if let Some((candidate_id, candidate_name)) = ambiguous_first {
                    self.set_target_suggestion(
                        project_home_confirm::PreSendTargetKind::ProjectPm {
                            project_id: candidate_id,
                            stale_epoch: false,
                        },
                        candidate_name,
                        "요청과 일치하는 프로젝트 후보예요. 바꾸거나 취소할 수 있어요.".to_string(),
                    );
                }
                cx.notify();
            }
            BackendMsg::HomeProjectConfirmFinished {
                generation,
                binding_id,
                result,
            } => {
                if generation != self.backend.connection_generation() {
                    return;
                }
                let names: HashMap<String, String> = self
                    .projects
                    .iter()
                    .map(|p| (p.id.clone(), p.name.clone()))
                    .collect();
                self.home_project_request_state
                    .apply_confirm_result(&binding_id, result, |pid| names.get(pid).cloned());
                cx.notify();
            }
            BackendMsg::SelectHomeProjectTarget(target) => {
                *self
                    .home_project_target_slot
                    .lock()
                    .expect("home_project_target") = target;
                cx.notify();
            }
            BackendMsg::ConfirmHomeProjectCandidate(project_id) => {
                if let Some((binding_id, body)) =
                    self.home_project_request_state.begin_confirm(&project_id)
                {
                    let generation = self.backend.connection_generation();
                    self.backend
                        .confirm_home_project_request(generation, binding_id, body);
                    cx.notify();
                }
            }
            BackendMsg::DismissHomeProjectRequest => {
                self.home_project_request_state.dismiss();
                cx.notify();
            }
            BackendMsg::SelectSession(sid) => self.select_session(sid, cx),
            BackendMsg::SelectProject(project_id) => {
                self.save_active_isolated_draft(cx);
                self.pending_target_suggestion = None;
                self.project_overview = None;
                let pending_task = self
                    .pending_project_task_slot
                    .lock()
                    .expect("project_task")
                    .take();
                self.active_project_id = Some(project_id.clone());
                self.sync_self_improvement_project_scope();
                self.center_mode = CenterMode::Project;
                self.last_workspace_mode = CenterMode::Project;
                self.project_tab = ProjectTab::Chat;
                if !self.af_compositions_by_project.contains_key(&project_id) {
                    self.backend
                        .list_af_compositions(generation, project_id.clone());
                }
                self.diff_manual_override = None;
                if !self.bench_enabled {
                    self.right_panel.set_diff_open(false);
                }

                let active_draft_pid = self.active_draft_project_id();
                let pending_starter_prefill = self
                    .pending_project_draft_prefill
                    .take_if(|(pid, _)| pid == &project_id)
                    .map(|(_, text)| text);
                let has_explicit_prefill = pending_starter_prefill.is_some();
                if let Some(starter_text) = pending_starter_prefill {
                    let project_name = self
                        .projects
                        .iter()
                        .find(|p| p.id == project_id)
                        .map(|p| p.name.clone());
                    self.new_task_draft_mode = true;
                    self.active_session_id = None;
                    *session_slot.lock().expect("sid") = None;
                    *self.draft_project_slot.lock().expect("draft_project") =
                        Some(project_id.clone());
                    *self.draft_model_slot.lock().expect("draft_model") = None;
                    self.pending_thread_focus = true;
                    self.task_pane.update(cx, |pane, _| {
                        pane.collapsed_projects.remove(&project_id);
                    });
                    self.diff_pane.update(cx, |pane, cx| {
                        pane.clear_session();
                        cx.notify();
                    });
                    self.thread_pane.update(cx, |pane, cx| {
                        pane.begin_new_task_draft(project_name);
                        pane.set_composer_prefill(&starter_text, cx);
                    });
                } else {
                    match resolve_project_selection_target(
                        &self.projects,
                        &project_id,
                        pending_task,
                        active_draft_pid.as_deref(),
                    ) {
                        ProjectSelectionTarget::OpenSession {
                            session_id: sid,
                            force_reload_if_same,
                        } => {
                            self.new_task_draft_mode = false;
                            *self.draft_project_slot.lock().expect("draft_project") = None;
                            *self.draft_model_slot.lock().expect("draft_model") = None;
                            let changed = self.active_session_id.as_deref() != Some(sid.as_str());
                            self.active_session_id = Some(sid.clone());
                            *session_slot.lock().expect("sid") = Some(sid.clone());
                            if changed {
                                self.load_session_surfaces(&sid, cx);
                            } else if force_reload_if_same {
                                let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                                self.backend.request_thread(sid, t_gen);
                            }
                        }
                        ProjectSelectionTarget::OpenNewTaskDraft { project_name } => {
                            self.new_task_draft_mode = true;
                            self.active_session_id = None;
                            *session_slot.lock().expect("sid") = None;
                            *self.draft_project_slot.lock().expect("draft_project") =
                                Some(project_id.clone());
                            *self.draft_model_slot.lock().expect("draft_model") = None;
                            self.pending_thread_focus = true;
                            self.task_pane.update(cx, |pane, _| {
                                pane.collapsed_projects.remove(&project_id);
                            });
                            self.diff_pane.update(cx, |pane, cx| {
                                pane.clear_session();
                                cx.notify();
                            });
                            self.thread_pane.update(cx, |pane, cx| {
                                pane.begin_new_task_draft(project_name);
                                cx.notify();
                            });
                        }
                        ProjectSelectionTarget::ShowTasksPrTab => {
                            self.project_tab = ProjectTab::TasksPr;
                        }
                    }
                }
                if !has_explicit_prefill {
                    self.restore_isolated_draft_for(
                        project_home_starters::DraftTargetKey::Project(project_id.clone()),
                        cx,
                    );
                }
                self.sync_sidebar_projects(cx);
                self.sync_thread_pending_approvals(cx);
                self.sync_sidebar_selection(cx);
                self.sync_thread_model_picker(cx);
                self.backend.refresh_mcp_preview(Some(project_id), None);
                self.sync_thread_resumable_session(cx);
                self.sync_thread_side_chat_context(cx);
                self.refresh_thread_slash_commands(cx);
                cx.notify();
            }
            BackendMsg::NavigateHome => {
                self.save_active_isolated_draft(cx);
                self.pending_target_suggestion = None;
                self.center_mode = CenterMode::Home;
                self.last_workspace_mode = CenterMode::Home;
                self.activate_home_session(session_slot, cx);
                self.restore_isolated_draft_for(project_home_starters::DraftTargetKey::Home, cx);
                self.sync_status_bar_usage(false);
                cx.notify();
            }
            BackendMsg::NavigateConfirm => {
                self.center_mode = CenterMode::Confirm;
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::NavigateSettings => {
                self.navigate_to_settings(None, cx);
            }
            BackendMsg::NavigateSettingsGeneral => {
                self.navigate_to_settings(Some(crate::settings_pane::SettingsTab::General), cx);
            }
            BackendMsg::NavigateConnections => {
                self.center_mode = CenterMode::Connections;
                self.ensure_connections_hydrated(true);
                self.backend.refresh_network_status();
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::NavigateAutomations => {
                self.center_mode = CenterMode::Automations;
                let client = self.backend.current_desk_client();
                let pid = self.active_project_id.clone();
                let pname = self.active_project().map(|p| p.name.clone());
                self.automations_pane.update(cx, |pane, cx| {
                    pane.set_context(client, pid, pname, cx);
                });
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::SelectSchedule => {
                self.center_mode = CenterMode::Schedule;
                let has_bots = self.bots_count > 0;
                self.schedule_pane.update(cx, |pane, cx| {
                    pane.set_has_bots(has_bots, cx);
                    pane.reload_current_range(cx);
                });
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::SelectHealthStudio => {
                self.center_mode = CenterMode::HealthStudio;
                let days = self.health_studio_pane.read(cx).window_days();
                let request_gen = self
                    .health_studio_pane
                    .update(cx, |pane, cx| pane.begin_loading(cx));
                self.backend.fetch_health_studio(days, request_gen);
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::OpenGlobalSearch => {
                if self.show_global_search_modal {
                    return;
                }
                self.show_global_search_modal = true;
                self.pending_global_search_focus = true;
                let mode = self.theme_mode;
                self.global_search_modal.update(cx, |m, cx| {
                    m.set_theme_mode(mode, cx);
                });
                cx.notify();
            }
            BackendMsg::HealthStudioLoaded {
                request_gen,
                snapshot,
            } => {
                self.health_studio_pane.update(cx, |pane, cx| {
                    pane.apply_snapshot(request_gen, snapshot, cx);
                });
                cx.notify();
            }
            BackendMsg::OncallReproPlanCreated(result) => {
                self.health_studio_pane.update(cx, |pane, cx| {
                    pane.apply_plan_created(result, cx);
                });
                cx.notify();
            }
            BackendMsg::OncallReproPlanDecided(result) => {
                self.health_studio_pane.update(cx, |pane, cx| {
                    pane.apply_plan_decided(result, cx);
                });
                cx.notify();
            }
            BackendMsg::HillClimbRunStarted(result) => {
                self.health_studio_pane.update(cx, |pane, cx| {
                    pane.apply_hill_climb_started(result, cx);
                });
                cx.notify();
            }
            BackendMsg::ScheduleCalendarLoaded {
                request_gen,
                result,
            } => {
                self.schedule_pane.update(cx, |pane, cx| {
                    pane.apply_calendar_result(request_gen, result, cx);
                });
                cx.notify();
            }
            BackendMsg::OpenConnectWizard(kind) => {
                let target_kind = kind.unwrap_or(ExternalConnectorKind::Slack);
                self.ensure_connections_hydrated(false);
                let is_remote = self.connection_mode.is_remote();
                let gate_blocked = !self.surface_state.can_start_work()
                    || self.bots_estop
                    || self.latest_gate.blocked;
                self.show_connect_wizard = true;
                self.pending_wizard_focus = true;
                self.connect_wizard_modal.update(cx, |modal, cx| {
                    modal.open_for_kind(target_kind, is_remote, gate_blocked, cx);
                });
                cx.notify();
            }
            BackendMsg::CloseConnectWizard => {
                self.show_connect_wizard = false;
                self.connect_wizard_modal.update(cx, |modal, cx| {
                    modal.state.clear_secrets();
                    modal.state.busy = false;
                    cx.notify();
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::ConnectorsLoaded(res) => match res {
                Ok(resp) => {
                    let configured_oauth_providers = resp.oauth_configured_providers.clone();
                    self.latest_connectors = resp.connectors.clone();
                    self.latest_gate = resp.gate.clone();
                    self.connect_wizard_modal.update(cx, |modal, cx| {
                        modal.set_oauth_configured_providers(configured_oauth_providers, cx);
                    });
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_available_connectors(resp.connectors.clone(), cx);
                    });
                    self.mcp_marketplace_pane.update(cx, |pane, cx| {
                        pane.connectors = resp.connectors.clone();
                        cx.notify();
                    });
                    self.connections_pane.update(cx, |pane, cx| {
                        pane.apply_response(resp, cx);
                    });
                    self.sync_safety_gates(cx);
                }
                Err(err) => {
                    self.connections_pane.update(cx, |pane, cx| {
                        pane.loading = false;
                        pane.busy = false;
                        pane.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::ConnectorUpserted(res) => match res {
                Ok(connector) => {
                    self.show_connect_wizard = false;
                    self.connect_wizard_modal.update(cx, |modal, cx| {
                        modal.state.clear_secrets();
                        modal.state.busy = false;
                        modal.state.error_message = None;
                        cx.notify();
                    });
                    self.connections_pane.update(cx, |pane, cx| {
                        pane.busy = false;
                        pane.error_message = None;
                        pane.status_banner =
                            Some(format!("{} 연결이 저장되었습니다.", connector.label));
                        cx.notify();
                    });
                }
                Err(err) => {
                    self.connect_wizard_modal.update(cx, |modal, cx| {
                        modal.state.busy = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::ConnectorOAuthStarted(res) => match res {
                Ok(start) => {
                    let trimmed_url = start.authorize_url.trim().to_string();
                    if trimmed_url.starts_with("https://")
                        || crate::backend::is_allowed_local_browser_url(&trimmed_url)
                    {
                        #[cfg(target_os = "macos")]
                        {
                            let _ = std::process::Command::new("open").arg(&trimmed_url).spawn();
                        }
                        #[cfg(target_os = "linux")]
                        {
                            let _ = std::process::Command::new("xdg-open")
                                .arg(&trimmed_url)
                                .spawn();
                        }
                    }
                    let is_loopback = start.mode == "loopback";
                    let expected_state = start.state.clone();
                    let target_connector_id =
                        self.connect_wizard_modal.read(cx).state.connector_id();
                    let prev_updated_at = self
                        .latest_connectors
                        .iter()
                        .find(|c| c.id == target_connector_id)
                        .map(|c| c.updated_at.clone());
                    self.connect_wizard_modal.update(cx, |modal, cx| {
                        modal.state.busy = false;
                        modal.state.error_message = None;
                        modal.state.pending_oauth_state = Some(start.state);
                        modal.state.pending_authorize_url = Some(start.authorize_url);
                        modal.state.verify_message = Some(if is_loopback {
                            "브라우저에서 로그인을 완료하면 자동으로 연결됩니다.".to_string()
                        } else {
                            "브라우저에서 로그인한 뒤 표시된 코드나 주소를 붙여넣어 주세요."
                                .to_string()
                        });
                        cx.notify();
                    });
                    if is_loopback {
                        let backend = self.backend.clone();
                        cx.spawn(async move |this, cx| {
                            for _ in 0..60 {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_secs(2))
                                    .await;
                                let should_continue = this
                                    .update(cx, |app, cx| {
                                        if !app.show_connect_wizard {
                                            return false;
                                        }
                                        let still_waiting = app
                                            .connect_wizard_modal
                                            .read(cx)
                                            .state
                                            .pending_oauth_state
                                            .as_deref()
                                            == Some(expected_state.as_str());
                                        if !still_waiting {
                                            return false;
                                        }
                                        if let Some(conn) = app
                                            .latest_connectors
                                            .iter()
                                            .find(|c| c.id == target_connector_id)
                                            && conn.has_credentials
                                            && matches!(
                                                conn.state,
                                                desk_protocol::ExternalConnectorState::Connected
                                                    | desk_protocol::ExternalConnectorState::Paused
                                            )
                                            && prev_updated_at.as_deref()
                                                != Some(conn.updated_at.as_str())
                                        {
                                            let label = conn.label.clone();
                                            app.show_connect_wizard = false;
                                            app.connect_wizard_modal.update(cx, |modal, cx| {
                                                modal.state.clear_secrets();
                                                modal.state.busy = false;
                                                modal.state.error_message = None;
                                                cx.notify();
                                            });
                                            app.connections_pane.update(cx, |pane, cx| {
                                                pane.busy = false;
                                                pane.error_message = None;
                                                pane.status_banner =
                                                    Some(format!("{label} 연결이 완료되었습니다."));
                                                cx.notify();
                                            });
                                            cx.notify();
                                            return false;
                                        }
                                        true
                                    })
                                    .unwrap_or(false);
                                if !should_continue {
                                    break;
                                }
                                backend.refresh_connectors();
                            }
                        })
                        .detach();
                    }
                }
                Err(err) => {
                    self.connect_wizard_modal.update(cx, |modal, cx| {
                        modal.state.busy = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::ConnectorActionDone(res) => {
                self.connections_pane.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(msg) => {
                            pane.error_message = None;
                            pane.status_banner = Some(msg);
                        }
                        Err(err) => {
                            pane.error_message = Some(err);
                        }
                    }
                    cx.notify();
                });
            }
            BackendMsg::OpenMobilePairing => {
                self.show_mobile_pairing_modal = true;
                self.pending_mobile_pairing_focus = true;
                self.mobile_pairing_view.update(cx, |view, cx| {
                    view.set_loading(true, cx);
                });
                self.backend.refresh_network_status();
                cx.notify();
            }
            BackendMsg::CloseMobilePairing => {
                self.show_mobile_pairing_modal = false;
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::ConnectionGenerationChanged => {
                self.factory_settings = None;
                self.factory_settings_busy = false;
                self.factory_settings_error = None;
                self.self_improvement_settings = None;
                self.self_improvement_settings_busy = false;
                self.self_improvement_settings_error = None;
                self.self_improvement_project_state = None;
                self.workflow_drawer = Default::default();
                self.workflow_records = Default::default();
                self.backend.refresh_factory_settings();
                self.backend.refresh_self_improvement_settings();
                self.mobile_pairing_view.update(cx, |view, cx| {
                    view.on_connection_generation_changed(cx);
                });
            }
            BackendMsg::NetworkStatusLoaded {
                request_gen,
                result,
            } => match result {
                Ok(bundle) => {
                    let devices_for_settings = bundle.network.devices.clone();
                    let net_enabled = bundle.network.enabled;
                    let net_port = bundle.network.port;
                    let net_has_pw = bundle.network.password_set;
                    self.settings_pane.update(cx, |pane, cx| {
                        pane.connected_devices = devices_for_settings;
                        match pane.network_status.as_mut() {
                            Some(existing) => {
                                existing.enabled = net_enabled;
                                existing.port = net_port;
                                existing.has_password = net_has_pw;
                            }
                            None => {
                                pane.network_status =
                                    Some(desk_protocol::NetworkSettingsResponse {
                                        enabled: net_enabled,
                                        port: net_port,
                                        has_password: net_has_pw,
                                        ..Default::default()
                                    });
                            }
                        }
                        cx.notify();
                    });
                    self.mobile_pairing_view.update(cx, |view, cx| {
                        view.apply_network_state_with_gen(
                            request_gen,
                            bundle.network,
                            bundle.tailscale,
                            bundle.tailscale_error,
                            bundle.vpn_probe,
                            cx,
                        );
                    });
                    cx.notify();
                }
                Err(err) => {
                    self.mobile_pairing_view.update(cx, |view, cx| {
                        if request_gen == 0 || request_gen >= view.network_status_gen {
                            view.loading = false;
                            view.error_message = Some(err);
                            cx.notify();
                        }
                    });
                }
            },
            BackendMsg::MobilePairIssued {
                request_gen,
                scope,
                result,
            } => {
                self.mobile_pairing_view.update(cx, |view, cx| {
                    view.apply_mobile_pair_with_gen(request_gen, scope, result, cx);
                });
            }
            BackendMsg::TailscaleToggled {
                request_gen,
                keep_busy,
                result,
            } => {
                self.mobile_pairing_view.update(cx, |view, cx| {
                    view.apply_tailscale_status_with_gen(request_gen, keep_busy, result, cx);
                });
            }
            BackendMsg::TailscalePairIssued {
                request_gen,
                result,
            } => {
                self.mobile_pairing_view.update(cx, |view, cx| {
                    view.apply_tailscale_pair_with_gen(request_gen, result, cx);
                });
            }
            BackendMsg::NetworkDeviceRevoked(res) => {
                if let Ok((_, ref bundle)) = res {
                    let devices_for_settings = bundle.network.devices.clone();
                    self.settings_pane.update(cx, |pane, cx| {
                        pane.connected_devices = devices_for_settings;
                        cx.notify();
                    });
                }
                self.mobile_pairing_view.update(cx, |view, cx| {
                    view.apply_device_revoked(
                        res.map(|(message, b)| RevokeDeviceUpdate {
                            message,
                            network: b.network,
                            tailscale: b.tailscale,
                            tailscale_error: b.tailscale_error,
                            vpn_probe: b.vpn_probe,
                        }),
                        cx,
                    );
                });
                cx.notify();
            }
            BackendMsg::AgentConfigCliSynced { project_id, result } => {
                self.agent_config_pane.update(cx, |pane, cx| {
                    pane.apply_cli_sync_result(project_id.as_deref(), result, cx);
                });
                cx.notify();
            }
            BackendMsg::BotBindingsLoaded { bot_id, bindings } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_bot_bindings(&bot_id, bindings, cx);
                });
            }
            BackendMsg::BotApprovalCardsLoaded(cards) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_bot_approval_cards(cards.clone(), cx);
                });
                self.inbox_pane.update(cx, |pane, cx| {
                    pane.set_bot_approvals(cards);
                    cx.notify();
                });
                self.recalculate_confirm_counts(cx);
                cx.notify();
            }
            BackendMsg::OpenWebUi(path_suffix) => {
                self.open_web_ui(path_suffix.as_deref(), cx);
            }
            BackendMsg::ToggleTheme => {
                self.toggle_theme(cx);
            }
            BackendMsg::SessionTranscriptChanged(sid) => {
                if self.active_session_id.as_deref() == Some(sid.as_str()) {
                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    self.backend.request_thread(sid, t_gen);
                }
            }
            BackendMsg::SessionTurnProgress {
                session_id,
                turn_id,
                label,
                phase,
                heartbeat,
            } => {
                self.thread_pane.update(cx, |pane, cx| {
                    pane.apply_turn_progress(&session_id, &turn_id, label, phase, heartbeat, cx);
                });
            }
            BackendMsg::SessionTurnFailed {
                connection: _,
                session_id,
                error_code,
            } => {
                let is_auth_required = error_code.as_deref().map(str::trim).is_some_and(|code| {
                    code.eq_ignore_ascii_case(working_card::AUTH_REQUIRED_ERROR_CODE)
                });
                if is_auth_required {
                    if let Some(provider) = self
                        .sessions_meta
                        .get(&session_id)
                        .map(|meta| meta.provider.trim().to_string())
                        .filter(|p| !p.is_empty())
                    {
                        self.pending_auth_expired_sessions.remove(&session_id);
                        if apply_turn_failure_auth_expiry(
                            &mut self.provider_accounts_state,
                            &provider,
                            error_code.as_deref(),
                        ) {
                            self.sync_picker_auth_needed(cx);
                            cx.notify();
                        }
                    } else {
                        self.pending_auth_expired_sessions
                            .insert(session_id, HashSet::new());
                    }
                }
            }
            BackendMsg::ThreadLoaded {
                session_id,
                generation,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str())
                    || generation != self.thread_gen.load(Ordering::Relaxed)
                {
                    return;
                }
                match result {
                    Ok(payload) => {
                        let clean_title = normalize_session_title(&payload.title);
                        let prev_running = self.last_active_session_was_running;
                        let now_running = is_active_turn_status(&payload.status);
                        self.last_active_session_was_running = now_running;
                        if let Some(pid) = payload
                            .project_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            if payload.project_archived {
                                self.archived_project_ids.insert(pid.to_string());
                            } else {
                                self.archived_project_ids.remove(pid);
                            }
                        }
                        let effective_archived = is_session_or_project_archived(
                            payload.archived,
                            payload.project_archived,
                            &payload.status,
                            payload.project_id.as_deref(),
                            &self.archived_project_ids,
                        );
                        let payload_provider = payload.provider;
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.session_id = Some(session_id.clone());
                            pane.session_title = clean_title;
                            pane.session_status = payload.status;
                            pane.session_archived = effective_archived;
                            if !effective_archived {
                                pane.archive_project_id = None;
                            }
                            pane.set_item_thread_ids(payload.item_thread_ids);
                            pane.set_items(session_id.clone(), payload.items);
                            pane.sync_last_user_prompt(payload.last_user_prompt);
                            pane.apply_ordered_work_items(
                                session_id.clone(),
                                Some(payload.seq),
                                None,
                                payload.work_items,
                            );
                            pane.sync_working_timer(cx);
                            pane.error_message = None;
                            cx.notify();
                        });
                        if let Some(recovered) =
                            self.pending_auth_expired_sessions.remove(&session_id)
                            && settle_pending_auth_expired_session(
                                &mut self.provider_accounts_state,
                                &recovered,
                                &payload_provider,
                            )
                        {
                            self.sync_picker_auth_needed(cx);
                            cx.notify();
                        }
                        if prev_running && !now_running {
                            self.refresh_active_workspace_inspector(&session_id, cx);
                        }
                        if prev_running != now_running || now_running {
                            self.sync_status_bar_usage(prev_running && !now_running);
                        }
                        self.bench
                            .lock()
                            .expect("bench")
                            .mark_thread_loaded(payload.raw_item_count);
                    }
                    Err(err) => {
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.loading = false;
                            pane.awaiting_turn_confirmation = false;
                            pane.sync_working_timer(cx);
                            pane.error_message = Some(err);
                            cx.notify();
                        });
                    }
                }
            }
            BackendMsg::WorkItemsUpdated {
                session_id,
                request_seq,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str()) {
                    return;
                }
                match result {
                    Ok((work_items, seq)) => {
                        self.thread_pane.update(cx, |pane, cx| {
                            if pane.apply_ordered_work_items(
                                session_id,
                                seq,
                                Some(request_seq),
                                work_items,
                            ) {
                                pane.error_message = None;
                                cx.notify();
                            }
                        });
                    }
                    Err(err) => {
                        self.thread_pane.update(cx, |pane, cx| {
                            if pane.accepts_work_items_error(&session_id, request_seq) {
                                pane.error_message = Some(err);
                                cx.notify();
                            }
                        });
                    }
                }
            }
            BackendMsg::ChatSendFinished { request, result } => {
                let (created, status) = match result {
                    Ok(sid) => (sid, Ok(())),
                    Err(failure) => (None, Err(failure)),
                };
                let sent = status.is_ok();
                let active = self
                    .thread_pane
                    .update(cx, |pane, cx| pane.finish_send(request, status, cx));
                let Some(intent) = active.filter(|i| sent && i.generation == generation) else {
                    return;
                };
                if let Some(sid) = created {
                    if self.new_task_draft_mode
                        && !self.show_new_session_modal
                        && self.is_workflow_chat()
                        && self.thread_pane.read(cx).unchanged_start(&intent)
                    {
                        self.new_task_draft_mode = false;
                        *self.draft_project_slot.lock().expect("draft project") = None;
                        *self.draft_model_slot.lock().expect("draft model") = None;
                        self.active_session_id = Some(sid.clone());
                        self.initial_session_loaded = true;
                        *session_slot.lock().expect("sid") = Some(sid.clone());
                        self.load_session_surfaces(&sid, cx);
                        self.sync_sidebar_projects(cx);
                        self.sync_thread_pending_approvals(cx);
                        self.sync_thread_resumable_session(cx);
                        self.sync_sidebar_selection(cx);
                        cx.notify();
                    }
                } else if let thread_pane::chat_send::Chat::Existing(sid) = &intent.origin.chat
                    && self.active_session_id.as_deref() == Some(sid.as_ref())
                {
                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    self.backend.request_thread(sid.to_string(), t_gen);
                }
            }
            BackendMsg::OptimisticRemoveInboxItem(item_id) => {
                self.optimistically_remove_inbox_item(&item_id, cx);
            }
            BackendMsg::OptimisticRemoveBotApproval(card_id) => {
                self.optimistically_remove_bot_approval(&card_id, cx);
            }
            BackendMsg::InboxActionResult { item_id, result } => {
                let err_msg = result.err();
                self.inbox_pane.update(cx, |pane, cx| {
                    pane.busy_item_id = None;
                    pane.error_message = err_msg.clone();
                    cx.notify();
                });
                if let Some(err) = err_msg {
                    self.thread_pane.update(cx, |pane, cx| {
                        pane.mark_last_approval_outcome(
                            desk_protocol::ApprovalOutcome::OutcomeUnknown,
                        );
                        pane.error_message = Some(err);
                        cx.notify();
                    });
                    self.backend.refresh_snapshot();
                    self.sync_thread_pending_approvals(cx);
                } else {
                    self.optimistically_remove_inbox_item(&item_id, cx);
                }
            }
            BackendMsg::AttachRetryResult { item_id, result } => {
                let is_ok = result.is_ok();
                self.inbox_pane.update(cx, |pane, cx| {
                    pane.finish_attach_retry(&item_id, result);
                    cx.notify();
                });
                if is_ok {
                    self.backend.refresh_af_state();
                }
            }
            BackendMsg::OpenNewSessionModal => {
                let explicit_pid = self
                    .pending_new_task_project_slot
                    .lock()
                    .expect("new_task_proj")
                    .take();
                self.begin_new_project_task(explicit_pid, None, cx);
            }
            BackendMsg::OpenAddBotModal => {
                self.show_add_bot_modal = true;
                self.pending_add_bot_focus = true;
                let snapshot = self.bots_pane.read(cx).picker_snapshot();
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.state.reset();
                    modal.state.set_existing_bots(snapshot);
                    modal.state.import_state.loading_templates = true;
                    cx.notify();
                });
                self.backend.load_bot_templates();
                cx.notify();
            }
            BackendMsg::OpenCreateRoomModal => {
                self.show_add_bot_modal = true;
                self.pending_add_bot_focus = true;
                let snapshot = self.bots_pane.read(cx).picker_snapshot();
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.state.reset();
                    modal.state.set_existing_bots(snapshot);
                    modal.state.open_create_room();
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::CloseAddBotModal => {
                self.show_add_bot_modal = false;
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.state.submitting = false;
                    modal.state.error_message = None;
                    modal.state.import_state.committing = false;
                    modal.state.import_state.error_message = None;
                    cx.notify();
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::OpenBotInstructions {
                bot_id,
                instructions,
            } => {
                let bot_identity = self
                    .bots_pane
                    .read(cx)
                    .bots()
                    .iter()
                    .find(|bot| bot.bot_id == bot_id)
                    .map(|bot| {
                        (
                            bot.slug.clone(),
                            bot.origin_template_id.clone(),
                            bot.name.clone(),
                        )
                    });
                self.show_add_bot_modal = true;
                self.pending_add_bot_focus = true;
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.open_instructions_editor(bot_id, &instructions);
                    if let Some((slug, origin_template_id, name)) = bot_identity {
                        modal.state.set_editing_bot_identity(
                            Some(slug),
                            origin_template_id,
                            Some(&name),
                        );
                    }
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::BotSettingsPatched {
                bot_id,
                patch_gen,
                result,
                subagent_config,
            } => {
                if !self.backend.mark_bot_patch_handled(&bot_id, patch_gen) {
                    return;
                }
                let editing = self.show_add_bot_modal
                    && self.add_bot_modal.read(cx).state.editing_bot_id.as_deref() == Some(&bot_id);
                if editing {
                    match &result {
                        Ok(_) => {
                            self.show_add_bot_modal = false;
                            self.add_bot_modal
                                .update(cx, |modal, _| modal.state.reset());
                            self.schedule_workspace_focus();
                        }
                        Err(message) => {
                            self.add_bot_modal.update(cx, |modal, cx| {
                                modal.state.submitting = false;
                                modal.state.error_message = Some(message.clone());
                                cx.notify();
                            });
                        }
                    }
                }
                self.bots_pane.update(cx, |pane, cx| {
                    pane.finish_bot_settings_patch(&bot_id, result, cx);
                    if let Some(cfg) = subagent_config {
                        pane.set_bot_subagent_config(&bot_id, Some(cfg), cx);
                    }
                });
                cx.notify();
            }
            BackendMsg::BotTemplatesLoaded(result) => {
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.state.import_state.apply_templates_result(result);
                    cx.notify();
                });
            }
            BackendMsg::BotImportPreviewReady(result) => {
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.state.import_state.apply_preview_result(result);
                    cx.notify();
                });
            }
            BackendMsg::BotImportCommitted(result) => match result {
                Ok(bot_id) => {
                    self.show_add_bot_modal = false;
                    self.add_bot_modal.update(cx, |modal, _| {
                        modal.state.reset();
                    });
                    self.active_bot_id = Some(bot_id.clone());
                    self.center_mode = CenterMode::Bots;
                    self.last_workspace_mode = CenterMode::Bots;
                    self.pending_bot_focus = true;
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.select_bot_external(bot_id.clone(), cx);
                    });
                    self.backend.load_bot_scope(bot_id);
                    self.sync_sidebar_selection(cx);
                    cx.notify();
                }
                Err(err) => {
                    self.add_bot_modal.update(cx, |modal, cx| {
                        modal.state.import_state.committing = false;
                        modal.state.import_state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::BotCreated(result) => match result {
                Ok((created, created_at)) => {
                    self.bot_roster_snapshot_at = self.bot_roster_snapshot_at.max(Some(created_at));
                    self.show_add_bot_modal = false;
                    self.add_bot_modal.update(cx, |modal, _| {
                        modal.state.reset();
                    });
                    self.active_bot_id = Some(created.bot_id.clone());
                    self.center_mode = CenterMode::Bots;
                    self.last_workspace_mode = CenterMode::Bots;
                    self.pending_bot_focus = true;
                    let subagent_config = created.subagent_config.clone();
                    let view = BotListItemView::from_summary(*created);
                    let candidate = bot_mention_candidate(&view);
                    self.thread_pane.update(cx, |pane, cx| {
                        pane.upsert_mention_candidate(candidate.clone(), cx);
                    });
                    self.bots_pane.update(cx, |pane, cx| {
                        let bot_id = view.bot_id.clone();
                        pane.upsert_created_bot(view, candidate, cx);
                        pane.set_bot_subagent_config(&bot_id, subagent_config, cx);
                        pane.select_bot_external(bot_id, cx);
                    });
                    self.sync_sidebar_selection(cx);
                    cx.notify();
                }
                Err(err) => {
                    self.add_bot_modal.update(cx, |modal, cx| {
                        modal.state.submitting = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::OpenQaBrowser => {
                let is_non_chat = !matches!(
                    self.center_mode,
                    CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
                );
                self.right_panel.open_qa_browser(is_non_chat);
                self.diff_manual_override = Some(true);
                self.diff_pane
                    .update(cx, |pane, cx| pane.set_tab(InspectorTab::Browser, cx));
                cx.notify();
            }
            BackendMsg::OpenQaBrowserUrl(url) => {
                if !crate::backend::is_allowed_local_browser_url(&url) {
                    return;
                }
                let is_non_chat = !matches!(
                    self.center_mode,
                    CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
                );
                self.right_panel.open_qa_browser(is_non_chat);
                self.diff_manual_override = Some(true);
                self.diff_pane
                    .update(cx, |pane, cx| pane.open_browser_url(url, cx));
                cx.notify();
            }
            BackendMsg::OpenQaMobileDevice {
                platform,
                device_id,
            } => {
                let is_non_chat = !matches!(
                    self.center_mode,
                    CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
                );
                self.right_panel.open_qa_browser(is_non_chat);
                self.diff_manual_override = Some(true);
                self.diff_pane.update(cx, |pane, cx| {
                    pane.open_mobile_device(platform, device_id, cx);
                });
                cx.notify();
            }
            BackendMsg::OpenImagePreview {
                items,
                active_index,
            } => {
                if self.right_panel.open_image_preview(items, active_index) {
                    cx.notify();
                }
            }
            BackendMsg::ImagePreviewPrev => {
                self.right_panel.prev_image();
                cx.notify();
            }
            BackendMsg::ImagePreviewNext => {
                self.right_panel.next_image();
                cx.notify();
            }
            BackendMsg::ImagePreviewSelect(ix) => {
                self.right_panel.select_image(ix);
                cx.notify();
            }
            BackendMsg::CloseImagePreview => {
                self.right_panel.close_image_preview();
                cx.notify();
            }
            BackendMsg::QaBrowserUpdated(id, result) => {
                self.diff_pane
                    .update(cx, |pane, cx| pane.apply_browser_update(id, *result, cx));
            }
            BackendMsg::ToggleDiffPane => {
                let next = self.right_panel.toggle_diff_pane();
                self.diff_manual_override = Some(next);
                if next {
                    self.hydrate_diff_if_needed(cx);
                }
                cx.notify();
            }
            BackendMsg::SessionStarted(result) => match result {
                Ok(StartSessionOutcome::Started { session_id, .. })
                | Ok(StartSessionOutcome::Queued { session_id, .. })
                | Ok(StartSessionOutcome::Joined { session_id }) => {
                    let started_submit = self
                        .pending_start_submit
                        .lock()
                        .expect("pending_start")
                        .take();
                    self.show_new_session_modal = false;
                    self.new_task_draft_mode = false;
                    *self.draft_project_slot.lock().expect("draft_project") = None;
                    *self.draft_model_slot.lock().expect("draft_model") = None;
                    self.new_session_modal.update(cx, |m, _| {
                        m.state.clear_after_submit();
                    });
                    if let Some(sub) = started_submit {
                        if let Some(pid) = sub.project_id.as_deref()
                            && self.projects.iter().any(|p| p.id == pid)
                        {
                            self.active_project_id = Some(pid.to_string());
                            self.sync_self_improvement_project_scope();
                        }
                        if !self.sessions_meta.contains_key(&session_id) {
                            let role = if sub.project_id.is_some() {
                                "pm".to_string()
                            } else {
                                "orchestrator".to_string()
                            };
                            let provider_norm = sub
                                .provider
                                .as_deref()
                                .map(|raw| {
                                    normalize_session_provider_id(&self.provider_registry, raw)
                                })
                                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
                                .unwrap_or_default();
                            if !provider_norm.is_empty() {
                                self.session_providers_slot
                                    .lock()
                                    .expect("session_providers")
                                    .insert(session_id.clone(), provider_norm.clone());
                            }
                            self.session_roles_slot
                                .lock()
                                .expect("session_roles")
                                .insert(session_id.clone(), role.clone());
                            self.sessions_meta.insert(
                                session_id.clone(),
                                SessionModelMeta {
                                    role,
                                    provider: provider_norm,
                                    model: sub.model,
                                    effort: sub.effort,
                                    account_id: sub.account_id,
                                    project_id: sub.project_id,
                                    cwd: String::new(),
                                    branch: None,
                                    worktree_path: None,
                                    status: "starting".to_string(),
                                },
                            );
                        }
                    }
                    self.active_session_id = Some(session_id.clone());
                    *session_slot.lock().expect("sid") = Some(session_id.clone());
                    self.center_mode = if self.active_project_id.is_some() {
                        CenterMode::Project
                    } else {
                        CenterMode::Home
                    };
                    self.last_workspace_mode = self.center_mode;
                    self.project_tab = ProjectTab::Chat;
                    self.load_session_surfaces(&session_id, cx);
                    self.sync_sidebar_projects(cx);
                    self.sync_thread_pending_approvals(cx);
                    self.sync_sidebar_selection(cx);
                    cx.notify();
                }
                Ok(StartSessionOutcome::Skipped) => {
                    *self.pending_start_submit.lock().expect("pending_start") = None;
                    self.show_new_session_modal = false;
                    self.new_session_modal.update(cx, |m, _| {
                        m.state.submitting = false;
                    });
                    cx.notify();
                }
                Ok(StartSessionOutcome::Conflict {
                    existing,
                    conflict_id,
                }) => {
                    *self.pending_start_submit.lock().expect("pending_start") = None;
                    let first = existing.first();
                    let msg = format_conflict_feedback(
                        first
                            .map(|w| w.purpose.as_str())
                            .unwrap_or("Overlapping work"),
                        first.and_then(|w| w.session_id.as_deref()),
                        conflict_id
                            .as_deref()
                            .or_else(|| first.map(|w| w.kind.as_str())),
                    );
                    self.new_session_modal.update(cx, |m, cx| {
                        m.state.submitting = false;
                        m.state.error_message = Some(msg);
                        cx.notify();
                    });
                }
                Err(err) => {
                    *self.pending_start_submit.lock().expect("pending_start") = None;
                    self.new_session_modal.update(cx, |m, cx| {
                        m.state.submitting = false;
                        m.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::DiffLoaded {
                session_id,
                generation,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str())
                    || generation != self.diff_gen.load(Ordering::Relaxed)
                {
                    return;
                }
                match result {
                    Ok(diff) => {
                        let (changed_count, line_count) = self.diff_pane.update(cx, |pane, cx| {
                            pane.apply_result(session_id, diff);
                            let cc = pane.changed_files().len();
                            let lc = pane.line_count;
                            cx.notify();
                            (cc, lc)
                        });
                        self.diff_file_count = changed_count;
                        self.right_panel.set_diff_open(should_show_diff_after_load(
                            self.bench_enabled,
                            self.diff_manual_override,
                            changed_count,
                        ));
                        if !self.diff_loaded_scheduled {
                            self.diff_loaded_scheduled = true;
                            self.pending_diff_loaded = Some((changed_count, line_count));
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        self.diff_pane.update(cx, |pane, cx| {
                            pane.loading = false;
                            pane.error_message = Some(err);
                            cx.notify();
                        });
                    }
                }
            }
            BackendMsg::SessionFilesLoaded {
                session_id,
                generation,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str())
                    || generation != self.files_gen.load(Ordering::Relaxed)
                {
                    return;
                }
                self.diff_pane.update(cx, |pane, cx| {
                    match result {
                        Ok(list) => pane.apply_file_list(list),
                        Err(err) => {
                            pane.files_loading = false;
                            pane.files_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            }
            BackendMsg::SessionFileContentLoaded {
                session_id,
                path,
                generation,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str())
                    || generation != self.file_content_gen.load(Ordering::Relaxed)
                {
                    return;
                }
                self.diff_pane.update(cx, |pane, cx| {
                    match result {
                        Ok(content) => pane.apply_file_content(&path, content),
                        Err(err) => pane.apply_file_error(&path, err),
                    }
                    cx.notify();
                });
            }
            BackendMsg::SessionGitStatusLoaded {
                session_id,
                generation,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str())
                    || generation != self.git_status_gen.load(Ordering::Relaxed)
                {
                    return;
                }
                let changed_count = self.diff_pane.update(cx, |pane, cx| {
                    match result {
                        Ok(status) => pane.apply_git_status(status),
                        Err(err) => pane.git_status_error = Some(err),
                    }
                    let cc = pane.changed_files().len();
                    cx.notify();
                    cc
                });
                self.diff_file_count = changed_count;
                self.right_panel.set_diff_open(should_show_diff_after_load(
                    self.bench_enabled,
                    self.diff_manual_override,
                    changed_count,
                ));
                cx.notify();
            }
            BackendMsg::SelectBot(bot_id) => {
                self.switch_isolated_draft_target(
                    project_home_starters::DraftTargetKey::Bot(bot_id.clone()),
                    cx,
                );
                self.pending_target_suggestion = None;
                self.active_bot_id = Some(bot_id.clone());
                self.center_mode = CenterMode::Bots;
                self.pending_bot_focus = true;
                let prefill_prompt = self
                    .pending_bot_composer_prefill
                    .take_if(|(target_id, _)| target_id == &bot_id)
                    .map(|(_, prompt)| prompt);
                self.bots_pane.update(cx, |pane, cx| {
                    pane.select_bot_external(bot_id.clone(), cx);
                    if let Some(prompt) = prefill_prompt.as_deref() {
                        pane.prefill_bot_composer(&bot_id, prompt, cx);
                    }
                });
                if self.hydration.bots_dirty {
                    self.hydration.bots_dirty = false;
                    self.backend.refresh_bots();
                }
                self.ensure_connections_hydrated(false);
                self.ensure_qa_hydrated(None, None);
                self.backend.load_bot_scope(bot_id);
                self.backend.refresh_computer_status();
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::SelectRoom(room_id) => {
                self.switch_isolated_draft_target(
                    project_home_starters::DraftTargetKey::Room(room_id.clone()),
                    cx,
                );
                self.pending_target_suggestion = None;
                self.center_mode = CenterMode::Bots;
                self.pending_bot_focus = true;
                self.bots_pane.update(cx, |pane, cx| {
                    pane.select_room(Some(room_id.clone()), cx);
                });
                if self.hydration.bots_dirty {
                    self.hydration.bots_dirty = false;
                    self.backend.refresh_bots();
                }
                self.ensure_connections_hydrated(false);
                self.ensure_qa_hydrated(None, None);
                self.backend.load_room(room_id);
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::RoomsLoaded(result) => {
                if let Ok(rooms) = result {
                    self.rooms_snapshot = rooms.clone();
                    let sidebar_rooms: Vec<RoomSidebarItem> =
                        rooms.iter().map(room_summary_to_sidebar_item).collect();
                    self.task_pane.update(cx, |pane, cx| {
                        pane.rooms = sidebar_rooms;
                        cx.notify();
                    });
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_rooms(rooms, cx);
                    });
                    self.sync_sidebar_selection(cx);
                    cx.notify();
                }
            }
            BackendMsg::RoomDetailLoaded(result) | BackendMsg::RoomActionResult(result) => {
                match result {
                    Ok(detail) => {
                        let item = room_summary_to_sidebar_item(&detail.room);
                        self.task_pane.update(cx, |pane, cx| {
                            if let Some(slot) =
                                pane.rooms.iter_mut().find(|r| r.room_id == item.room_id)
                            {
                                *slot = item;
                            } else {
                                pane.rooms.push(item);
                            }
                            cx.notify();
                        });
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.set_room_detail(detail, cx);
                            pane.set_error(None, cx);
                        });
                    }
                    Err(err) => {
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.set_error(Some(err), cx);
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::RoomMessagesPageLoaded {
                room_id,
                before_seq,
                result,
            } => {
                match result {
                    Ok(page) => {
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.apply_room_messages_page(
                                &room_id,
                                before_seq.as_deref(),
                                *page,
                                cx,
                            );
                        });
                    }
                    Err(err) => {
                        let friendly = crate::bots_pane::humanize_history_page_error(&err);
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.set_room_messages_page_load_failed(
                                &room_id,
                                before_seq.as_deref(),
                                cx,
                            );
                            pane.set_error(Some(friendly), cx);
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::RoomCardCommitted {
                card_id,
                fallback_bot_id,
                result,
            } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.mark_room_card_commit_finished(&card_id, cx);
                });
                match result {
                    Ok(committed) => {
                        let committed = *committed;
                        if let Some(detail) = committed.detail {
                            let item = room_summary_to_sidebar_item(&detail.room);
                            self.task_pane.update(cx, |pane, cx| {
                                if let Some(slot) =
                                    pane.rooms.iter_mut().find(|r| r.room_id == item.room_id)
                                {
                                    *slot = item;
                                } else {
                                    pane.rooms.push(item);
                                }
                                cx.notify();
                            });
                            self.bots_pane.update(cx, |pane, cx| {
                                pane.set_room_detail(detail, cx);
                                pane.set_error(None, cx);
                            });
                        }
                        match committed.committed_action.as_deref() {
                            Some("start_coding_new_branch") => {
                                let project_id = committed
                                    .raw
                                    .get("execution")
                                    .and_then(|e| e.get("projectId"))
                                    .and_then(|p| p.as_str())
                                    .or_else(|| {
                                        committed.prefill.as_ref().and_then(|v| {
                                            v.get("projectId").and_then(|p| p.as_str())
                                        })
                                    })
                                    .or_else(|| {
                                        committed.raw.get("projectId").and_then(|p| p.as_str())
                                    })
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                if let Some(af_run_id) = committed
                                    .af_run_id
                                    .as_deref()
                                    .filter(|_| committed.delegated != Some(false))
                                {
                                    let target_pid = resolve_delegated_af_run_project(
                                        project_id.as_deref(),
                                        self.active_project_id.as_deref(),
                                        &self.projects,
                                    );
                                    if let Some(pid) = target_pid {
                                        self.active_project_id = Some(pid.clone());
                                        self.sync_self_improvement_project_scope();
                                        self.center_mode = CenterMode::Project;
                                        self.last_workspace_mode = CenterMode::Project;
                                        self.project_tab = ProjectTab::TasksPr;
                                        self.active_qa_run = Some(af_run_id.to_string());
                                        self.backend.list_af_compositions(generation, pid.clone());
                                        self.ensure_qa_hydrated(
                                            Some(pid),
                                            Some(af_run_id.to_string()),
                                        );
                                        self.action_notice = Some((
                                            format!("af 코딩 실행을 시작했습니다 ({af_run_id})."),
                                            false,
                                        ));
                                    } else {
                                        self.action_notice = Some((
                                            format!(
                                                "af 코딩 실행을 시작했습니다 ({af_run_id}). 프로젝트 목록을 새로고침합니다."
                                            ),
                                            false,
                                        ));
                                    }
                                    self.backend.refresh_af_state();
                                    self.backend.refresh_snapshot();
                                    self.sync_sidebar_projects(cx);
                                    self.sync_sidebar_selection(cx);
                                } else {
                                    let branch_name = committed
                                        .prefill
                                        .as_ref()
                                        .and_then(|v| {
                                            v.get("branchName")
                                                .or_else(|| v.get("branch"))
                                                .and_then(|b| b.as_str())
                                        })
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_string);
                                    let prefill_text = format_start_coding_new_branch_prefill(
                                        committed.prefill.as_ref(),
                                    );
                                    if self.begin_new_project_task(project_id, None, cx) {
                                        if let Some(text) = prefill_text.as_deref() {
                                            self.thread_pane.update(cx, |pane, cx| {
                                                pane.set_composer_prefill(text, cx);
                                            });
                                        }
                                        if let Some(msg) = committed.message {
                                            self.action_notice = Some((msg, false));
                                        } else if let Some(branch) = branch_name {
                                            self.action_notice = Some((
                                                format!(
                                                    "새 브랜치({branch}) 작업 초안을 입력창에 채웠습니다."
                                                ),
                                                false,
                                            ));
                                        }
                                    }
                                }
                            }
                            Some("create_new_project") => {
                                let prefill_path = committed
                                    .prefill
                                    .as_ref()
                                    .and_then(|v| {
                                        v.get("localPath")
                                            .or_else(|| v.get("path"))
                                            .or_else(|| v.get("name"))
                                            .or_else(|| v.get("slug"))
                                            .and_then(|p| p.as_str())
                                    })
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                let summary = committed
                                    .prefill
                                    .as_ref()
                                    .and_then(|v| v.get("summary").and_then(|s| s.as_str()))
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                let starter_prompt = committed
                                    .prefill
                                    .as_ref()
                                    .and_then(|v| v.get("starterPrompt").and_then(|s| s.as_str()))
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                self.pending_new_project_starter = (summary.is_some()
                                    || starter_prompt.is_some())
                                .then(|| PendingProjectStarterPrefill {
                                    summary: summary.clone(),
                                    starter_prompt: starter_prompt.clone(),
                                });
                                self.show_add_project_modal = true;
                                self.pending_add_project_focus = true;
                                let mode = self.theme_mode;
                                self.add_project_modal.update(cx, |m, cx| {
                                    m.theme_mode = mode;
                                    m.reset(cx);
                                    if let Some(path) = prefill_path.as_deref() {
                                        m.state.path_composer.replace_text_in_range(None, path);
                                    }
                                    m.set_room_prefill(summary, starter_prompt, cx);
                                });
                            }
                            Some("continue_with_bot") => {
                                let target_bot = committed
                                    .prefill
                                    .as_ref()
                                    .and_then(|v| v.get("botId").and_then(|b| b.as_str()))
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                                    .or_else(|| {
                                        committed
                                            .committed_ref
                                            .as_deref()
                                            .map(str::trim)
                                            .map(|s| s.strip_prefix("bot:").unwrap_or(s))
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_string)
                                    })
                                    .or(fallback_bot_id);
                                let prompt = committed
                                    .prefill
                                    .as_ref()
                                    .and_then(|v| v.get("prompt").and_then(|p| p.as_str()))
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                if let Some(bot_id) = target_bot {
                                    if let Some(prompt_text) = prompt {
                                        self.pending_bot_composer_prefill =
                                            Some((bot_id.clone(), prompt_text));
                                    }
                                    let _ =
                                        self.backend.ui_tx.try_send(BackendMsg::SelectBot(bot_id));
                                }
                            }
                            _ => {}
                        }
                    }
                    Err(err) => {
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.set_error(Some(err), cx);
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::RoomCreated(result) => {
                match result {
                    Ok(room) => {
                        let room_id = room.room_id.clone();
                        let item = room_summary_to_sidebar_item(&room);
                        self.show_add_bot_modal = false;
                        self.add_bot_modal.update(cx, |modal, cx| {
                            modal.state.submitting = false;
                            modal.state.error_message = None;
                            cx.notify();
                        });
                        self.task_pane.update(cx, |pane, cx| {
                            if let Some(slot) =
                                pane.rooms.iter_mut().find(|r| r.room_id == item.room_id)
                            {
                                *slot = item;
                            } else {
                                pane.rooms.push(item);
                            }
                            cx.notify();
                        });
                        self.center_mode = CenterMode::Bots;
                        self.pending_bot_focus = true;
                        let detail = desk_protocol::RoomDetail {
                            messages: room.messages.clone(),
                            room,
                        };
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.set_room_detail(detail, cx);
                            pane.select_room(Some(room_id.clone()), cx);
                        });
                        self.sync_sidebar_selection(cx);
                    }
                    Err(err) => {
                        self.add_bot_modal.update(cx, |modal, cx| {
                            modal.state.submitting = false;
                            modal.state.error_message = Some(err);
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::RoomArchived(result) => {
                match result {
                    Ok(room_id) => {
                        self.task_pane.update(cx, |pane, cx| {
                            pane.rooms.retain(|r| r.room_id != room_id);
                            cx.notify();
                        });
                        self.bots_pane.update(cx, |pane, cx| {
                            if pane.active_room_id() == Some(room_id.as_str()) {
                                pane.select_room(None, cx);
                            }
                        });
                        self.sync_sidebar_selection(cx);
                    }
                    Err(err) => {
                        self.bots_pane.update(cx, |pane, cx| {
                            pane.set_error(Some(err), cx);
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::RoomProgressEvent(ev) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_room_progress_event(ev, cx);
                });
                cx.notify();
            }
            BackendMsg::RoomMessageEvent {
                room_id,
                chain_id,
                state,
                turn_seq,
                message,
            } => {
                let needs_reload = message.is_none()
                    || self
                        .bots_pane
                        .read(cx)
                        .room_summary_by_id(&room_id)
                        .is_none();
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_room_message_event(
                        room_id.clone(),
                        chain_id,
                        state,
                        turn_seq,
                        message,
                        cx,
                    );
                });
                if let Some(item) = self
                    .bots_pane
                    .read(cx)
                    .room_summary_by_id(&room_id)
                    .map(room_summary_to_sidebar_item)
                {
                    self.task_pane.update(cx, |pane, cx| {
                        if let Some(slot) =
                            pane.rooms.iter_mut().find(|r| r.room_id == item.room_id)
                        {
                            *slot = item;
                        } else {
                            pane.rooms.push(item);
                        }
                        cx.notify();
                    });
                }
                if needs_reload {
                    self.backend.load_room(room_id);
                }
                cx.notify();
            }
            BackendMsg::RoomUpdatedEvent {
                room_id,
                event_type,
                name,
                mode,
                state,
                turn_owner,
                turn_seq,
                hop_count,
                max_hops,
                active_chain_id,
                halt_reason,
                members,
            } => {
                let was_known = self
                    .bots_pane
                    .read(cx)
                    .room_summary_by_id(&room_id)
                    .is_some();
                let should_reload_active = self.bots_pane.read(cx).active_room_id()
                    == Some(room_id.as_str())
                    && matches!(
                        event_type.as_str(),
                        "room.completed"
                            | "room.halted_loop"
                            | "room.halted"
                            | "room.halted_budget"
                            | "room.card_created"
                            | "room.card_settled"
                    );
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_room_updated_event(
                        room_id.clone(),
                        event_type,
                        name,
                        mode,
                        state,
                        turn_owner,
                        turn_seq,
                        hop_count,
                        max_hops,
                        active_chain_id,
                        halt_reason,
                        members,
                        cx,
                    );
                });
                let updated_item = self
                    .bots_pane
                    .read(cx)
                    .room_summary_by_id(&room_id)
                    .map(room_summary_to_sidebar_item);
                self.task_pane.update(cx, |pane, cx| {
                    if let Some(item) = updated_item {
                        if let Some(slot) =
                            pane.rooms.iter_mut().find(|r| r.room_id == item.room_id)
                        {
                            *slot = item;
                        } else {
                            pane.rooms.push(item);
                        }
                    } else {
                        pane.rooms.retain(|r| r.room_id != room_id);
                    }
                    cx.notify();
                });
                self.sync_sidebar_selection(cx);
                if !was_known {
                    self.backend.refresh_rooms(None);
                } else if should_reload_active {
                    self.backend.load_room(room_id);
                }
                cx.notify();
            }
            BackendMsg::BotModelPreferencesLoaded {
                prefs,
                requested_at,
            } => {
                let fresh_prefs: Vec<_> = prefs
                    .into_iter()
                    .filter(|(bot_id, _, _)| {
                        self.backend
                            .should_apply_bot_model_snapshot(bot_id, requested_at)
                    })
                    .collect();
                if fresh_prefs.is_empty() {
                    return;
                }
                self.bots_pane.update(cx, |pane, cx| {
                    pane.seed_bot_model_preferences(fresh_prefs, cx);
                });
                let picker_snapshot = self.bots_pane.read(cx).picker_snapshot();
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.sync_picker_bots(picker_snapshot, cx);
                });
                cx.notify();
            }
            BackendMsg::BotInstructionsSnapshotsLoaded {
                snapshots,
                requested_at,
            } => {
                let fresh_snapshots: Vec<_> = snapshots
                    .into_iter()
                    .filter(|(bot_id, _, _)| {
                        self.backend
                            .should_apply_bot_metadata_snapshot(bot_id, requested_at)
                    })
                    .collect();
                if fresh_snapshots.is_empty() {
                    return;
                }
                let verified_bot_ids: Vec<String> = fresh_snapshots
                    .iter()
                    .map(|(bot_id, _, _)| bot_id.clone())
                    .collect();
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_bot_instructions_snapshots(fresh_snapshots, requested_at, cx);
                });
                self.auto_upgrade_legacy_template_bots(&verified_bot_ids, cx);
                cx.notify();
            }
            BackendMsg::BotsLoaded {
                estop,
                bots,
                requested_at,
            } => {
                if self
                    .bot_roster_snapshot_at
                    .is_some_and(|latest| requested_at < latest)
                {
                    return;
                }
                self.bot_roster_snapshot_at = Some(requested_at);
                let had_bots = self.bots_count > 0 || self.active_bot_id.is_some();
                self.bots_estop = estop;
                self.bots_count = bots.len();
                let next_selected = self
                    .active_bot_id
                    .as_ref()
                    .filter(|id| bots.iter().any(|b| &b.bot_id == *id))
                    .cloned()
                    .or_else(|| {
                        bots.iter()
                            .find(|b| b.is_primary())
                            .map(|b| b.bot_id.clone())
                    })
                    .or_else(|| bots.first().map(|b| b.bot_id.clone()));
                self.active_bot_id = next_selected.clone();
                *self.schedule_default_bot_slot.lock().expect("sched_bot") = next_selected.clone();
                let has_bots = self.bots_count > 0;
                self.schedule_pane.update(cx, |pane, cx| {
                    pane.set_has_bots(has_bots, cx);
                });
                let model_prefs: Vec<_> = bots
                    .iter()
                    .filter(|b| {
                        (b.provider_preference.is_some() || b.provider_binding.is_some())
                            && self
                                .backend
                                .should_apply_bot_model_snapshot(&b.bot_id, requested_at)
                    })
                    .map(|b| {
                        (
                            b.bot_id.clone(),
                            b.provider_preference.clone(),
                            b.provider_binding.clone(),
                        )
                    })
                    .collect();
                let subagent_configs: Vec<_> = bots
                    .iter()
                    .map(|b| (b.bot_id.clone(), b.subagent_config.clone()))
                    .collect();
                let verified_instruction_bot_ids: Vec<String> = bots
                    .iter()
                    .filter(|b| b.instructions_md.is_some())
                    .map(|b| b.bot_id.clone())
                    .collect();
                let incoming_views: Vec<BotListItemView> = bots
                    .into_iter()
                    .map(BotListItemView::from_summary)
                    .collect();
                let existing_views = self.bots_pane.read(cx).bots().to_vec();
                let views = merge_bot_views_preserving_recent_patches(
                    incoming_views,
                    &existing_views,
                    |bot_id| {
                        self.backend
                            .should_apply_bot_metadata_snapshot(bot_id, requested_at)
                    },
                );
                let sidebar_bots = build_bot_sidebar_items(&views, estop);
                self.task_pane.update(cx, |pane, cx| {
                    pane.bots = sidebar_bots;
                    cx.notify();
                });
                self.bot_options = views
                    .iter()
                    .map(|bot| (bot.bot_id.clone(), display_bot_title(bot).to_string()))
                    .collect();
                let mention_candidates: Vec<_> = views.iter().map(bot_mention_candidate).collect();
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_estop(estop, cx);
                    pane.set_bots(views, next_selected, cx);
                    pane.seed_bot_model_preferences(model_prefs, cx);
                    for (bot_id, cfg) in subagent_configs {
                        if self
                            .backend
                            .should_apply_bot_metadata_snapshot(&bot_id, requested_at)
                        {
                            pane.set_bot_subagent_config(&bot_id, cfg, cx);
                        }
                    }
                    pane.set_mention_candidates(mention_candidates.clone(), cx);
                    pane.set_error(None, cx);
                });
                self.thread_pane.update(cx, |pane, cx| {
                    pane.set_mention_candidates(mention_candidates, cx);
                });
                let bot_ids: Vec<&str> =
                    self.bot_options.iter().map(|(id, _)| id.as_str()).collect();
                prune_pending_bot_delete_confirm(&mut self.pending_delete_confirm, &bot_ids);
                let picker_snapshot = self.bots_pane.read(cx).picker_snapshot();
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.sync_picker_bots(picker_snapshot, cx);
                });
                self.sync_safety_gates(cx);
                if had_bots
                    && self.center_mode == CenterMode::Bots
                    && self.bots_count == 0
                    && self.bots_pane.read(cx).active_room_id().is_none()
                {
                    self.center_mode = CenterMode::Home;
                    self.last_workspace_mode = CenterMode::Home;
                    self.activate_home_session(session_slot, cx);
                }
                self.sync_sidebar_selection(cx);
                self.auto_upgrade_legacy_template_bots(&verified_instruction_bot_ids, cx);
                cx.notify();
            }
            BackendMsg::RequestDeleteBot(bot_id) => {
                self.open_bot_delete_confirm(&bot_id, cx);
            }
            BackendMsg::BotDeleted { bot_id, result } => match result {
                Ok(()) => {
                    self.backend.clear_bot_patch_state(&bot_id);
                    let matched_active_bot_id =
                        self.active_bot_id.as_deref() == Some(bot_id.as_str());
                    if matched_active_bot_id {
                        self.active_bot_id = None;
                    }
                    self.bot_options.retain(|(id, _)| id != &bot_id);
                    self.bots_count = self.bot_options.len();
                    let bot_ids: Vec<&str> =
                        self.bot_options.iter().map(|(id, _)| id.as_str()).collect();
                    prune_pending_bot_delete_confirm(&mut self.pending_delete_confirm, &bot_ids);
                    self.task_pane.update(cx, |pane, cx| {
                        pane.bots.retain(|b| b.bot_id != bot_id);
                        cx.notify();
                    });
                    let was_active_bot = self
                        .bots_pane
                        .update(cx, |pane, cx| pane.remove_bot(&bot_id, cx));
                    let remaining_mentions: Vec<_> = self
                        .bots_pane
                        .read(cx)
                        .bots()
                        .iter()
                        .map(bot_mention_candidate)
                        .collect();
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_mention_candidates(remaining_mentions.clone(), cx);
                        pane.set_error(None, cx);
                    });
                    self.thread_pane.update(cx, |pane, cx| {
                        pane.set_mention_candidates(remaining_mentions, cx);
                    });
                    let picker_snapshot = self.bots_pane.read(cx).picker_snapshot();
                    self.add_bot_modal.update(cx, |modal, cx| {
                        modal.sync_picker_bots(picker_snapshot, cx);
                    });
                    let has_bots = self.bots_count > 0;
                    self.schedule_pane.update(cx, |pane, cx| {
                        pane.set_has_bots(has_bots, cx);
                        if self.center_mode == CenterMode::Schedule {
                            pane.reload_current_range(cx);
                        }
                    });
                    if should_leave_bots_mode_after_delete(
                        self.center_mode == CenterMode::Bots,
                        was_active_bot,
                        matched_active_bot_id,
                        self.bots_pane.read(cx).active_room_id(),
                    ) {
                        self.center_mode = CenterMode::Home;
                        self.last_workspace_mode = CenterMode::Home;
                        self.activate_home_session(session_slot, cx);
                    }
                    self.refresh_health_studio_if_open(cx);
                    self.sync_safety_gates(cx);
                    self.sync_sidebar_selection(cx);
                    cx.notify();
                }
                Err(err) => {
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_error(Some(err.clone()), cx);
                    });
                    self.action_notice = Some((err, true));
                    cx.notify();
                }
            },
            BackendMsg::BotScopeLoaded {
                bot_id,
                runs,
                genui_blocks,
                routines,
                integrations,
                automations,
                workflows,
                workflow_runs,
                detail_loaded,
                settings,
                requested_at,
                provider_preference,
                provider_binding,
                subagent_config,
                skills,
                tone_file,
            } => {
                let run_views: Vec<BotRunItemView> =
                    runs.into_iter().map(bot_run_to_view).collect();
                let allow_metadata_snapshot = self
                    .backend
                    .should_apply_bot_metadata_snapshot(&bot_id, requested_at);
                let allow_model_snapshot = self
                    .backend
                    .should_apply_bot_model_snapshot(&bot_id, requested_at);
                let has_verified_settings =
                    allow_metadata_snapshot && detail_loaded && settings.is_some();
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_runs(&bot_id, run_views, cx);
                    if allow_metadata_snapshot {
                        if let Some(settings) = settings {
                            pane.set_bot_settings(&bot_id, requested_at, settings, cx);
                        }
                        if detail_loaded {
                            pane.set_bot_subagent_config(&bot_id, subagent_config, cx);
                            pane.set_bot_tone_file(&bot_id, tone_file, cx);
                        }
                    }
                    pane.set_genui_blocks(&bot_id, genui_blocks, cx);
                    pane.set_routines(&bot_id, routines, cx);
                    pane.set_bot_integrations_and_automations(
                        &bot_id,
                        integrations,
                        automations,
                        cx,
                    );
                    pane.set_bot_skills(&bot_id, skills, cx);
                    pane.set_workflows(&bot_id, workflows, workflow_runs, cx);
                    if allow_model_snapshot {
                        pane.set_bot_model_preference(
                            &bot_id,
                            detail_loaded,
                            provider_preference,
                            provider_binding,
                            cx,
                        );
                    }
                });
                if has_verified_settings {
                    self.auto_upgrade_legacy_template_bots(&[bot_id], cx);
                }
                cx.notify();
            }
            BackendMsg::BotSkillsLoaded { bot_id, skills } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_bot_skills(&bot_id, skills, cx);
                });
                cx.notify();
            }
            BackendMsg::BotToneLoaded { bot_id, tone_file } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_bot_tone_file(&bot_id, tone_file, cx);
                });
                cx.notify();
            }
            BackendMsg::BotModelPatchFailed { bot_id, message } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.rollback_bot_model_patch(&bot_id, cx);
                    pane.set_error(Some(message), cx);
                });
            }
            BackendMsg::SessionModelPatched {
                connection: _,
                session_id,
                patch_gen,
                provider,
                model,
                effort,
                account_id,
                idle,
            } => {
                let patch = ConfirmedSessionModelPatch {
                    session_id: &session_id,
                    patch_gen,
                    provider: &provider,
                    model,
                    effort,
                    account_id,
                };
                let matched = {
                    let mut pending_guard = self
                        .pending_session_model_patches
                        .lock()
                        .expect("pending_model_patches");
                    let mut providers_guard = self
                        .session_providers_slot
                        .lock()
                        .expect("session_providers");
                    apply_session_model_patch_confirmed(
                        &self.provider_registry,
                        &mut pending_guard,
                        &mut self.sessions_meta,
                        &mut providers_guard,
                        patch.clone(),
                    )
                };
                if let Some(meta) = self.sessions_meta.get(&session_id) {
                    self.session_model_context_slot
                        .lock()
                        .expect("session_model_context")
                        .insert(
                            session_id.clone(),
                            SessionModelContext {
                                provider: meta.provider.clone(),
                                model: meta.model.clone(),
                                effort: meta.effort.clone(),
                                account_id: meta.account_id.clone(),
                            },
                        );
                }
                let switched = self.resolve_limit_switch_patch(&patch, matched, idle, cx);
                if matched && !switched {
                    let is_orchestrator = self
                        .session_roles_slot
                        .lock()
                        .expect("session_roles")
                        .get(&session_id)
                        .is_some_and(|role| role == "orchestrator");
                    if is_orchestrator {
                        let norm_provider =
                            normalize_session_provider_id(&self.provider_registry, &provider);
                        if !norm_provider.is_empty() {
                            self.backend.update_role_provider_defaults(
                                "orchestrator",
                                norm_provider,
                                patch.model,
                                patch.effort,
                            );
                        }
                    }
                }
                if self.active_session_id.as_deref() == Some(session_id.as_str()) {
                    self.sync_thread_model_picker(cx);
                }
            }
            BackendMsg::SessionModelPatchFailed {
                connection: _,
                session_id,
                patch_gen,
                message,
            } => {
                let matched = {
                    let mut pending_guard = self
                        .pending_session_model_patches
                        .lock()
                        .expect("pending_model_patches");
                    let mut providers_guard = self
                        .session_providers_slot
                        .lock()
                        .expect("session_providers");
                    apply_session_model_patch_failed(
                        &self.provider_registry,
                        &mut pending_guard,
                        &self.sessions_meta,
                        &mut providers_guard,
                        &session_id,
                        patch_gen,
                    )
                };
                let is_limit_switch =
                    self.fail_limit_switch_patch(&session_id, patch_gen, &message, cx);
                if matched && self.active_session_id.as_deref() == Some(session_id.as_str()) {
                    self.sync_thread_model_picker(cx);
                    if !is_limit_switch {
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.error_message = Some(message);
                            cx.notify();
                        });
                    }
                }
            }
            BackendMsg::OpenRoutineModal { bot_id, routine } => {
                let workflows = self.bots_pane.read(cx).workflows_for_bot(&bot_id);
                let host_mode = self.surface_state.host_mode.mode;
                let estop_active = self.bots_pane.read(cx).estop_active();
                self.show_routine_modal = true;
                self.pending_routine_focus = true;
                self.routine_modal.update(cx, |modal, cx| {
                    modal.state.reset_for_bot(
                        bot_id,
                        routine.as_ref(),
                        workflows,
                        host_mode,
                        estop_active,
                    );
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::CloseRoutineModal => {
                self.show_routine_modal = false;
                self.routine_modal.update(cx, |modal, cx| {
                    modal.state.submitting = false;
                    modal.state.error_message = None;
                    cx.notify();
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::RoutineSaved(res) => match res {
                Ok(_) => {
                    self.show_routine_modal = false;
                    self.routine_modal.update(cx, |modal, cx| {
                        modal.state.submitting = false;
                        modal.state.error_message = None;
                        cx.notify();
                    });
                    if self.center_mode == CenterMode::Schedule {
                        self.schedule_pane.update(cx, |pane, cx| {
                            pane.reload_current_range(cx);
                        });
                    }
                    self.schedule_workspace_focus();
                    cx.notify();
                }
                Err(err) => {
                    self.routine_modal.update(cx, |modal, cx| {
                        modal.state.submitting = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::RoutineDryRunResult(res) => {
                self.bots_pane.update(cx, |pane, cx| match res {
                    Ok(summary) => {
                        pane.set_error(None, cx);
                        pane.set_routine_dry_run_notice(Some(summary), cx);
                    }
                    Err(err) => pane.set_error(Some(err), cx),
                });
                cx.notify();
            }
            BackendMsg::OpenWorkflowModal { bot_id, workflow } => {
                let host_mode = self.surface_state.host_mode.mode;
                let estop_active = self.bots_pane.read(cx).estop_active();
                let caps = self.capabilities.clone();
                self.show_workflow_modal = true;
                self.pending_workflow_focus = true;
                self.workflow_modal.update(cx, |modal, cx| {
                    modal.state.set_capabilities(caps);
                    modal
                        .state
                        .reset_for_bot(bot_id, workflow.as_ref(), host_mode, estop_active);
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::CloseWorkflowModal => {
                self.show_workflow_modal = false;
                self.workflow_modal.update(cx, |modal, cx| {
                    modal.state.submitting = false;
                    modal.state.error_message = None;
                    cx.notify();
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::OpenAfWorkflowModal {
                project_id,
                select_id,
            } => {
                let project_name = self
                    .projects
                    .iter()
                    .find(|p| p.id == project_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| project_id.clone());
                let project_default = self.project_defaults.get(&project_id).cloned();
                let cached = self.af_compositions_by_project.get(&project_id).cloned();
                let picker_providers = self.enabled_picker_providers();
                let af_wf_defaults = self.af_workflow_defaults.clone();
                let caps = self.capabilities.clone();
                let parallel_review_available = self.backend.open_af_review_status(
                    caps.as_ref(),
                    generation,
                    project_id.clone(),
                );
                self.show_af_workflow_modal = true;
                self.pending_af_workflow_focus = true;
                self.af_workflow_modal.update(cx, |modal, cx| {
                    modal.state.set_capabilities(caps);
                    modal
                        .state
                        .reset_for_project(generation, project_id.clone(), project_name);
                    modal.state.default_provider =
                        project_default.as_ref().and_then(|d| d.provider.clone());
                    modal.state.default_model =
                        project_default.as_ref().and_then(|d| d.model.clone());
                    modal.state.set_picker_providers(picker_providers);
                    modal.state.sync_workflow_defaults(af_wf_defaults);
                    modal.state.selected_id = select_id;
                    if let Some(list) = cached
                        && modal.state.selected_id.as_ref().is_none_or(|id| {
                            list.customs
                                .iter()
                                .chain(&list.builtins)
                                .any(|item| &item.id == id)
                        })
                    {
                        modal.state.apply_list_response(list);
                        modal.state.loading = true;
                    }
                    modal.state.review.loading = parallel_review_available;
                    cx.notify();
                });
                self.backend.list_af_compositions(generation, project_id);
                if self
                    .picker_providers
                    .iter()
                    .any(|p| p.discovery_status.as_deref() == Some("pending"))
                {
                    self.backend.schedule_pending_model_poll();
                }
                cx.notify();
            }
            BackendMsg::CloseAfWorkflowModal => {
                self.show_af_workflow_modal = false;
                self.af_workflow_modal.update(cx, |modal, cx| {
                    modal.state.busy = false;
                    cx.notify();
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::AfCompositionsLoaded {
                connection,
                request,
                project_id,
                result,
            } => {
                if !self
                    .backend
                    .finish_composition_list(connection, &project_id, request)
                {
                    return;
                }
                match result {
                    Ok(list) => {
                        let list_val = *list;
                        self.af_compositions_by_project
                            .insert(project_id.clone(), list_val.clone());
                        self.af_workflow_modal.update(cx, |modal, cx| {
                            if self.show_af_workflow_modal && modal.state.project_id == project_id {
                                modal.state.apply_list_response(list_val.clone());
                                cx.notify();
                            }
                        });
                        self.af_start_modal.update(cx, |modal, cx| {
                            if self.show_af_start_modal && modal.state.project_id == project_id {
                                modal.state.apply_compositions(list_val);
                                cx.notify();
                            }
                        });
                    }
                    Err(err) => {
                        self.af_workflow_modal.update(cx, |modal, cx| {
                            if self.show_af_workflow_modal && modal.state.project_id == project_id {
                                modal.state.loading = false;
                                modal.state.error_notice_ko = Some(
                                    "작업 흐름 목록을 불러오지 못했습니다. 새로고침해 주세요."
                                        .to_string(),
                                );
                                modal.state.raw_diagnostic_detail = Some(err.clone());
                                cx.notify();
                            }
                        });
                        self.af_start_modal.update(cx, |modal, cx| {
                            if self.show_af_start_modal && modal.state.project_id == project_id {
                                modal.state.loading_compositions = false;
                                cx.notify();
                            }
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::AfCompositionChecked(res) => {
                self.af_workflow_modal.update(cx, |modal, cx| {
                    modal.state.apply_check_result(res.map(|b| *b));
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::AfCompositionSaved {
                save,
                project_id,
                result,
                default_error,
            } => {
                if matches!(
                    result.as_deref(),
                    Ok(desk_protocol::AfSaveCompositionOutcome::Saved(_))
                ) {
                    self.af_compositions_by_project.remove(&project_id);
                    if default_error.is_none()
                        && let Some(saved_default) = save.model_default.clone()
                    {
                        let norm_key = af_workflow_codec::normalize_workflow_default_key(&save.id);
                        if !norm_key.is_empty() {
                            if saved_default.is_empty() {
                                self.af_workflow_defaults.remove(&norm_key);
                            } else {
                                self.af_workflow_defaults.insert(norm_key, saved_default);
                            }
                            let synced = self.af_workflow_defaults.clone();
                            self.af_start_modal.update(cx, |modal, cx| {
                                modal.state.sync_workflow_defaults(synced);
                                cx.notify();
                            });
                        }
                    }
                }
                let connection = save.connection;
                if self.show_af_workflow_modal
                    && self.af_workflow_modal.update(cx, |modal, cx| {
                        let refresh = modal.state.apply_save_result(
                            &project_id,
                            save,
                            result.map(|b| *b),
                            default_error,
                        );
                        cx.notify();
                        refresh
                    })
                {
                    self.backend.list_af_compositions(connection, project_id);
                }
                cx.notify();
            }
            BackendMsg::AfWorkflowModelDefaultsPatched {
                connection,
                keys,
                default,
                apply_all,
                result,
            } => {
                match result {
                    Ok(()) => {
                        if connection == generation {
                            for raw_key in &keys {
                                let norm_key =
                                    af_workflow_codec::normalize_workflow_default_key(raw_key);
                                if norm_key.is_empty() {
                                    continue;
                                }
                                if let Some(val) = default.clone().filter(|d| !d.is_empty()) {
                                    self.af_workflow_defaults.insert(norm_key, val);
                                } else {
                                    self.af_workflow_defaults.remove(&norm_key);
                                }
                            }
                            let synced_start = self.af_workflow_defaults.clone();
                            self.af_start_modal.update(cx, |modal, cx| {
                                modal.state.sync_workflow_defaults(synced_start);
                                cx.notify();
                            });
                        }
                        let synced_wf = self.af_workflow_defaults.clone();
                        let notice = if apply_all {
                            if default.is_some() {
                                "모든 작업 흐름에 기본 모델을 적용했습니다.".to_string()
                            } else {
                                "모든 작업 흐름의 기본 모델을 초기화했습니다.".to_string()
                            }
                        } else if default.is_some() {
                            "이 흐름의 기본 모델을 저장했습니다.".to_string()
                        } else {
                            "이 흐름의 기본 모델을 초기화했습니다.".to_string()
                        };
                        self.af_workflow_modal.update(cx, |modal, cx| {
                            if modal.state.connection == connection {
                                modal
                                    .state
                                    .apply_model_default_save_confirmed(synced_wf, notice);
                                cx.notify();
                            }
                        });
                    }
                    Err(err) => {
                        let synced_wf = self.af_workflow_defaults.clone();
                        self.af_workflow_modal.update(cx, |modal, cx| {
                            if modal.state.connection == connection {
                                modal.state.apply_model_default_save_error(synced_wf, err);
                                cx.notify();
                            }
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::AfCompositionDeleted { project_id, result } => {
                let deleted_ok = result.is_ok();
                self.af_workflow_modal.update(cx, |modal, cx| {
                    modal.state.apply_delete_result(result);
                    cx.notify();
                });
                if deleted_ok {
                    self.backend.list_af_compositions(generation, project_id);
                }
                cx.notify();
            }
            BackendMsg::AfReviewStatusLoaded {
                project_id, result, ..
            } => {
                if let Ok(status) = &result {
                    let st = (**status).clone();
                    self.af_start_modal.update(cx, |modal, cx| {
                        if modal.state.project_id == project_id {
                            modal.state.review_status = Some(st);
                            cx.notify();
                        }
                    });
                }
                self.af_workflow_modal.update(cx, |modal, cx| {
                    if modal.state.project_id == project_id {
                        modal.state.review.apply_status_result(result.map(|b| *b));
                        cx.notify();
                    }
                });
                cx.notify();
            }
            BackendMsg::AfReviewConfigSaved {
                project_id, result, ..
            }
            | BackendMsg::AfReviewFloorSaved {
                project_id, result, ..
            } => {
                if let Ok(mut_res) = &result {
                    let st = mut_res.status.clone();
                    self.af_start_modal.update(cx, |modal, cx| {
                        if modal.state.project_id == project_id {
                            modal.state.review_status = Some(st);
                            cx.notify();
                        }
                    });
                }
                self.af_workflow_modal.update(cx, |modal, cx| {
                    if modal.state.project_id == project_id {
                        modal.state.review.apply_mutation_result(result.map(|b| *b));
                        cx.notify();
                    }
                });
                cx.notify();
            }
            BackendMsg::OpenAfStartModal { project_id } => {
                if !self.surface_state.can_start_work() {
                    self.server_error = Some(if !self.surface_state.connection.connected {
                        "연결이 끊겨 새 작업을 시작할 수 없습니다.".to_string()
                    } else {
                        "재개 대기 또는 격리 모드에서는 새 작업을 시작할 수 없습니다. 먼저 재개해 주세요."
                            .to_string()
                    });
                    cx.notify();
                    return;
                }
                let project_name = self
                    .projects
                    .iter()
                    .find(|p| p.id == project_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| project_id.clone());
                let default_provider = self
                    .project_defaults
                    .get(&project_id)
                    .and_then(|d| d.provider.clone())
                    .filter(|p| {
                        self.provider_registry
                            .resolve(p)
                            .is_some_and(|d| d.enabled && d.capabilities.af_coding_delegation)
                    })
                    .or_else(|| {
                        self.provider_registry
                            .descriptors()
                            .iter()
                            .find(|d| d.enabled && d.capabilities.af_coding_delegation)
                            .map(|d| d.id.clone())
                    })
                    .unwrap_or_default();
                let cached = self.af_compositions_by_project.get(&project_id).cloned();
                let af_wf_defaults = self.af_workflow_defaults.clone();
                let af_registry = self.provider_registry.clone();
                let caps = self.capabilities.clone();
                self.backend
                    .open_af_review_status(caps.as_ref(), generation, project_id.clone());
                self.show_af_start_modal = true;
                self.pending_af_start_focus = true;
                self.pending_af_start_open_tasks_pr
                    .store(false, Ordering::Release);
                self.af_start_modal.update(cx, |modal, cx| {
                    modal.state.set_capabilities(caps);
                    modal.state.set_registry(af_registry);
                    modal.state.reset_for_project(
                        project_id.clone(),
                        project_name,
                        default_provider,
                    );
                    modal.state.sync_workflow_defaults(af_wf_defaults);
                    if let Some(list) = cached {
                        modal.state.apply_compositions(list);
                    }
                    cx.notify();
                });
                self.backend.list_af_compositions(generation, project_id);
                if self
                    .picker_providers
                    .iter()
                    .any(|p| p.discovery_status.as_deref() == Some("pending"))
                {
                    self.backend.schedule_pending_model_poll();
                }
                cx.notify();
            }
            BackendMsg::CloseAfStartModal => {
                self.show_af_start_modal = false;
                let open_tasks_pr = self
                    .pending_af_start_open_tasks_pr
                    .swap(false, Ordering::AcqRel);
                let modal_project_id = self.af_start_modal.update(cx, |modal, cx| {
                    modal.state.submitting = false;
                    cx.notify();
                    modal.state.project_id.clone()
                });
                let modal_project_exists = !modal_project_id.trim().is_empty()
                    && self.projects.iter().any(|p| p.id == modal_project_id);
                let next_nav = resolve_af_start_close_navigation(
                    open_tasks_pr,
                    &modal_project_id,
                    modal_project_exists,
                    self.center_mode,
                    self.last_workspace_mode,
                    self.project_tab,
                    self.active_project_id.as_deref(),
                );
                let project_changed = self.active_project_id != next_nav.active_project_id;
                self.center_mode = next_nav.center_mode;
                self.last_workspace_mode = next_nav.last_workspace_mode;
                self.project_tab = next_nav.project_tab;
                self.active_project_id = next_nav.active_project_id;
                if project_changed {
                    self.sync_self_improvement_project_scope();
                    self.sync_sidebar_selection(cx);
                }
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::AfRunStarted(res) => {
                let mut should_close = false;
                self.af_start_modal.update(cx, |modal, cx| {
                    should_close = modal.state.apply_start_result(res);
                    cx.notify();
                });
                if should_close {
                    self.show_af_start_modal = false;
                    self.pending_af_start_open_tasks_pr
                        .store(false, Ordering::Release);
                    self.project_tab = ProjectTab::TasksPr;
                    self.action_notice = Some(("새 작업을 시작했습니다.".to_string(), false));
                    self.schedule_workspace_focus();
                }
                cx.notify();
            }
            BackendMsg::AfKitInstalled { project_id, result } => {
                match result {
                    Ok(()) => {
                        self.action_notice =
                            Some(("프로젝트 엔진을 업데이트했습니다.".to_string(), false));
                        self.af_start_modal.update(cx, |modal, cx| {
                            if modal.state.project_id == project_id {
                                modal.state.refusal_banner = None;
                                cx.notify();
                            }
                        });
                        self.af_workflow_modal.update(cx, |modal, cx| {
                            if modal.state.project_id == project_id {
                                modal.state.status_notice_ko =
                                    Some("프로젝트 엔진을 업데이트했습니다.".to_string());
                                cx.notify();
                            }
                        });
                        self.backend.list_af_compositions(generation, project_id);
                    }
                    Err(err) => {
                        self.action_notice =
                            Some(("프로젝트 엔진을 업데이트하지 못했습니다.".to_string(), true));
                        self.af_workflow_modal.update(cx, |modal, cx| {
                            if modal.state.project_id == project_id {
                                modal.state.error_notice_ko = Some(
                                    "프로젝트 엔진을 업데이트하지 못했습니다. 아래 문제 해결 정보를 확인해 주세요."
                                        .to_string(),
                                );
                                modal.state.raw_diagnostic_detail = Some(err.clone());
                                cx.notify();
                            }
                        });
                    }
                }
                cx.notify();
            }
            BackendMsg::WorkflowSaved(res) => match res {
                Ok(_) => {
                    self.show_workflow_modal = false;
                    self.workflow_modal.update(cx, |modal, cx| {
                        modal.state.submitting = false;
                        modal.state.error_message = None;
                        cx.notify();
                    });
                    self.schedule_workspace_focus();
                    cx.notify();
                }
                Err(err) => {
                    self.workflow_modal.update(cx, |modal, cx| {
                        modal.state.submitting = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::WorkflowDryRunResult(res) => {
                self.bots_pane.update(cx, |pane, cx| match res {
                    Ok(dry) => {
                        pane.set_error(None, cx);
                        pane.set_workflow_dry_run_notice(Some(dry), cx);
                    }
                    Err(err) => pane.set_error(Some(err), cx),
                });
                cx.notify();
            }
            BackendMsg::WorkflowStepsLoaded {
                select_in_ui,
                result,
            } => {
                self.bots_pane.update(cx, |pane, cx| match result {
                    Ok(trace) => {
                        pane.set_error(None, cx);
                        pane.set_workflow_run_trace(trace, select_in_ui, cx);
                    }
                    Err(err) => {
                        if select_in_ui {
                            pane.set_error(Some(err), cx);
                        }
                    }
                });
                let picker_snapshot = self.bots_pane.read(cx).picker_snapshot();
                self.add_bot_modal.update(cx, |modal, cx| {
                    modal.sync_picker_bots(picker_snapshot, cx);
                });
                cx.notify();
            }
            BackendMsg::BotChatDelta {
                bot_id,
                conversation_id,
                message_id,
                seq,
                delta,
            } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_chat_delta(
                        &bot_id,
                        conversation_id.as_deref(),
                        &message_id,
                        seq,
                        &delta,
                        cx,
                    );
                });
                cx.notify();
            }
            BackendMsg::BotChatDone {
                bot_id,
                conversation_id,
                message_id,
                content,
            } => {
                let matched = self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_chat_done(
                        &bot_id,
                        conversation_id.as_deref(),
                        &message_id,
                        &content,
                        cx,
                    )
                });
                if matched {
                    self.backend.refresh_bot_scope(bot_id);
                }
                cx.notify();
            }
            BackendMsg::BotChatProgress {
                bot_id,
                conversation_id,
                progress,
            } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_chat_progress(&bot_id, conversation_id.as_deref(), progress, cx);
                });
            }
            BackendMsg::BotChatChanged {
                bot_id,
                conversation_id,
                progress,
            } => {
                let (active_conv, request_gen, should_refresh, conv_mismatched) =
                    self.bots_pane.update(cx, |pane, cx| {
                        if let Some(progress) = progress {
                            pane.apply_chat_progress(
                                &bot_id,
                                conversation_id.as_deref(),
                                progress,
                                cx,
                            );
                        }
                        let active_conv = pane.active_conversation_id(&bot_id).map(str::to_string);
                        let request_gen = pane.current_request_generation(&bot_id);
                        let event_conv = conversation_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let should_refresh = match (active_conv.as_deref(), event_conv) {
                            (Some(active), Some(ev)) => active == ev,
                            (None, Some(_)) => true,
                            (_, None) => false,
                        };
                        let conv_mismatched = matches!(
                            (active_conv.as_deref(), event_conv),
                            (Some(active), Some(ev)) if active != ev
                        );
                        (active_conv, request_gen, should_refresh, conv_mismatched)
                    });
                if should_refresh {
                    if SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                        self.center_mode,
                        self.active_bot_id.as_deref(),
                        &bot_id,
                    ) {
                        self.backend
                            .refresh_bot_messages(bot_id, active_conv, Some(request_gen));
                    } else {
                        self.hydration.bots_dirty = true;
                    }
                } else if conv_mismatched {
                    if self.center_mode == CenterMode::Bots {
                        self.backend.refresh_bots();
                        if SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                            self.center_mode,
                            self.active_bot_id.as_deref(),
                            &bot_id,
                        ) {
                            self.backend.refresh_bot_scope(bot_id);
                        }
                    } else {
                        self.hydration.bots_dirty = true;
                    }
                }
            }
            BackendMsg::BotGenUiBlockChanged(bot_id) | BackendMsg::BotScopeChanged(bot_id) => {
                if SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                    self.center_mode,
                    self.active_bot_id.as_deref(),
                    &bot_id,
                ) {
                    self.backend.refresh_bot_scope(bot_id);
                } else {
                    self.hydration.bots_dirty = true;
                }
            }
            BackendMsg::BotMessagesLoaded {
                bot_id,
                requested_conversation_id,
                request_generation,
                messages,
                requested_at,
            } => {
                let messages = messages.into_iter().map(bot_chat_msg_to_view).collect();
                let bound_conv = self.bots_pane.update(cx, |pane, cx| {
                    pane.set_messages(
                        &bot_id,
                        requested_at,
                        requested_conversation_id,
                        request_generation,
                        messages,
                        cx,
                    );
                    pane.active_conversation_id(&bot_id).map(str::to_string)
                });
                if bound_conv.is_some() {
                    self.backend.set_bot_conversation_id(&bot_id, bound_conv);
                }
            }
            BackendMsg::BotMessagesPageLoaded {
                bot_id,
                requested_conversation_id,
                request_generation,
                before_seq,
                requested_at,
                result,
            } => match result {
                Ok(page) => {
                    let response_conversation_id = page.conversation_id;
                    let has_more = page.has_more;
                    let next_before_seq = page.next_before_seq;
                    let messages: Vec<BotChatMessageView> = page
                        .messages
                        .into_iter()
                        .map(bot_chat_msg_to_view)
                        .collect();
                    let bound_conv = self.bots_pane.update(cx, |pane, cx| {
                        pane.apply_bot_messages_page(
                            &bot_id,
                            crate::bots_pane::BotMessagesPageUpdate {
                                requested_at,
                                request_generation,
                                requested_conversation_id,
                                response_conversation_id,
                                before_seq,
                                messages,
                                has_more,
                                next_before_seq,
                            },
                            cx,
                        );
                        pane.active_conversation_id(&bot_id).map(str::to_string)
                    });
                    if bound_conv.is_some() {
                        self.backend.set_bot_conversation_id(&bot_id, bound_conv);
                    }
                }
                Err(err) => {
                    let friendly = crate::bots_pane::humanize_history_page_error(&err);
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_bot_messages_page_load_failed(&bot_id, before_seq.as_deref(), cx);
                        pane.set_error(Some(friendly), cx);
                    });
                }
            },
            BackendMsg::ToolOutputBlobLoaded { blob_id, result } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_tool_output_blob_result(blob_id, result.map(|blob| *blob), cx);
                });
                cx.notify();
            }
            BackendMsg::BotBrowserCapabilities {
                bot_id,
                capabilities,
            } => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_browser_capabilities(&bot_id, &capabilities, cx);
                });
                cx.notify();
            }
            BackendMsg::BotBrowserStep(ev) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_browser_step(ev, cx);
                });
                cx.notify();
            }
            BackendMsg::BotBrowserScreenshot { event, png_bytes } => {
                let keep_png = if SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                    self.center_mode,
                    self.active_bot_id.as_deref(),
                    &event.bot_id,
                ) {
                    png_bytes
                } else {
                    None
                };
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_browser_screenshot(event, keep_png, cx);
                });
                cx.notify();
            }
            BackendMsg::BotBrowserWall(ev) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_browser_wall(ev, cx);
                });
                cx.notify();
            }
            BackendMsg::BotsBusy(busy) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_busy(busy, cx);
                });
                self.inbox_pane.update(cx, |pane, cx| {
                    pane.bot_action_busy = busy;
                    cx.notify();
                });
            }
            BackendMsg::BotsError(error) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_error(error.clone(), cx);
                });
                self.inbox_pane.update(cx, |pane, cx| {
                    pane.bot_action_error = error;
                    cx.notify();
                });
            }
            BackendMsg::BotsActionResult(result) => {
                let succeeded = result.is_ok();
                let err_msg = result.err();
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_busy(false, cx);
                    if err_msg.is_some() {
                        pane.rollback_failed_inline_a2ui(cx);
                    }
                    pane.set_error(err_msg.clone(), cx);
                });
                self.inbox_pane.update(cx, |pane, cx| {
                    pane.bot_action_busy = false;
                    pane.bot_action_error = err_msg.clone();
                    cx.notify();
                });
                if !succeeded {
                    self.backend.refresh_bot_approvals();
                }
                if self.center_mode == CenterMode::Schedule {
                    if succeeded {
                        self.schedule_pane.update(cx, |pane, cx| {
                            pane.reload_current_range(cx);
                        });
                    } else if let Some(msg) = err_msg {
                        self.schedule_pane.update(cx, |pane, cx| {
                            pane.set_error(Some(msg), cx);
                        });
                    }
                }
            }
            BackendMsg::OpenMcpMarketplaceInstall { entry, existing } => {
                let bot_opts = self.bot_options.clone();
                let mcp_registry = self.provider_registry.clone();
                self.show_mcp_install_modal = true;
                self.pending_mcp_install_focus = true;
                self.mcp_install_modal.update(cx, |modal, cx| {
                    modal.state.set_registry(mcp_registry);
                    modal.state.open(*entry, existing.map(|e| *e), bot_opts);
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::CloseMcpMarketplaceInstall => {
                self.show_mcp_install_modal = false;
                self.mcp_install_modal.update(cx, |modal, cx| {
                    modal.state.reset();
                    cx.notify();
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::McpMarketplaceLoaded(result) => match result {
                Ok((catalog, installs)) => {
                    self.mcp_marketplace_pane.update(cx, |pane, cx| {
                        pane.loading = false;
                        pane.catalog = Some(catalog);
                        pane.installs = installs;
                        pane.error_message = None;
                        cx.notify();
                    });
                }
                Err(err) => {
                    self.mcp_marketplace_pane.update(cx, |pane, cx| {
                        pane.loading = false;
                        pane.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::McpMarketplacePreviewLoaded(result) => match result {
                Ok(preview) => {
                    self.mcp_install_modal.update(cx, |modal, cx| {
                        modal.state.submitting_preview = false;
                        modal.state.preview = Some(*preview);
                        modal.state.step = McpInstallStep::Confirm;
                        modal.state.confirmed_by_owner = false;
                        modal.state.error_message = None;
                        cx.notify();
                    });
                }
                Err(err) => {
                    self.mcp_install_modal.update(cx, |modal, cx| {
                        modal.state.submitting_preview = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::McpMarketplacePreviewTestLoaded(result) => match result {
                Ok(res) => {
                    self.mcp_install_modal.update(cx, |modal, cx| {
                        modal.state.testing_connection = false;
                        modal.state.preview_test_result = Some(*res);
                        cx.notify();
                    });
                }
                Err(err) => {
                    self.mcp_install_modal.update(cx, |modal, cx| {
                        modal.state.testing_connection = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::McpMarketplaceInstalled(result) => match result {
                Ok(installed) => {
                    self.show_mcp_install_modal = false;
                    self.mcp_install_modal.update(cx, |modal, cx| {
                        modal.state.reset();
                        cx.notify();
                    });
                    self.mcp_marketplace_pane.update(cx, |pane, cx| {
                        pane.status_message =
                            Some(format!("{} 설치가 완료되었습니다.", installed.title_ko));
                        pane.error_message = None;
                        cx.notify();
                    });
                    self.backend.refresh_mcp_marketplace();
                    self.backend.refresh_mcp_preview(
                        self.active_project_id.clone(),
                        self.active_bot_id.clone(),
                    );
                    if self.center_mode == CenterMode::AgentConfig {
                        self.agent_config_pane.update(cx, |pane, cx| {
                            pane.reload_all(cx);
                        });
                    }
                    cx.notify();
                }
                Err(err) => {
                    self.mcp_install_modal.update(cx, |modal, cx| {
                        modal.state.installing = false;
                        modal.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::McpMarketplaceActionResult { message, installs } => {
                let succeeded = installs.is_ok();
                self.mcp_marketplace_pane.update(cx, |pane, cx| {
                    pane.busy_install_id = None;
                    pane.status_message = message;
                    match installs {
                        Ok(list) => {
                            pane.installs = list;
                            pane.error_message = None;
                        }
                        Err(err) => {
                            pane.error_message = Some(err);
                        }
                    }
                    cx.notify();
                });
                if succeeded {
                    self.backend.refresh_mcp_preview(
                        self.active_project_id.clone(),
                        self.active_bot_id.clone(),
                    );
                    if self.center_mode == CenterMode::AgentConfig {
                        self.agent_config_pane.update(cx, |pane, cx| {
                            pane.reload_all(cx);
                        });
                    }
                }
            }
            BackendMsg::ProviderAccountsLoaded(_, _, res) => match res {
                Ok(list) => {
                    *self
                        .provider_accounts_slot
                        .lock()
                        .expect("provider_accounts") = list.accounts.clone();
                    self.provider_accounts_state.host_kind = list.host_kind;
                    self.provider_accounts_state.is_b_off = list.is_b_off;
                    self.provider_accounts_state.accounts = list.accounts.clone();
                    if let Some(probed_account_id) = self.pending_account_reauth_recheck.take() {
                        apply_probed_account_recovery(
                            &mut self.provider_accounts_state,
                            &mut self.pending_auth_expired_sessions,
                            &list.accounts,
                            &probed_account_id,
                        );
                    }
                    self.reports_pane
                        .update(cx, |pane, cx| pane.set_quota_accounts(&list.accounts, cx));
                    self.new_session_modal.update(cx, |modal, _| {
                        modal.state.sync_accounts(list.accounts.clone());
                    });
                    self.add_bot_modal.update(cx, |modal, _| {
                        modal.state.sync_accounts(list.accounts);
                    });
                    self.sync_picker_auth_needed(cx);
                    cx.notify();
                }
                Err(err) => {
                    self.provider_accounts_state.error_message = Some(err);
                    cx.notify();
                }
            },
            BackendMsg::UsageLimitsLoaded(_, _, res) => {
                self.provider_accounts_state.windows =
                    res.map(|limits| limits.windows).unwrap_or_default();
                cx.notify();
            }
            BackendMsg::UsageRefreshFinished(_, _, result) => {
                self.refreshing_usage = false;
                self.backend.refresh_provider_accounts();
                self.backend.refresh_usage_limits();
                if let Err(err) = result {
                    self.provider_accounts_state.error_message = Some(err);
                }
                if self.center_mode == CenterMode::Reports {
                    self.backend.load_usage_server_limits();
                }
                cx.notify();
            }
            BackendMsg::FactorySettingsLoaded {
                connection,
                request,
                result: res,
            } => {
                if !self.backend.accepts_factory_settings(connection, request) {
                    return;
                }
                self.factory_settings_busy = false;
                match res {
                    Ok(settings) => {
                        self.factory_settings = Some(settings);
                        self.factory_settings_error = None;
                    }
                    Err(err) => {
                        self.factory_settings = None;
                        self.factory_settings_error = Some(err);
                    }
                }
                cx.notify();
            }
            BackendMsg::SelfImprovementSettingsLoaded {
                connection,
                request,
                result: res,
            } => {
                if !self
                    .backend
                    .accepts_self_improvement_settings(connection, request)
                {
                    return;
                }
                self.self_improvement_settings_busy = false;
                match res {
                    Ok(settings) => {
                        self.self_improvement_settings = Some(settings);
                        self.self_improvement_settings_error = None;
                        self.sync_self_improvement_project_scope();
                    }
                    Err(err) => {
                        self.self_improvement_settings = None;
                        self.self_improvement_project_state = None;
                        self.self_improvement_settings_error = Some(err);
                    }
                }
                cx.notify();
            }
            BackendMsg::SelfImprovementProjectLoaded {
                connection,
                request,
                project_id,
                result: res,
            } => {
                if !self
                    .backend
                    .accepts_self_improvement_project(connection, request)
                {
                    return;
                }
                if self.active_project_id.as_deref() != Some(project_id.as_str()) {
                    return;
                }
                match res {
                    Ok(state) if state.project_id == project_id => {
                        self.self_improvement_project_state = Some(state);
                        self.self_improvement_settings_error = None;
                    }
                    Ok(_) => {
                        self.self_improvement_project_state = None;
                    }
                    Err(err) => {
                        self.self_improvement_settings_error = Some(err);
                    }
                }
                cx.notify();
            }
            BackendMsg::SelfImprovementDraftExported {
                connection,
                request,
                project_id,
                result: res,
            } => {
                if !self
                    .backend
                    .accepts_self_improvement_export(connection, request)
                {
                    return;
                }
                if self.active_project_id.as_deref() != Some(project_id.as_str()) {
                    return;
                }
                match res {
                    Ok(exported) => {
                        let clip = if !exported.markdown.trim().is_empty() {
                            exported.markdown
                        } else {
                            exported.suggested_human_command.unwrap_or_default()
                        };
                        if !clip.is_empty() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(clip));
                            self.action_notice =
                                Some(("개선 초안을 클립보드에 복사했습니다.".to_string(), false));
                        }
                    }
                    Err(err) => {
                        self.self_improvement_settings_error = Some(err);
                    }
                }
                cx.notify();
            }
            BackendMsg::ProviderFailoverToast(_, event) => {
                self.failover_toast = Some(FailoverToastState::from_event(event, now_epoch_ms()));
                self.backend.refresh_provider_accounts();
                self.backend.refresh_usage_limits();
                cx.notify();
            }
            BackendMsg::ProviderLimitReached(connection, notice) => {
                self.open_limit_switch(connection, notice, cx)
            }
            BackendMsg::ProviderAccountCreated(_, res) => match res {
                Ok(()) => {
                    self.show_add_account_modal = false;
                    let host_kind = self.provider_accounts_state.host_kind;
                    self.add_account_modal.update(cx, |m, _| {
                        m.state.reset(host_kind);
                    });
                    self.backend.refresh_provider_accounts();
                    self.backend.refresh_usage_limits();
                    if self.center_mode == CenterMode::Reports {
                        self.backend.load_usage_server_limits();
                    }
                    cx.notify();
                }
                Err(err) => {
                    self.add_account_modal.update(cx, |m, cx| {
                        m.state.submitting = false;
                        m.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::ProviderAccountProbeStarted(_, request, account_id) => {
                if !self.backend.latest_account_action(request) {
                    return;
                }
                self.provider_accounts_state.probing_account_id = Some(account_id);
                self.provider_account_probe_request = Some(request);
                self.provider_accounts_state.error_message = None;
                cx.notify();
            }
            BackendMsg::ProviderAccountActionResult(connection, request, res) => {
                let is_latest = self.backend.latest_account_action(request);
                let recheck_account = probe_recovery_recheck_account(
                    self.provider_account_probe_request,
                    self.provider_accounts_state.probing_account_id.as_deref(),
                    request,
                    is_latest,
                    res.is_ok(),
                );
                if res.is_ok() {
                    if let Some(account_id) = recheck_account {
                        self.pending_account_reauth_recheck = Some(account_id);
                        self.backend.fetch_setup_status(connection, true);
                    }
                    self.backend.refresh_provider_accounts();
                    if self.center_mode == CenterMode::Reports {
                        self.backend.load_usage_server_limits();
                    }
                    self.backend.refresh_usage_limits();
                }
                if !is_latest {
                    return;
                }
                self.provider_accounts_state.probing_account_id = None;
                self.provider_account_probe_request = None;
                self.provider_accounts_state.error_message = res.err();
                cx.notify();
            }
            BackendMsg::ProviderCliUpdateLoaded {
                provider_id,
                result,
                clear_error,
                ..
            } => {
                self.provider_accounts_state.apply_cli_update_loaded(
                    provider_id,
                    result,
                    clear_error,
                );
                cx.notify();
            }
            BackendMsg::ProviderCliReinstallStarted { root, .. } => {
                self.provider_accounts_state.cli_reinstalling_root = Some(root);
                cx.notify();
            }
            BackendMsg::ProviderCliReinstallResult {
                provider_id,
                root,
                result,
                ..
            } => {
                if self
                    .provider_accounts_state
                    .cli_reinstalling_root
                    .as_deref()
                    == Some(root.as_str())
                {
                    self.provider_accounts_state.cli_reinstalling_root = None;
                }
                if let Err(err) = result {
                    self.provider_accounts_state
                        .cli_update_errors
                        .insert(provider_id, err);
                }
                cx.notify();
            }
            BackendMsg::AccountLoginCommandLoaded(_, _, res) => match res {
                Ok(cmd) => {
                    self.provider_accounts_state.login_command = Some(cmd);
                    self.provider_accounts_state.login_command_notice = None;
                    self.provider_accounts_state.error_message = None;
                    cx.notify();
                }
                Err(err) => {
                    self.provider_accounts_state.login_command = None;
                    self.provider_accounts_state.login_command_notice = None;
                    self.provider_accounts_state.error_message = Some(err);
                    cx.notify();
                }
            },
            BackendMsg::DismissAccountLoginCommand(_, _) => {
                self.provider_accounts_state.login_command = None;
                self.provider_accounts_state.login_command_notice = None;
                cx.notify();
            }
            BackendMsg::CopyProviderLoginCommand(command) => {
                cx.write_to_clipboard(ClipboardItem::new_string(command));
                self.provider_accounts_state.login_command_notice =
                    Some("격리 프로필 로그인 명령을 클립보드에 복사했습니다.".to_string());
                cx.notify();
            }
            BackendMsg::OpenProviderLoginCommandInTerminal(cmd) => {
                match plan_provider_login_terminal_action(self.connection_mode.is_remote(), &cmd) {
                    ProviderLoginTerminalAction::CopyOnlyWithNotice {
                        clipboard_command,
                        notice,
                    } => {
                        cx.write_to_clipboard(ClipboardItem::new_string(clipboard_command));
                        self.provider_accounts_state.error_message = None;
                        self.provider_accounts_state.login_command_notice = Some(notice);
                    }
                    ProviderLoginTerminalAction::LaunchLocalTerminal { command, env, cwd } => {
                        match open_command_in_external_terminal(&command, &env, cwd.as_deref()) {
                            Ok(()) => {
                                self.provider_accounts_state.error_message = None;
                                self.provider_accounts_state.login_command_notice = Some(
                                    "터미널에서 로그인 명령을 열었습니다. 로그인을 마친 뒤 '다시 확인'을 눌러 주세요."
                                        .to_string(),
                                );
                            }
                            Err(err) => {
                                let full =
                                    crate::provider_accounts_view::format_isolated_login_command(
                                        &cmd,
                                    );
                                cx.write_to_clipboard(ClipboardItem::new_string(full));
                                self.provider_accounts_state.login_command_notice = Some(format!(
                                    "{err} 명령을 클립보드에 복사했습니다. 터미널에 붙여 넣어 실행해 주세요."
                                ));
                            }
                        }
                    }
                }
                cx.notify();
            }
            BackendMsg::OpenSetupView => {
                self.center_mode = CenterMode::Setup;
                self.setup_state.loading = true;
                self.setup_state.error_message = None;
                self.setup_state.notice_message = None;
                self.backend.fetch_setup_status(generation, true);
                self.sync_sidebar_selection(cx);
                cx.notify();
            }
            BackendMsg::OpenProviderConnect(provider_id) => {
                self.show_new_session_modal = false;
                let (needs_login, reauth_account_id) = self.provider_reauth_info(&provider_id);
                if needs_login && let Some(acct_id) = reauth_account_id {
                    self.navigate_to_settings(Some(crate::settings_pane::SettingsTab::General), cx);
                    let view_gen = self.quota_connection_generation.load(Ordering::Acquire);
                    self.backend.fetch_account_login_command(view_gen, acct_id);
                } else {
                    let setup_unready = provider_id.trim().is_empty()
                        || self.setup_unready_for_provider(&provider_id);
                    if setup_unready {
                        self.center_mode = CenterMode::Setup;
                        self.setup_state.loading = true;
                        self.setup_state.error_message = None;
                        self.setup_state.notice_message = None;
                        self.backend.fetch_setup_status(generation, true);
                        self.sync_sidebar_selection(cx);
                    } else {
                        self.navigate_to_settings(
                            Some(crate::settings_pane::SettingsTab::General),
                            cx,
                        );
                    }
                }
                cx.notify();
            }
            BackendMsg::SetupStatusLoaded(_, _, res) => {
                self.setup_state.loading = false;
                match res {
                    Ok(status) => {
                        let user_navigated_away = !matches!(
                            self.center_mode,
                            CenterMode::Home | CenterMode::WorkspaceEmpty
                        );
                        let should_enter = should_auto_enter_setup(
                            &status,
                            &self.provider_registry,
                            self.setup_state.settings_setup_completed,
                            self.setup_state.auto_entry_evaluated,
                            user_navigated_away,
                        );
                        self.setup_state.auto_entry_evaluated = true;
                        clear_recovered_provider_auth_expiry(
                            &mut self.provider_accounts_state,
                            &mut self.pending_auth_expired_sessions,
                            &status,
                        );
                        self.setup_state.status = Some(status);
                        self.setup_state.error_message = None;
                        if should_enter {
                            self.center_mode = CenterMode::Setup;
                            self.sync_sidebar_selection(cx);
                        }
                        self.sync_picker_auth_needed(cx);
                    }
                    Err(err) => {
                        self.setup_state.auto_entry_evaluated = true;
                        self.setup_state.error_message = Some(err);
                    }
                }
                cx.notify();
            }
            BackendMsg::SetupCompleted(_, res) => {
                if apply_setup_completed(
                    &mut self.setup_state,
                    &mut self.center_mode,
                    &mut self.last_workspace_mode,
                    &mut self.pending_thread_focus,
                    res,
                ) {
                    self.sync_sidebar_selection(cx);
                }
                cx.notify();
            }
            BackendMsg::SetupLoginCommandLoaded {
                tool,
                fallback_command,
                result,
                ..
            } => {
                if self.setup_state.opening_terminal_tool.as_deref() == Some(tool.as_str()) {
                    self.setup_state.opening_terminal_tool = None;
                }
                let cmd_line = match result {
                    Ok(resp) => resp.full_command_line(),
                    Err(_) => fallback_command,
                };
                let empty_env = std::collections::BTreeMap::new();
                match open_command_in_external_terminal(&cmd_line, &empty_env, None) {
                    Ok(()) => {
                        self.setup_state.error_message = None;
                        self.setup_state.notice_message = Some(format!(
                            "터미널에서 `{cmd_line}` 명령을 열었습니다. 로그인을 마친 뒤 '다시 확인'을 눌러 주세요."
                        ));
                    }
                    Err(err) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd_line.clone()));
                        self.setup_state.error_message = Some(format!(
                            "{err} 명령을 클립보드에 복사했습니다. 터미널에 붙여 넣어 실행해 주세요: {cmd_line}"
                        ));
                    }
                }
                cx.notify();
            }
            BackendMsg::SetupUiAction(action) => {
                match action {
                    SetupAction::Refresh => {
                        self.setup_state.loading = true;
                        self.setup_state.error_message = None;
                        self.setup_state.notice_message = None;
                        self.backend.fetch_setup_status(generation, true);
                    }
                    SetupAction::CopyCommand { command, .. } => {
                        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                        self.setup_state.error_message = None;
                        self.setup_state.notice_message =
                            Some(format!("명령을 클립보드에 복사했습니다: {command}"));
                    }
                    SetupAction::OpenInTerminal {
                        tool_id,
                        fallback_command,
                        use_login_api,
                    } => {
                        self.setup_state.error_message = None;
                        if use_login_api {
                            self.setup_state.opening_terminal_tool = Some(tool_id.clone());
                            self.backend.fetch_setup_login_command(
                                generation,
                                tool_id,
                                fallback_command,
                            );
                        } else {
                            let empty_env = std::collections::BTreeMap::new();
                            match open_command_in_external_terminal(
                                &fallback_command,
                                &empty_env,
                                None,
                            ) {
                                Ok(()) => {
                                    self.setup_state.notice_message = Some(format!(
                                        "터미널에서 `{fallback_command}` 명령을 열었습니다. 완료 후 '다시 확인'을 눌러 주세요."
                                    ));
                                }
                                Err(err) => {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        fallback_command.clone(),
                                    ));
                                    self.setup_state.error_message = Some(format!(
                                        "{err} 명령을 클립보드에 복사했습니다. 터미널에 붙여 넣어 실행해 주세요: {fallback_command}"
                                    ));
                                }
                            }
                        }
                    }
                    SetupAction::ToggleDetails(tool_id) => {
                        self.setup_state.toggle_details(&tool_id);
                    }
                    SetupAction::Complete | SetupAction::Skip => {
                        if !self.setup_state.completing {
                            begin_setup_completion(&mut self.setup_state);
                            self.backend.complete_setup(generation);
                        }
                    }
                }
                cx.notify();
            }
            BackendMsg::OpenAddAccountModal(connection) => {
                self.add_account_modal = Self::new_account_modal(&self.backend, connection, cx);
                let host_kind = self.provider_accounts_state.host_kind;
                let account_registry = self.provider_registry.clone();
                self.show_add_account_modal = true;
                self.pending_add_account_focus = true;
                self.add_account_modal.update(cx, |m, cx| {
                    m.state.set_registry(account_registry);
                    m.state.reset(host_kind);
                    m.theme_mode = self.theme_mode;
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::CloseAddAccountModal(_) => {
                self.show_add_account_modal = false;
                let host_kind = self.provider_accounts_state.host_kind;
                let account_registry = self.provider_registry.clone();
                self.add_account_modal.update(cx, |m, cx| {
                    m.state.set_registry(account_registry);
                    m.state.reset(host_kind);
                    cx.notify();
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::OpenAddProjectModal => {
                self.pending_new_project_starter = None;
                self.show_add_project_modal = true;
                self.pending_add_project_focus = true;
                let mode = self.theme_mode;
                self.add_project_modal.update(cx, |m, cx| {
                    m.theme_mode = mode;
                    m.reset(cx);
                });
                cx.notify();
            }
            BackendMsg::CloseAddProjectModal => {
                self.pending_new_project_starter = None;
                self.show_add_project_modal = false;
                self.add_project_modal.update(cx, |m, cx| {
                    m.set_busy(false, cx);
                    m.set_error(None, cx);
                });
                self.schedule_workspace_focus();
                cx.notify();
            }
            BackendMsg::AddProjectResult(res) => match res {
                Ok(maybe_pid) => {
                    let starter_prefill = self.pending_new_project_starter.take().and_then(|s| {
                        format_create_new_project_starter_prefill(
                            s.summary.as_deref(),
                            s.starter_prompt.as_deref(),
                        )
                    });
                    self.show_add_project_modal = false;
                    self.add_project_modal.update(cx, |m, cx| {
                        m.set_busy(false, cx);
                        m.reset(cx);
                    });
                    if let Some(pid) = maybe_pid {
                        if let Some(prefill_text) = starter_prefill {
                            self.pending_project_draft_prefill = Some((pid.clone(), prefill_text));
                        }
                        let _ = self.backend.ui_tx.try_send(BackendMsg::SelectProject(pid));
                    } else {
                        self.sync_sidebar_selection(cx);
                        cx.notify();
                    }
                }
                Err(err) => {
                    self.add_project_modal.update(cx, |m, cx| {
                        m.set_busy(false, cx);
                        m.set_error(Some(err), cx);
                    });
                }
            },
            BackendMsg::DiscardProjectDraft(project_id) => {
                if self.new_task_draft_mode
                    && self.active_draft_project_id().as_deref() == Some(project_id.as_str())
                {
                    self.new_task_draft_mode = false;
                    *self.draft_project_slot.lock().expect("draft_project") = None;
                    *self.draft_model_slot.lock().expect("draft_model") = None;
                    if let Some(next_sid) =
                        next_session_for_project(&self.projects, &project_id, None)
                    {
                        self.active_session_id = Some(next_sid.clone());
                        *session_slot.lock().expect("sid") = Some(next_sid.clone());
                        self.load_session_surfaces(&next_sid, cx);
                        self.sync_sidebar_projects(cx);
                        self.sync_thread_pending_approvals(cx);
                        self.sync_sidebar_selection(cx);
                    } else if resolve_empty_project_session_fallback(
                        self.center_mode,
                        self.active_project_id.as_deref(),
                        Some(project_id.as_str()),
                    ) == EmptyProjectSessionFallback::EnterWorkspaceEmpty
                    {
                        self.enter_workspace_empty(session_slot, cx);
                    } else {
                        self.clear_active_session_surfaces(session_slot, cx);
                        self.sync_sidebar_projects(cx);
                        self.sync_thread_pending_approvals(cx);
                        self.sync_sidebar_selection(cx);
                    }
                    cx.notify();
                }
            }
            BackendMsg::RequestArchiveSession {
                project_id,
                session_id,
            } => {
                self.open_task_delete_confirm(&project_id, &session_id, cx);
            }
            BackendMsg::SessionArchived {
                project_id,
                session_id,
                result,
            } => {
                let rollback = self.pending_archiving_session_snapshots.remove(&session_id);
                let needs_rollback = finish_session_archive(
                    &mut self.pending_archiving_session_ids,
                    &session_id,
                    result.is_ok(),
                );
                match result {
                    Ok(()) => {
                        for project in &mut self.projects {
                            if project.id == project_id {
                                project.tasks.retain(|t| {
                                    t.session_id.as_deref() != Some(session_id.as_str())
                                });
                                if project.primary_session_id.as_deref()
                                    == Some(session_id.as_str())
                                {
                                    project.primary_session_id =
                                        project.tasks.iter().find_map(|t| t.session_id.clone());
                                }
                            }
                        }
                        let remaining_session = next_session_for_project(
                            &self.projects,
                            &project_id,
                            Some(&session_id),
                        );
                        self.finish_local_session_removal(
                            &project_id,
                            &session_id,
                            remaining_session,
                            session_slot,
                            cx,
                        );
                        cx.notify();
                    }
                    Err(err) => {
                        self.action_notice = Some((err, true));
                        if needs_rollback {
                            if let Some(prev) = rollback
                                && prev.should_restore_workspace(
                                    self.center_mode,
                                    self.active_project_id.as_deref(),
                                    self.active_session_id.as_deref(),
                                )
                            {
                                self.center_mode = prev.prev_center_mode;
                                self.last_workspace_mode = prev.prev_last_workspace_mode;
                                self.active_project_id = prev.prev_active_project_id;
                                self.sync_self_improvement_project_scope();
                                self.right_panel.set_diff_open(prev.prev_diff_open);
                                if prev.prev_active_session_id.as_deref()
                                    == Some(session_id.as_str())
                                {
                                    self.active_session_id = Some(session_id.clone());
                                    *session_slot.lock().expect("sid") = Some(session_id.clone());
                                    self.load_session_surfaces(&session_id, cx);
                                }
                            }
                            self.backend.refresh_snapshot();
                        }
                        cx.notify();
                    }
                }
            }
            BackendMsg::RequestRemoveProject(project_id) => {
                self.open_project_delete_confirm(&project_id, cx);
            }
            BackendMsg::ProjectRemoved { project_id, result } => {
                let was_pending_remove =
                    self.pending_removing_project_id.as_deref() == Some(project_id.as_str());
                if was_pending_remove {
                    self.pending_removing_project_id = None;
                }
                match result {
                    Ok(()) => {
                        if self
                            .project_delete_blocker
                            .as_ref()
                            .is_some_and(|b| b.project_id == project_id)
                        {
                            self.project_delete_blocker = None;
                        }
                        let active_draft_pid = self.active_draft_project_id();
                        let enter_empty = should_enter_workspace_empty_on_project_remove(
                            self.center_mode,
                            &project_id,
                            self.active_project_id.as_deref(),
                            active_draft_pid.as_deref(),
                            was_pending_remove,
                        );
                        let matched_active_project =
                            self.active_project_id.as_deref() == Some(project_id.as_str());
                        let matched_draft_project =
                            active_draft_pid.as_deref() == Some(project_id.as_str());
                        let active_session_in_project =
                            self.active_session_id.as_deref().is_some_and(|sid| {
                                self.projects.iter().any(|p| {
                                    p.id == project_id
                                        && (p.primary_session_id.as_deref() == Some(sid)
                                            || p.tasks
                                                .iter()
                                                .any(|t| t.session_id.as_deref() == Some(sid)))
                                })
                            });
                        self.projects.retain(|p| p.id != project_id);
                        self.af_compositions_by_project.remove(&project_id);
                        self.project_defaults.remove(&project_id);
                        prune_pending_delete_confirm(
                            &mut self.pending_delete_confirm,
                            &self.projects,
                        );
                        self.task_pane.update(cx, |pane, _| {
                            pane.collapsed_projects.remove(&project_id);
                            pane.expanded_overflow_projects.remove(&project_id);
                            pane.sessions
                                .retain(|s| s.project_id.as_deref() != Some(project_id.as_str()));
                        });
                        if enter_empty {
                            self.enter_workspace_empty(session_slot, cx);
                        } else {
                            if matched_active_project {
                                self.active_project_id = None;
                                self.sync_self_improvement_project_scope();
                                if self.last_workspace_mode == CenterMode::Project {
                                    self.last_workspace_mode = CenterMode::WorkspaceEmpty;
                                }
                            }
                            if matched_draft_project {
                                self.new_task_draft_mode = false;
                                *self.draft_project_slot.lock().expect("draft_project") = None;
                                *self.draft_model_slot.lock().expect("draft_model") = None;
                            }
                            if active_session_in_project {
                                self.clear_active_session_surfaces(session_slot, cx);
                            }
                            self.sync_sidebar_projects(cx);
                            self.sync_thread_pending_approvals(cx);
                            self.sync_sidebar_selection(cx);
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        if let Some(blocker) = self.project_delete_blocker.as_mut()
                            && blocker.project_id == project_id
                        {
                            blocker.retrying = false;
                        }
                        self.action_notice = Some((err, true));
                        cx.notify();
                    }
                }
            }
            BackendMsg::ProjectRemoveBlocked {
                project_id,
                is_af_managed,
                blocker,
            } => {
                if self.pending_removing_project_id.as_deref() == Some(project_id.as_str()) {
                    self.pending_removing_project_id = None;
                }
                let project_name = self
                    .projects
                    .iter()
                    .find(|p| p.id == project_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| project_id.clone());
                self.project_delete_blocker = Some(ProjectDeleteBlockerBannerState {
                    project_id,
                    project_name,
                    is_af_managed,
                    blocker,
                    retrying: false,
                    timer: HoverPausableTimer::new(now_epoch_ms(), 12_000),
                });
                cx.notify();
            }
            BackendMsg::OpenSettingsFromToast => {
                self.failover_toast = None;
                self.navigate_to_settings(Some(SettingsTab::Models), cx);
            }
            BackendMsg::DismissFailoverToast => {
                self.failover_toast = None;
                cx.notify();
            }
            BackendMsg::SettingsDocumentLoaded {
                connection,
                from_patch,
                result,
            } => match result {
                Ok(doc) => {
                    self.settings_document_connection
                        .store(connection, Ordering::Release);
                    self.setup_state.settings_setup_completed = doc.is_setup_completed();
                    let response_style = doc.response_style.clone();
                    self.settings_pane.update(cx, |p, cx| {
                        p.apply_settings_document(*doc, from_patch, cx);
                    });
                    self.agent_config_pane.update(cx, |p, cx| {
                        p.set_response_style(response_style, cx);
                    });
                }
                Err(err) => {
                    self.settings_pane.update(cx, |p, cx| {
                        p.apply_settings_error(err, from_patch, cx);
                    });
                }
            },
            BackendMsg::ProjectSettingsPatched(res) => {
                self.settings_pane.update(cx, |p, cx| match res {
                    Ok(proj) => p.apply_project_patch_result(proj, cx),
                    Err(err) => {
                        p.notice = Some((err, true));
                        cx.notify();
                    }
                });
            }
            BackendMsg::SecretsLoaded(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(list) => p.secrets = list,
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::SecretActionDone(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(msg) => p.notice = Some((msg, false)),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::KillSwitchUpdated { request, response } => {
                if request.connection == generation {
                    self.factory_stop
                        .update(cx, |control, cx| control.apply(request, response, cx));
                    cx.notify();
                }
            }
            BackendMsg::AfStateLoaded(res) => {
                if let Ok(af) = &res {
                    let desk_projects: Vec<(String, String)> = self
                        .projects
                        .iter()
                        .map(|p| {
                            let path = self
                                .project_paths
                                .get(&p.id)
                                .map(|pb| pb.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            (p.id.clone(), path)
                        })
                        .collect();
                    self.af_attach_blocked_by_task =
                        build_af_attach_blocked_by_task(af, &desk_projects);
                    cx.notify();
                }
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(state) => p.af_state = Some(state),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::ComputerStatusLoaded(res) => {
                if let Ok(status) = &res {
                    self.bots_pane.update(cx, |pane, cx| {
                        pane.set_computer_status(status, cx);
                    });
                }
                self.settings_pane.update(cx, |p, cx| {
                    p.apply_computer_status(res, cx);
                });
            }
            BackendMsg::ComputerPermissionsActionDone(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    p.apply_computer_action_result(res, cx);
                });
            }
            BackendMsg::BotComputerActionDone(result) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.finish_computer_action(result.err(), cx);
                });
            }
            BackendMsg::BotComputerStreamUpdate(session) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.apply_computer_session_update(session, cx);
                });
            }
            BackendMsg::UpdatesStatusLoaded(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(status) => p.updates = Some(status),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::UpdateNotesLoaded(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(notes) => p.update_notes = Some(notes),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::UpdateActionDone(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(msg) => p.notice = Some((msg, false)),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::ImageEnginesLoaded(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(engines) => p.image_engines = Some(engines),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::ImageTestDone(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    p.image_test_busy = false;
                    match res {
                        Ok(test_res) => p.image_test_result = Some(test_res),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::VoiceLocalLoaded(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    if let Ok(local) = res {
                        p.local_voice = Some(local);
                        cx.notify();
                    }
                });
            }
            BackendMsg::VoicesLoaded(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    if let Ok(voices) = res {
                        p.voices = Some(voices);
                        cx.notify();
                    }
                });
            }
            BackendMsg::GitHubConnectionLoaded(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(gh) => p.github_connection = Some(gh),
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::NetworkSettingsUpdated(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(net) => {
                            p.network_status = Some(net);
                            p.notice = Some(("네트워크 설정이 저장되었습니다.".to_string(), false));
                        }
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::NetworkPasswordUpdated(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(pw_res) => {
                            if let Some(net) = p.network_status.as_mut()
                                && let Some(hp) = pw_res.has_password
                            {
                                net.has_password = hp;
                            }
                            p.notice =
                                Some(("네트워크 비밀번호가 저장되었습니다.".to_string(), false));
                        }
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::ProviderModelsRefreshed(res) => {
                self.settings_pane.update(cx, |p, cx| {
                    match res {
                        Ok(info) => {
                            p.notice = Some((
                                format!("{} 모델 목록 새로고침 완료 ({})", info.id, info.status),
                                info.status == "failed",
                            ));
                        }
                        Err(err) => p.notice = Some((err, true)),
                    }
                    cx.notify();
                });
            }
            BackendMsg::CloseGlobalSearchModal => {
                self.show_global_search_modal = false;
                self.pending_global_search_focus = false;
                self.global_search_modal
                    .update(cx, |modal, _| modal.close_search());
                if self.search_return_focus.is_none() {
                    self.schedule_workspace_focus();
                }
                cx.notify();
            }
            BackendMsg::TranscriptSearchLoaded {
                request_gen,
                append,
                result,
            } => {
                self.global_search_modal.update(cx, |modal, cx| {
                    modal.apply_search_result(request_gen, append, result, cx);
                });
            }
            BackendMsg::UsageReportLoaded {
                request_gen,
                project_id,
                from,
                to,
                result,
            } => {
                if let Ok(report) = &result {
                    let today = format_ymd(local_today_civil());
                    if should_update_status_bar_today_usage(
                        project_id.as_deref(),
                        from.as_deref(),
                        to.as_deref(),
                        report,
                        &today,
                    ) {
                        self.status_bar_today_usage = Some((today, report.totals.clone()));
                    }
                }
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_report_result(request_gen, result, cx);
                });
            }
            BackendMsg::UsageBreakdownLoaded {
                request_gen,
                result,
            } => {
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_breakdown_result(request_gen, result, cx);
                });
            }
            BackendMsg::UsageServerLimitsLoaded(_, _, result) => {
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_limits_result(result, cx);
                });
            }
            BackendMsg::UsageBudgetsLoaded(result) => {
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_budgets_result(result, cx);
                });
            }
            BackendMsg::UsageSettingsLoaded { saved, result } => {
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_settings_result(result, saved, cx);
                });
            }
            BackendMsg::UsageSessionLoaded {
                session_id,
                request_gen,
                from,
                to,
                result,
            } => {
                if should_update_status_bar_session_usage(from.as_deref(), to.as_deref())
                    && let Ok(summary) = &result
                {
                    self.status_bar_session_usage_cache
                        .insert(session_id.clone(), summary.clone());
                    self.sync_thread_context_tokens(cx);
                }
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_session_usage_result(
                        &session_id,
                        request_gen,
                        from.as_deref(),
                        to.as_deref(),
                        result,
                        cx,
                    );
                });
            }
            BackendMsg::UsageProjectLoaded(result) => {
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_project_usage_result(result, cx);
                });
            }
            BackendMsg::UsageCsvExported(result) => {
                self.reports_pane.update(cx, |pane, cx| {
                    pane.apply_csv_export_result(result, cx);
                });
            }
            BackendMsg::StatusBarSessionUsageLoaded { session_id, result } => {
                if let Ok(summary) = result {
                    self.status_bar_session_usage_cache
                        .insert(session_id, summary);
                    self.sync_thread_context_tokens(cx);
                    cx.notify();
                }
            }
            BackendMsg::StatusBarTodayUsageLoaded { date_ymd, result } => {
                if let Ok(report) = result {
                    self.status_bar_today_usage = Some((date_ymd, report.totals));
                    cx.notify();
                }
            }
            BackendMsg::ProviderAccountSearch(action) => {
                let clear_requested = matches!(action, ProviderAccountSearchAction::ClearQuery);
                let should_focus =
                    apply_account_search_action(&mut self.provider_account_search_state, action);
                if should_focus {
                    self.pending_account_search_focus = true;
                }
                if clear_requested {
                    let query_copy = self.provider_account_search_state.search_query.clone();
                    self.provider_account_search_input.update(cx, |input, cx| {
                        input.sync_query(&query_copy);
                        cx.notify();
                    });
                }
                cx.notify();
            }
        }
    }

    fn apply_desk_state(
        &mut self,
        state: DeskState,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        let seq = state.last_seq;
        let ws_label = match state.connection {
            ConnectionState::Disconnected => "disconnected",
            ConnectionState::Connecting => "connecting",
            ConnectionState::Open => "open",
        }
        .to_string();
        let resync_count = state.resync_count;
        let last_error = state.last_error.clone();

        let mut runs = Vec::new();
        let mut sessions = Vec::new();
        let mut project_options = Vec::new();
        let mut provider_ids = Vec::new();
        let mut project_overviews = Vec::new();

        let mut sessions_meta = HashMap::new();
        let mut side_chat_sessions: HashSet<String> = HashSet::new();
        let mut session_roles = HashMap::new();
        let mut session_providers = HashMap::new();
        let mut project_defaults = HashMap::new();
        let mut project_paths = HashMap::new();

        if let Some(snap) = &state.snapshot {
            let registry = snap.provider_registry();
            self.provider_registry = registry.clone();
            *self
                .provider_registry_slot
                .lock()
                .expect("provider_registry") = registry.clone();
            self.setup_state.registry = registry.clone();
            let settings_doc = desk_protocol::SettingsDocument::from_snapshot_value(&snap.settings);
            self.setup_state.settings_setup_completed =
                desk_protocol::is_setup_completed_in_settings(&snap.settings)
                    || settings_doc.is_setup_completed();
            self.picker_catalog_loaded = true;
            self.picker_providers = parse_picker_providers_with_registry(
                &registry,
                &snap.runner.providers,
                &settings_doc.models,
            );
            let response_style = settings_doc.response_style.clone();
            let snap_caps = snap.capabilities.clone();
            self.settings_pane.update(cx, |p, cx| {
                p.set_capabilities(snap_caps.clone(), cx);
                p.sync_from_snapshot(
                    &snap.settings,
                    &snap.runner.providers,
                    &snap.projects,
                    snap.af.as_ref(),
                    &snap.server_version,
                    cx,
                );
            });
            self.health_studio_pane.update(cx, |p, cx| {
                p.set_capabilities(snap_caps.clone(), cx);
            });
            self.connections_pane.update(cx, |p, cx| {
                p.set_capabilities(snap_caps.clone(), cx);
            });
            self.diff_pane.update(cx, |p, cx| {
                p.set_capabilities(snap_caps.clone(), cx);
            });
            self.task_pane.update(cx, |p, cx| {
                p.set_capabilities(snap_caps.clone(), cx);
            });
            self.workflow_modal.update(cx, |m, cx| {
                m.set_capabilities(snap_caps.clone(), cx);
            });
            self.af_workflow_modal.update(cx, |m, cx| {
                m.set_capabilities(snap_caps.clone(), cx);
            });
            self.af_start_modal.update(cx, |m, cx| {
                m.set_capabilities(snap_caps, cx);
            });
            self.agent_config_pane.update(cx, |p, cx| {
                p.set_response_style(response_style, cx);
            });
            self.settings_providers = snap
                .settings
                .get("providers")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            self.af_workflow_defaults =
                af_workflow_codec::parse_workflow_defaults_from_settings(&registry, &snap.settings);
            self.provider_accounts_state.sync_from_snapshot(snap);
            let gen_id = self.quota_connection_generation.load(Ordering::Acquire);
            let cli_ids = self
                .provider_accounts_state
                .take_unfetched_cli_update_providers(gen_id);
            if !cli_ids.is_empty() {
                self.backend.load_provider_cli_updates(gen_id, cli_ids);
            }
            if let Some(mode) = snap.host_mode {
                let headless =
                    self.surface_state.host_mode.headless_host || self.connection_mode.is_remote();
                self.surface_state.set_host_mode(mode, headless, None);
            }
            for id in registry.ids() {
                provider_ids.push(id.to_string());
            }
            if let Some(af) = &snap.af {
                self.surface_state.apply_board_snapshot(af);
                self.pr_sha_by_run.clear();
                for proj in &af.projects {
                    for pr in proj.pr_rows() {
                        if let (Some(run_id), Some(sha)) = (pr.run, pr.sha)
                            && !sha.trim().is_empty()
                        {
                            self.pr_sha_by_run.insert(run_id, sha);
                        }
                    }
                }
                for r in &af.runs {
                    runs.push(TaskRunItem {
                        run_id: r.run.clone(),
                        card_state: r.card_state.clone(),
                        desired: r.desired.clone().unwrap_or_else(|| "-".to_string()),
                        worktree: r.worktree.clone().unwrap_or_else(|| "-".to_string()),
                        qa_verdict: self.qa_verdicts_by_run.get(&r.run).copied(),
                        review: r.review.clone(),
                    });
                }
            }
            for s in &snap.sessions {
                if s.forked_from.as_ref().and_then(|f| f.kind.as_deref()) == Some("side_chat") {
                    side_chat_sessions.insert(s.id.clone());
                }
                session_roles.insert(s.id.clone(), s.role.clone());
                session_providers.insert(s.id.clone(), s.provider.clone());
                sessions_meta.insert(
                    s.id.clone(),
                    SessionModelMeta {
                        role: s.role.clone(),
                        provider: s.provider.clone(),
                        model: s.model.clone(),
                        effort: s.effort.clone(),
                        account_id: s.account_id.clone(),
                        project_id: s.project_id.clone(),
                        cwd: s.cwd.clone(),
                        branch: s.branch.clone(),
                        worktree_path: s.worktree_path.clone(),
                        status: format!("{:?}", s.status).to_lowercase(),
                    },
                );
                if is_session_hidden_from_workspace(
                    s.archived_at.as_deref(),
                    &s.id,
                    &self.pending_archiving_session_ids,
                ) {
                    continue;
                }
                let raw_title = s
                    .title
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| s.purpose.clone());
                let title = if raw_title.trim().is_empty() {
                    "새 작업".to_string()
                } else {
                    normalize_session_title(&raw_title)
                };
                sessions.push(TaskSessionItem {
                    id: s.id.clone(),
                    title,
                    status: format!("{:?}", s.status).to_lowercase(),
                    project_id: s.project_id.clone(),
                });
            }

            for p in &snap.projects {
                if p.archived_at
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty())
                {
                    self.archived_project_ids.insert(p.id.clone());
                } else {
                    self.archived_project_ids.remove(&p.id);
                }
            }
            if let Some(active_sid) = self.active_session_id.as_deref()
                && let Some(active_session) = snap.sessions.iter().find(|s| s.id == active_sid)
            {
                let session_archived = active_session
                    .archived_at
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty());
                let status = format!("{:?}", active_session.status).to_lowercase();
                let effective_archived = is_session_or_project_archived(
                    session_archived,
                    false,
                    &status,
                    active_session.project_id.as_deref(),
                    &self.archived_project_ids,
                );
                self.thread_pane.update(cx, |pane, cx| {
                    if pane.session_id.as_deref() != Some(active_sid) {
                        return;
                    }
                    if pane.session_archived != effective_archived
                        || (!effective_archived && pane.is_session_archived())
                    {
                        pane.session_archived = effective_archived;
                        if !effective_archived {
                            pane.archive_project_id = None;
                            if pane.session_status.eq_ignore_ascii_case("archived") {
                                pane.session_status = status;
                            }
                        }
                        cx.notify();
                    }
                });
            }

            let mut active_projects: Vec<&desk_protocol::Project> = snap
                .projects
                .iter()
                .filter(|p| p.archived_at.is_none())
                .collect();
            active_projects.sort_by_key(|p| (!p.pinned, p.sort_order, p.name.clone()));

            let desk_projects: Vec<(String, String)> = active_projects
                .iter()
                .map(|p| (p.id.clone(), p.path.trim().to_string()))
                .collect();
            self.af_attach_blocked_by_task = snap
                .af
                .as_ref()
                .map(|af| build_af_attach_blocked_by_task(af, &desk_projects))
                .unwrap_or_default();
            for p in &active_projects {
                if !p.path.trim().is_empty() {
                    project_paths.insert(p.id.clone(), std::path::PathBuf::from(p.path.trim()));
                }
                project_defaults.insert(
                    p.id.clone(),
                    ProjectDefaultModel {
                        provider: p.default_provider.clone(),
                        model: p.default_model.clone(),
                        effort: p.default_effort.clone(),
                    },
                );
                project_options.push(ProjectOption {
                    id: p.id.clone(),
                    name: p.name.clone(),
                });

                let af_proj = snap.af.as_ref().and_then(|af| {
                    af.projects
                        .iter()
                        .find(|ap| ap.id == p.id || ap.path == p.path)
                });
                let held = af_proj.and_then(|ap| ap.hold.as_ref()).is_some_and(|h| {
                    !h.mode.trim().eq_ignore_ascii_case("off") && !h.mode.trim().is_empty()
                });

                let mut tasks = Vec::new();
                let mut working_count = 0usize;
                let mut merge_ready_count = 0usize;

                if let Some(ap) = af_proj {
                    for card in &ap.cards {
                        let st = card.card_state.trim().to_ascii_uppercase();
                        if matches!(st.as_str(), "WORKING" | "RUNNING" | "QUEUED") {
                            working_count += 1;
                        } else if st == "READY_TO_MERGE" {
                            merge_ready_count += 1;
                        }
                        let linked_sid = snap
                            .sessions
                            .iter()
                            .find(|s| {
                                !is_session_hidden_from_workspace(
                                    s.archived_at.as_deref(),
                                    &s.id,
                                    &self.pending_archiving_session_ids,
                                ) && s.project_id.as_deref() == Some(p.id.as_str())
                                    && card
                                        .run
                                        .as_deref()
                                        .is_some_and(|r| s.af_run.as_deref() == Some(r))
                            })
                            .map(|s| s.id.clone());
                        tasks.push(ProjectTaskItem {
                            id: card.key.clone(),
                            session_id: linked_sid,
                            project_id: p.id.clone(),
                            project_name: p.name.clone(),
                            title: card
                                .title
                                .clone()
                                .filter(|t| !t.trim().is_empty())
                                .unwrap_or_else(|| card.key.clone()),
                            origin: card
                                .origin
                                .as_deref()
                                .map(humanize_task_origin)
                                .unwrap_or("터미널 CLI")
                                .to_string(),
                            status_key: card.card_state.clone(),
                            is_card_state: true,
                            branch_or_worktree: card.run.clone(),
                            af_run: card.run.clone(),
                            af_request_id: card.request_id.clone(),
                        });
                    }
                    for run in &ap.runs {
                        if tasks
                            .iter()
                            .any(|t| t.branch_or_worktree.as_deref() == Some(run.run.as_str()))
                        {
                            continue;
                        }
                        let st = run.card_state.trim().to_ascii_uppercase();
                        if matches!(st.as_str(), "WORKING" | "RUNNING" | "QUEUED") {
                            working_count += 1;
                        } else if st == "READY_TO_MERGE" {
                            merge_ready_count += 1;
                        }
                        tasks.push(ProjectTaskItem {
                            id: run.run.clone(),
                            session_id: None,
                            project_id: p.id.clone(),
                            project_name: p.name.clone(),
                            title: run
                                .desired
                                .clone()
                                .filter(|d| !d.trim().is_empty() && d.trim() != "-")
                                .unwrap_or_else(|| "백그라운드 작업".to_string()),
                            origin: "터미널 CLI".to_string(),
                            status_key: run.card_state.clone(),
                            is_card_state: true,
                            branch_or_worktree: run.worktree.clone(),
                            af_run: Some(run.run.clone()),
                            af_request_id: None,
                        });
                    }
                }

                let mut primary_session_id: Option<String> = None;
                let mut proj_sessions: Vec<&desk_protocol::Session> = snap
                    .sessions
                    .iter()
                    .filter(|s| {
                        s.project_id.as_deref() == Some(p.id.as_str())
                            && !is_session_hidden_from_workspace(
                                s.archived_at.as_deref(),
                                &s.id,
                                &self.pending_archiving_session_ids,
                            )
                    })
                    .collect();
                proj_sessions.sort_by(|a, b| {
                    b.updated_at
                        .cmp(&a.updated_at)
                        .then_with(|| b.created_at.cmp(&a.created_at))
                });
                for s in proj_sessions {
                    if primary_session_id.is_none() {
                        primary_session_id = Some(s.id.clone());
                    }
                    let status_str = format!("{:?}", s.status).to_lowercase();
                    if matches!(
                        status_str.as_str(),
                        "running" | "starting" | "queued" | "waiting"
                    ) {
                        working_count += 1;
                    }
                    let title = s
                        .title
                        .clone()
                        .filter(|t| is_human_readable_title(t, Some(&s.id)))
                        .map(|t| normalize_session_title(&t))
                        .or_else(|| {
                            if is_human_readable_title(&s.purpose, Some(&s.id)) {
                                Some(normalize_session_title(&s.purpose))
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| format!("{} 대화", p.name));
                    tasks.push(ProjectTaskItem {
                        id: s.id.clone(),
                        session_id: Some(s.id.clone()),
                        project_id: p.id.clone(),
                        project_name: p.name.clone(),
                        title,
                        origin: "앱 대화".to_string(),
                        status_key: status_str,
                        is_card_state: false,
                        branch_or_worktree: s.branch.clone().or_else(|| s.worktree_path.clone()),
                        af_run: s.af_run.clone(),
                        af_request_id: None,
                    });
                }

                let pending_confirm_count = state
                    .inbox
                    .iter()
                    .filter(|item| {
                        item.status == InboxItemStatus::Open
                            && !matches!(item.kind.as_str(), "message" | "automation_result")
                            && item.project_id.as_deref() == Some(p.id.as_str())
                    })
                    .count();

                project_overviews.push(ProjectOverview {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    branch: p.default_branch.clone(),
                    is_af_managed: af_proj.is_some(),
                    held,
                    working_count,
                    merge_ready_count,
                    pending_confirm_count,
                    primary_session_id,
                    tasks,
                });
            }
            self.project_target_epochs = active_projects
                .iter()
                .filter(|p| !p.created_at.trim().is_empty())
                .map(|p| (p.id.clone(), p.created_at.clone()))
                .collect();
            let mut target_guard = self
                .home_project_target_slot
                .lock()
                .expect("home_project_target");
            if let Some(current) = target_guard.as_mut() {
                reconcile_home_recipient(current, &active_projects);
            }
        }

        let inbox_views: Vec<InboxItemView> = state
            .inbox
            .iter()
            .map(|item| InboxItemView {
                id: item.id.clone(),
                kind: item.kind.as_str().to_string(),
                status: match item.status {
                    InboxItemStatus::Open => "open",
                    InboxItemStatus::Resolved => "resolved",
                    InboxItemStatus::Dismissed => "dismissed",
                    InboxItemStatus::Unknown => "unknown",
                }
                .to_string(),
                priority: format!("{:?}", item.priority).to_lowercase(),
                title: item.title.clone(),
                body: item.body.clone().unwrap_or_default(),
                project_id: item.project_id.clone(),
                session_id: item.session_id.clone(),
                request_id: item.request_id.clone(),
            })
            .collect();

        let attach_state_for_inbox = state
            .snapshot
            .as_ref()
            .and_then(|snap| snap.af.as_ref())
            .filter(|af| af.state_root_mismatch != Some(true))
            .and_then(|af| af.attach.as_ref());
        let attach_retry_targets: HashMap<String, desk_protocol::AfAttachRetryRequest> = state
            .inbox
            .iter()
            .filter_map(|item| {
                let target = item.attach_retry_target().or_else(|| {
                    if !item.is_af_managed()
                        || !matches!(
                            item.kind,
                            desk_protocol::InboxItemKind::AttachStalled
                                | desk_protocol::InboxItemKind::AttachFailed
                        )
                    {
                        return None;
                    }
                    let blocked = attach_state_for_inbox?
                        .blocked
                        .iter()
                        .find(|entry| entry.inbox_id.as_deref() == Some(item.id.as_str()))?;
                    if blocked.project.trim().is_empty() || blocked.card.trim().is_empty() {
                        return None;
                    }
                    Some(desk_protocol::AfAttachRetryRequest {
                        project: blocked.project.clone(),
                        card: blocked.card.clone(),
                    })
                })?;
                Some((item.id.clone(), target))
            })
            .collect();
        let actionable_confirm_count = self.inbox_pane.update(cx, |pane, cx| {
            pane.set_items(inbox_views);
            pane.set_attach_retry_targets(attach_retry_targets);
            cx.notify();
            pane.actionable_count()
        });
        self.bench
            .lock()
            .expect("bench")
            .set_inbox_open_count(actionable_confirm_count);

        let disabled_providers = self.provider_accounts_state.disabled_providers.clone();
        if state.snapshot.is_some() {
            let effective_provider_ids = provider_ids;
            if self
                .picker_providers
                .iter()
                .any(|p| p.discovery_status.as_deref() == Some("pending"))
            {
                self.backend.schedule_pending_model_poll();
            }
            let enabled_modal_providers = self.enabled_picker_providers();
            let search_projects: Vec<SearchProjectOption> = project_options
                .iter()
                .map(|p| SearchProjectOption {
                    id: p.id.clone(),
                    name: p.name.clone(),
                })
                .collect();
            let report_projects: Vec<ReportProjectOption> = project_options
                .iter()
                .map(|p| ReportProjectOption {
                    id: p.id.clone(),
                    name: p.name.clone(),
                })
                .collect();
            let mut search_sessions = HashMap::new();
            let mut report_sessions = Vec::new();
            if let Some(snap) = &state.snapshot {
                for s in &snap.sessions {
                    let raw_title = s
                        .title
                        .clone()
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| s.purpose.clone());
                    let title = if raw_title.trim().is_empty() {
                        "대화 세션".to_string()
                    } else {
                        normalize_session_title(&raw_title)
                    };
                    search_sessions.insert(
                        s.id.clone(),
                        SearchSessionMeta {
                            id: s.id.clone(),
                            title: title.clone(),
                            project_id: s.project_id.clone(),
                            provider: s.provider.clone(),
                            role: s.role.clone(),
                            status: format!("{:?}", s.status).to_lowercase(),
                            archived: s.archived_at.is_some(),
                        },
                    );
                    if s.archived_at.is_none() {
                        report_sessions.push(ReportSessionOption {
                            id: s.id.clone(),
                            title,
                            project_id: s.project_id.clone(),
                            provider: s.provider.clone(),
                            model: s.model.clone(),
                        });
                    }
                }
            }
            let snap_registry = self.provider_registry.clone();
            let global_autonomy_read_only = state
                .snapshot
                .as_ref()
                .map(|snap| {
                    let doc = desk_protocol::SettingsDocument::from_snapshot_value(&snap.settings);
                    matches!(
                        doc.autonomy.default.trim().to_ascii_lowercase().as_str(),
                        "read_only" | "readonly" | "read-only"
                    )
                })
                .unwrap_or(false);
            let read_only_project_ids: std::collections::HashSet<String> = state
                .snapshot
                .as_ref()
                .map(|snap| {
                    snap.projects
                        .iter()
                        .filter(|p| {
                            p.autonomy
                                .as_deref()
                                .map(|raw| {
                                    matches!(
                                        raw.trim().to_ascii_lowercase().as_str(),
                                        "read_only" | "readonly" | "read-only"
                                    )
                                })
                                .unwrap_or(global_autonomy_read_only)
                        })
                        .map(|p| p.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            self.global_search_modal.update(cx, |modal, cx| {
                modal.set_registry(snap_registry.clone());
                modal.set_snapshot_context(search_projects, search_sessions, cx);
            });
            self.reports_pane.update(cx, |pane, cx| {
                pane.set_registry(snap_registry.clone());
                pane.set_snapshot_context(report_projects, report_sessions, cx);
            });
            self.new_session_modal.update(cx, |modal, cx| {
                modal.state.set_registry(snap_registry);
                modal
                    .state
                    .sync_read_only_context(global_autonomy_read_only, read_only_project_ids);
                modal.state.sync_disabled_providers(disabled_providers);
                modal
                    .state
                    .sync_options(project_options, effective_provider_ids);
                modal.state.sync_picker_providers(enabled_modal_providers);
                cx.notify();
            });
        } else {
            self.new_session_modal.update(cx, |modal, cx| {
                modal.state.sync_disabled_providers(disabled_providers);
                cx.notify();
            });
        }

        self.orchestrator_session_id = state
            .snapshot
            .as_ref()
            .and_then(resolve_orchestrator_session_id);
        self.capabilities = state
            .snapshot
            .as_ref()
            .and_then(|snap| snap.capabilities.clone());
        let caps_for_panes = self.capabilities.clone();
        self.settings_pane.update(cx, |p, cx| {
            p.set_capabilities(caps_for_panes.clone(), cx);
        });
        self.health_studio_pane.update(cx, |p, cx| {
            p.set_capabilities(caps_for_panes.clone(), cx);
        });
        self.connections_pane.update(cx, |p, cx| {
            p.set_capabilities(caps_for_panes.clone(), cx);
        });
        self.diff_pane.update(cx, |p, cx| {
            p.set_capabilities(caps_for_panes.clone(), cx);
        });
        self.task_pane.update(cx, |p, cx| {
            p.set_capabilities(caps_for_panes.clone(), cx);
        });
        self.workflow_modal.update(cx, |m, cx| {
            m.set_capabilities(caps_for_panes.clone(), cx);
        });
        self.af_workflow_modal.update(cx, |m, cx| {
            m.set_capabilities(caps_for_panes.clone(), cx);
        });
        self.af_start_modal.update(cx, |m, cx| {
            m.set_capabilities(caps_for_panes, cx);
        });

        self.projects = project_overviews;
        cap_af_compositions_cache(&mut self.af_compositions_by_project, &self.projects);
        let valid_session_ids: HashSet<String> = sessions.iter().map(|s| s.id.clone()).collect();
        self.status_bar_session_usage_cache
            .prune_missing(&valid_session_ids);
        let valid_project_ids: HashSet<String> =
            self.projects.iter().map(|p| p.id.clone()).collect();
        self.draft_models_by_project
            .lock()
            .expect("draft_models_by_project")
            .retain(|pid, _| valid_project_ids.contains(pid));
        let agent_cfg_projects: Vec<AgentConfigProjectRef> = self
            .projects
            .iter()
            .map(|p| AgentConfigProjectRef {
                id: p.id.clone(),
                name: p.name.clone(),
            })
            .collect();
        let agent_cfg_sessions: Vec<AgentConfigSessionRef> = sessions
            .iter()
            .map(|s| AgentConfigSessionRef {
                id: s.id.clone(),
                title: s.title.clone(),
                provider: sessions_meta
                    .get(&s.id)
                    .map(|m| m.provider.clone())
                    .unwrap_or_default(),
            })
            .collect();
        let active_sid_for_cfg = self.active_session_id.clone();
        let cfg_registry = self.provider_registry.clone();
        self.agent_config_pane.update(cx, |pane, cx| {
            pane.set_registry(cfg_registry);
            pane.sync_workspace_context(
                agent_cfg_projects,
                agent_cfg_sessions,
                active_sid_for_cfg.as_deref(),
                cx,
            );
        });
        prune_pending_delete_confirm(&mut self.pending_delete_confirm, &self.projects);

        let active_project_missing = self
            .active_project_id
            .as_ref()
            .is_some_and(|id| !self.projects.iter().any(|p| &p.id == id));
        if active_project_missing {
            if self.center_mode == CenterMode::Project {
                self.enter_workspace_empty(session_slot, cx);
            } else {
                self.active_project_id = None;
                if self.last_workspace_mode == CenterMode::Project {
                    self.last_workspace_mode = CenterMode::WorkspaceEmpty;
                }
                self.sync_self_improvement_project_scope();
            }
        } else if self.active_project_id.is_none()
            && self.center_mode == CenterMode::Project
            && self.pending_removing_project_id.is_none()
        {
            self.active_project_id = self.projects.first().map(|p| p.id.clone());
            self.sync_self_improvement_project_scope();
        }
        if self.center_mode == CenterMode::Automations {
            let pid = self.active_project_id.clone();
            let pname = pid
                .as_deref()
                .and_then(|id| self.projects.iter().find(|p| p.id == id))
                .map(|p| p.name.clone());
            self.automations_pane.update(cx, |pane, cx| {
                pane.sync_project_context(pid, pname, cx);
            });
        } else if self.center_mode == CenterMode::FactoryIncidents {
            let pid = self.active_project_id.clone();
            let pname = pid
                .as_deref()
                .and_then(|id| self.projects.iter().find(|p| p.id == id))
                .map(|p| p.name.clone());
            let snap_proj = pid.as_deref().and_then(|id| {
                state
                    .snapshot
                    .as_ref()?
                    .projects
                    .iter()
                    .find(|p| p.id == id && p.archived_at.is_none())
            });
            let mode = snap_proj
                .map(|p| p.autonomy_mode.as_str())
                .filter(|m| !m.is_empty())
                .map(str::to_owned);
            let limits = snap_proj.and_then(|p| p.factory_limits.clone());
            let has_snap_proj = snap_proj.is_some();
            self.factory_incidents_pane.update(cx, |pane, cx| {
                pane.sync_project_context(pid, pname, cx);
                if has_snap_proj {
                    pane.sync_snapshot_autonomy(mode.as_deref(), limits, cx);
                }
            });
        }

        if let Some(active_sid) = self.active_session_id.clone()
            && !sessions.iter().any(|s| s.id == active_sid)
            && !self
                .thread_pane
                .read(cx)
                .archive_project_id
                .as_deref()
                .is_some_and(|pid| {
                    self.active_project_id.as_deref() == Some(pid)
                        && self.has_project(pid)
                        && self.thread_pane.read(cx).session_id.as_ref() == Some(&active_sid)
                })
        {
            let next_sid = if self.center_mode == CenterMode::Home {
                self.orchestrator_session_id.clone()
            } else if self.center_mode == CenterMode::Project {
                self.active_project_id.as_deref().and_then(|pid| {
                    next_session_for_project(&self.projects, pid, Some(&active_sid))
                })
            } else {
                None
            };
            if let Some(sid) = next_sid {
                self.active_session_id = Some(sid.clone());
                *session_slot.lock().expect("sid") = Some(sid.clone());
                self.load_session_surfaces(&sid, cx);
            } else if resolve_empty_project_session_fallback(
                self.center_mode,
                self.active_project_id.as_deref(),
                None,
            ) == EmptyProjectSessionFallback::EnterWorkspaceEmpty
            {
                self.enter_workspace_empty(session_slot, cx);
            } else {
                self.clear_active_session_surfaces(session_slot, cx);
            }
        }

        let preserve_cli_session = self
            .args
            .session_id
            .as_deref()
            .is_some_and(|cli_sid| self.active_session_id.as_deref() == Some(cli_sid));

        if self.center_mode == CenterMode::Home
            && !self.new_task_draft_mode
            && !preserve_cli_session
        {
            if self.active_session_id.as_deref() != self.orchestrator_session_id.as_deref() {
                if let Some(orch_sid) = self.orchestrator_session_id.clone() {
                    self.active_session_id = Some(orch_sid.clone());
                    *session_slot.lock().expect("sid") = Some(orch_sid.clone());
                    self.initial_session_loaded = true;
                    self.load_session_surfaces(&orch_sid, cx);
                } else if self.active_session_id.is_some() {
                    self.clear_active_session_surfaces(session_slot, cx);
                }
            }
            if should_auto_ensure_orchestrator(
                state.snapshot.is_some(),
                self.orchestrator_session_id.as_deref(),
                self.surface_state.can_start_work(),
                self.ensured_orchestrator,
            ) {
                self.ensured_orchestrator = true;
                self.backend.ensure_orchestrator();
            }
        } else if self.center_mode == CenterMode::Project
            && self.active_session_id.is_none()
            && !self.new_task_draft_mode
            && !self.initial_session_loaded
            && let Some(sid) = self
                .active_project_id
                .as_deref()
                .and_then(|pid| next_session_for_project(&self.projects, pid, None))
        {
            self.active_session_id = Some(sid.clone());
            *session_slot.lock().expect("sid") = Some(sid.clone());
            self.initial_session_loaded = true;
            self.load_session_surfaces(&sid, cx);
        }

        let sidebar_projects = self.build_sidebar_projects();
        let active_draft_pid = self.active_draft_project_id();
        self.sync_thread_pending_approvals(cx);

        self.task_pane.update(cx, |pane, cx| {
            pane.confirm_count = actionable_confirm_count;
            pane.projects = sidebar_projects;
            pane.runs = runs;
            pane.sessions = sessions;
            pane.seq = seq;
            pane.ws_state = ws_label;
            pane.resync_count = resync_count;
            pane.error_message = last_error;
            pane.active_session_id = self.active_session_id.clone();
            pane.active_draft_project_id = active_draft_pid;
            pane.clamp_selection();
            cx.notify();
        });
        self.sync_sidebar_selection(cx);

        {
            let mut ctx_guard = self
                .session_model_context_slot
                .lock()
                .expect("session_model_context");
            ctx_guard.clear();
            for (sid, meta) in &sessions_meta {
                ctx_guard.insert(
                    sid.clone(),
                    SessionModelContext {
                        provider: meta.provider.clone(),
                        model: meta.model.clone(),
                        effort: meta.effort.clone(),
                        account_id: meta.account_id.clone(),
                    },
                );
            }
        }
        self.sessions_meta = sessions_meta;
        if resolve_pending_auth_expired_sessions(
            &mut self.provider_accounts_state,
            &mut self.pending_auth_expired_sessions,
            &self.sessions_meta,
        ) {
            self.sync_picker_auth_needed(cx);
        }
        self.side_chat_sessions = side_chat_sessions;
        *self.session_roles_slot.lock().expect("session_roles") = session_roles;
        let pending_override_sids: HashSet<String> = {
            let pending_guard = self
                .pending_session_model_patches
                .lock()
                .expect("pending_model_patches");
            for (sid, (_, sel)) in pending_guard.iter() {
                session_providers.insert(
                    sid.clone(),
                    normalize_session_provider_id(&self.provider_registry, &sel.provider),
                );
            }
            pending_guard.keys().cloned().collect()
        };
        if let Ok(mut overrides) = self.explicit_model_override_sessions.lock() {
            overrides.retain(|sid| {
                self.sessions_meta.contains_key(sid) || pending_override_sids.contains(sid)
            });
        }
        *self
            .session_providers_slot
            .lock()
            .expect("session_providers") = session_providers;
        self.project_defaults = project_defaults;
        self.project_paths = project_paths;
        self.sync_pane_workspace_roots(cx);
        self.sync_thread_side_chat_context(cx);
        self.refresh_thread_slash_commands(cx);
        if let Some(active_sid) = self.active_session_id.clone() {
            let (repo_label, branch, worktree_path) =
                self.resolve_workspace_context_for_session(&active_sid);
            self.diff_pane.update(cx, |pane, _| {
                pane.set_workspace_context(repo_label, branch, worktree_path);
            });
            let meta_status = self
                .sessions_meta
                .get(&active_sid)
                .map(|m| m.status.clone());
            let now_running = meta_status.as_deref().is_some_and(is_active_turn_status);
            let prev_running = self.last_active_session_was_running;
            self.last_active_session_was_running = now_running;
            let mut should_request_thread = false;
            if let Some(next_status) = meta_status {
                self.thread_pane.update(cx, |pane, cx| {
                    if should_sync_thread_status_from_desk_state(
                        pane.session_id.as_deref(),
                        &active_sid,
                        &pane.session_status,
                        &next_status,
                        pane.sending() || pane.awaiting_turn_confirmation,
                    ) {
                        let pane_was_running = is_active_turn_status(&pane.session_status);
                        pane.session_status = next_status;
                        pane.awaiting_turn_confirmation = false;
                        pane.sync_working_timer(cx);
                        cx.notify();
                        if pane_was_running != now_running {
                            should_request_thread = true;
                        }
                    }
                });
            }
            if prev_running && !now_running {
                should_request_thread = true;
                self.refresh_active_workspace_inspector(&active_sid, cx);
            }
            if should_request_thread {
                let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                self.backend.request_thread(active_sid, t_gen);
            }
        }
        let bot_picker_providers = self.picker_providers.clone();
        let snap_registry = self.provider_registry.clone();
        self.bots_pane.update(cx, |pane, cx| {
            pane.set_registry(snap_registry.clone(), cx);
            pane.set_picker_providers(bot_picker_providers.clone(), cx);
        });
        self.add_bot_modal.update(cx, |modal, cx| {
            modal.set_registry(snap_registry.clone(), cx);
            modal.set_providers(bot_picker_providers, cx);
        });
        let af_start_picker_providers = state
            .snapshot
            .as_ref()
            .map(|snap| model_picker::parse_picker_providers(&snap.runner.providers));
        let accounts = &self.provider_accounts_state;
        let af_start_wf_defaults = self.af_workflow_defaults.clone();
        self.af_start_modal.update(cx, |modal, cx| {
            modal.state.set_registry(snap_registry.clone());
            if let Some(providers) = af_start_picker_providers {
                modal
                    .state
                    .set_runner_catalog(providers, |id| accounts.is_provider_disabled(id));
            }
            modal.state.sync_workflow_defaults(af_start_wf_defaults);
            cx.notify();
        });
        let af_wf_picker_providers = self.enabled_picker_providers();
        let af_wf_defaults = self.af_workflow_defaults.clone();
        self.af_workflow_modal.update(cx, |modal, cx| {
            modal.state.set_registry(snap_registry.clone());
            modal.state.set_picker_providers(af_wf_picker_providers);
            modal.state.sync_workflow_defaults(af_wf_defaults);
            cx.notify();
        });
        self.mcp_install_modal.update(cx, |modal, _| {
            modal.state.set_registry(snap_registry.clone());
        });
        self.add_account_modal.update(cx, |modal, _| {
            modal.state.set_registry(snap_registry);
        });
        self.sync_thread_model_picker(cx);

        if state.snapshot.is_some() {
            if !self.task_ready_scheduled {
                self.task_ready_scheduled = true;
                self.pending_task_ready_seq = Some(seq);
            } else {
                self.bench.lock().expect("bench").update_seq(seq);
            }
        } else {
            self.bench.lock().expect("bench").update_seq(seq);
        }
        self.workflow_records = state.snapshot.map(Into::into).unwrap_or_default();
        cx.notify();
    }
}

fn to_proto_scope(choice: DiffScopeChoice, turn_id: Option<String>) -> DiffScope {
    match choice {
        DiffScopeChoice::Session => DiffScope::Session,
        DiffScopeChoice::Uncommitted => DiffScope::Uncommitted,
        DiffScopeChoice::Turn => match turn_id {
            Some(id) => DiffScope::Turn { turn_id: id },
            None => DiffScope::Session,
        },
    }
}

fn should_leave_bots_mode_after_delete(
    in_bots_mode: bool,
    was_active_bot: bool,
    matched_active_bot_id: bool,
    active_room_id: Option<&str>,
) -> bool {
    in_bots_mode && (was_active_bot || matched_active_bot_id) && active_room_id.is_none()
}

fn room_summary_to_sidebar_item(room: &desk_protocol::RoomSummary) -> RoomSidebarItem {
    let member_ids = room.member_bot_ids();
    RoomSidebarItem {
        room_id: room.room_id.clone(),
        name: room.name.clone(),
        mode: room.mode.clone(),
        state: room.state.clone(),
        hop_count: room.hop_count,
        max_hops: room.effective_max_hops(),
        member_count: member_ids.len(),
        standup_next_index: room.standup_next_index,
        member_avatars: member_ids.into_iter().map(|id| (id, None)).collect(),
    }
}

fn merge_bot_views_preserving_recent_patches<F>(
    incoming: Vec<BotListItemView>,
    existing: &[BotListItemView],
    should_apply: F,
) -> Vec<BotListItemView>
where
    F: Fn(&str) -> bool,
{
    incoming
        .into_iter()
        .map(|mut view| {
            if let Some(local) = existing.iter().find(|b| b.bot_id == view.bot_id) {
                if !should_apply(&view.bot_id) {
                    return local.clone();
                }
                if view.instructions_md.is_none() && local.instructions_md.is_some() {
                    view.instructions_md = local.instructions_md.clone();
                }
            }
            view
        })
        .collect()
}

fn build_bot_sidebar_items(views: &[BotListItemView], estop: bool) -> Vec<BotSidebarItem> {
    let distinct_levels = {
        let mut levels: Vec<u8> = views.iter().map(|b| b.autonomy_level).collect();
        levels.sort_unstable();
        levels.dedup();
        levels.len()
    };
    let mixed_permissions = distinct_levels > 1;
    views
        .iter()
        .map(|bot| BotSidebarItem {
            bot_id: bot.bot_id.clone(),
            title: display_bot_title(bot).to_string(),
            working: matches!(
                bot.state.trim().to_ascii_lowercase().as_str(),
                "running" | "working" | "thinking" | "browsing" | "delegating"
            ),
            needs_confirm: matches!(
                bot.state.trim().to_ascii_lowercase().as_str(),
                "waiting" | "needs_you" | "waiting_approval" | "waiting_human_wall"
            ),
            paused: bot.state.trim().eq_ignore_ascii_case("paused"),
            estopped: estop || bot.state.trim().eq_ignore_ascii_case("estopped"),
            is_primary: bot.is_primary,
            permission_hint: mixed_permissions.then(|| {
                crate::bots_pane::BotApprovalMode::from_bot(
                    bot.approval_mode.as_deref(),
                    bot.autonomy_level,
                )
                .short_label()
                .to_string()
            }),
            avatar_seed: bot.avatar_seed.clone(),
        })
        .collect()
}

fn bot_mention_candidate(bot: &BotListItemView) -> BotMentionCandidate {
    BotMentionCandidate {
        bot_id: bot.bot_id.clone(),
        display_name: display_bot_title(bot).to_string(),
        slug: bot.slug.clone(),
        role: bot.role.clone(),
        avatar_key: bot.avatar_seed.clone(),
    }
}

pub(crate) fn bot_chat_msg_to_view(msg: BotChatMessage) -> BotChatMessageView {
    let created_label = msg.created_at.as_ref().and_then(|v| {
        if let Some(s) = v.as_str() {
            return crate::backend::format_iso_hhmm(s);
        }
        v.as_i64()
            .filter(|&ms| ms > 0)
            .map(crate::backend::format_epoch_ms_hhmm)
    });
    let work_titles = msg
        .work_refs
        .into_iter()
        .filter_map(|w| w.title.filter(|t| !t.trim().is_empty()))
        .collect();
    let tool_events = msg
        .tool_calls
        .into_iter()
        .filter_map(|val| serde_json::from_value::<BotChatToolEventPayload>(val).ok())
        .collect();
    BotChatMessageView {
        message_id: msg.message_id,
        conversation_id: msg
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        role: msg.role,
        content: msg.content,
        created_label,
        work_titles,
        tool_events,
        page_seq: msg.page_seq,
        content_revision: msg.content_revision,
        phase: msg.phase,
        is_final: msg.is_final,
        tool_output_blob_id: msg.tool_output_blob_id,
        truncated: msg.truncated,
        local_stream_active: false,
    }
}

fn humanize_task_origin(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cli" | "terminal" => "터미널 CLI",
        "home" => "작업 맡기기",
        "bot" => "봇 작업 맡기기",
        _ => "앱 대화",
    }
}

fn bot_run_to_view(run: BotRunSummary) -> BotRunItemView {
    BotRunItemView {
        run_id: run.run_id,
        state: run.state,
        prompt: run.prompt,
        summary: run.summary,
        created_at: run.created_at,
    }
}

impl DeskApp {
    fn sync_pane_workspace_roots(&self, cx: &mut Context<Self>) {
        let project_workspace_root = self
            .active_project_id
            .as_deref()
            .and_then(|pid| self.project_paths.get(pid))
            .cloned();
        let thread_workspace_root = self
            .active_session_id
            .as_deref()
            .and_then(|sid| self.sessions_meta.get(sid))
            .and_then(|meta| {
                meta.worktree_path
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or(Some(meta.cwd.as_str()))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from)
            })
            .or_else(|| project_workspace_root.clone());
        *self
            .thread_active_project_slot
            .lock()
            .expect("thread_active_proj") = resolve_thread_new_task_project_id(
            self.active_session_id.as_deref(),
            &self.sessions_meta,
            self.active_project_id.as_deref(),
        );
        self.thread_pane.update(cx, |pane, _| {
            pane.workspace_root = thread_workspace_root;
        });
        self.bots_pane.update(cx, |pane, _| {
            pane.workspace_root = project_workspace_root;
        });
        self.sync_thread_context_tokens(cx);
    }

    fn sync_thread_context_tokens(&self, cx: &mut Context<Self>) {
        let tokens = self.active_session_id.as_deref().and_then(|sid| {
            self.status_bar_session_usage_cache
                .latest_context_tokens(sid)
        });
        self.thread_pane.update(cx, |pane, cx| {
            pane.set_session_context_tokens(tokens, cx);
        });
    }

    fn sync_sidebar_selection(&self, cx: &mut Context<Self>) {
        self.sync_pane_workspace_roots(cx);
        *self.workflow_target_project_slot.lock().expect("wf_proj") = self
            .active_project_id
            .clone()
            .or_else(|| self.projects.first().map(|p| p.id.clone()));
        let selection = match self.center_mode {
            CenterMode::Home => SidebarSelection::Home,
            CenterMode::Setup | CenterMode::WorkspaceEmpty => SidebarSelection::None,
            CenterMode::Confirm => SidebarSelection::Confirm,
            CenterMode::Project => self
                .active_project_id
                .clone()
                .map(SidebarSelection::Project)
                .unwrap_or(SidebarSelection::Home),
            CenterMode::Bots => {
                if let Some(room_id) = self.bots_pane.read(cx).active_room_id().map(str::to_string)
                {
                    SidebarSelection::Room(room_id)
                } else {
                    self.active_bot_id
                        .clone()
                        .map(SidebarSelection::Bot)
                        .unwrap_or(SidebarSelection::Home)
                }
            }
            CenterMode::Connections => SidebarSelection::Connections,
            CenterMode::Schedule | CenterMode::Automations => SidebarSelection::Schedule,
            CenterMode::HealthStudio => SidebarSelection::HealthStudio,
            CenterMode::FactoryIncidents | CenterMode::StudiosThink => SidebarSelection::Home,
            CenterMode::Reports | CenterMode::AgentConfig | CenterMode::Settings => {
                SidebarSelection::Settings
            }
        };
        self.task_pane.update(cx, |pane, cx| {
            if pane.active_selection != selection {
                pane.active_selection = selection;
                cx.notify();
            }
        });
        self.sync_bot_computer_stream(cx);
    }

    fn sync_bot_computer_stream(&self, cx: &Context<Self>) {
        let target_bot = if self.center_mode == CenterMode::Bots
            && self.bots_pane.read(cx).active_room_id().is_none()
        {
            self.active_bot_id.clone()
        } else {
            None
        };
        self.backend.sync_bot_computer_stream(target_bot);
    }

    fn switch_session_submode(
        &mut self,
        target: CenterMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.center_mode = target;
        if matches!(
            target,
            CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
        ) {
            self.last_workspace_mode = target;
        }
        self.sync_sidebar_selection(cx);
        match target {
            CenterMode::Home | CenterMode::Project => {
                self.thread_pane.read(cx).focus_handle.focus(window)
            }
            CenterMode::Confirm => self.inbox_pane.read(cx).focus_handle.focus(window),
            CenterMode::Bots => {
                self.focus_bots(window, cx);
                return;
            }
            CenterMode::Connections => {
                self.ensure_connections_hydrated(true);
                self.connections_pane.read(cx).focus_handle.focus(window);
            }
            CenterMode::Schedule => {
                self.schedule_pane.update(cx, |pane, cx| {
                    pane.reload_current_range(cx);
                });
                self.schedule_pane.read(cx).focus_handle.focus(window);
            }
            CenterMode::HealthStudio => {
                let days = self.health_studio_pane.read(cx).window_days();
                let request_gen = self
                    .health_studio_pane
                    .update(cx, |pane, cx| pane.begin_loading(cx));
                self.backend.fetch_health_studio(days, request_gen);
                self.health_studio_pane.read(cx).focus_handle.focus(window);
            }
            CenterMode::Reports => {
                self.reports_pane.update(cx, |pane, cx| {
                    pane.reload_all(cx);
                });
                self.reports_pane.read(cx).focus_handle.focus(window);
            }
            CenterMode::Automations => {
                let client = self.backend.current_desk_client();
                let pid = self.active_project_id.clone();
                let pname = self.active_project().map(|p| p.name.clone());
                self.automations_pane.update(cx, |pane, cx| {
                    pane.set_context(client, pid, pname, cx);
                });
                self.automations_pane.read(cx).focus_handle.focus(window);
            }
            CenterMode::FactoryIncidents => {
                self.factory_stop
                    .update(cx, |control, cx| control.refresh(cx));
                let client = self.backend.current_desk_client();
                let pid = self.active_project_id.clone();
                let pname = self.active_project().map(|p| p.name.clone());
                let has_snap_proj = pid
                    .as_deref()
                    .is_some_and(|p| self.workflow_records.has_project(p));
                let mode = pid
                    .as_deref()
                    .and_then(|p| self.workflow_records.project_mode(p));
                let limits = pid
                    .as_deref()
                    .and_then(|p| self.workflow_records.project_factory_limits(p))
                    .cloned();
                self.factory_incidents_pane.update(cx, |pane, cx| {
                    pane.set_context(client, pid, pname, mode, cx);
                    if has_snap_proj {
                        pane.sync_snapshot_autonomy(mode, limits, cx);
                    }
                });
                self.factory_incidents_pane
                    .read(cx)
                    .focus_handle
                    .focus(window);
            }
            CenterMode::StudiosThink => {
                let client = self.backend.current_desk_client();
                self.studios_think_pane.update(cx, |pane, cx| {
                    pane.set_context(client, cx);
                });
                self.studios_think_pane.read(cx).focus_handle.focus(window);
            }
            CenterMode::AgentConfig => {
                self.agent_config_pane.update(cx, |pane, cx| {
                    pane.reload_all(cx);
                });
                self.agent_config_pane.read(cx).focus_handle.focus(window);
            }
            CenterMode::Settings => {
                self.ensure_mcp_marketplace_hydrated(false);
                self.ensure_connections_hydrated(false);
            }
            CenterMode::Setup => {
                let generation = self.quota_connection_generation.load(Ordering::Acquire);
                self.setup_state.loading = true;
                self.setup_state.error_message = None;
                self.backend.fetch_setup_status(generation, true);
            }
            CenterMode::WorkspaceEmpty => {}
        }
        self.sync_status_bar_usage(false);
        cx.notify();
    }

    fn toggle_diff_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.right_panel.toggle_diff_pane();
        self.diff_manual_override = Some(next);
        if next {
            self.hydrate_diff_if_needed(cx);
            self.diff_pane.read(cx).focus_handle.focus(window);
        }
        cx.notify();
    }

    fn open_task_in_project_drawer(
        &mut self,
        project_id: String,
        session_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_project_id = Some(project_id);
        self.sync_self_improvement_project_scope();
        self.center_mode = CenterMode::Project;
        self.last_workspace_mode = CenterMode::Project;
        self.project_tab = ProjectTab::TasksPr;
        self.right_panel.close_image_preview();
        self.right_panel.set_diff_open(true);
        self.diff_manual_override = Some(true);
        if let Some(sid) = session_id {
            let _ = self.backend.ui_tx.try_send(BackendMsg::SelectSession(sid));
        } else {
            self.hydrate_diff_if_needed(cx);
        }
        self.sync_sidebar_selection(cx);
        self.diff_pane.read(cx).focus_handle.focus(window);
        cx.notify();
    }

    fn focus_bots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.center_mode = CenterMode::Bots;
        self.sync_sidebar_selection(cx);
        self.bots_pane
            .update(cx, |pane, cx| pane.focus_composer(window, cx));
        self.hydration.bots_dirty = false;
        self.backend.refresh_bots();
        self.ensure_connections_hydrated(false);
        self.ensure_qa_hydrated(None, None);
        self.sync_status_bar_usage(false);
        cx.notify();
    }

    fn active_project(&self) -> Option<&ProjectOverview> {
        self.active_project_id
            .as_deref()
            .and_then(|id| self.projects.iter().find(|p| p.id == id))
            .or_else(|| self.projects.first())
    }

    fn open_web_ui(&mut self, path_suffix: Option<&str>, cx: &mut Context<Self>) {
        if self.connection_mode.is_remote() {
            self.server_error = Some(format!("로컬 브라우저 열기: {REMOTE_LOCAL_ONLY_BADGE}"));
            cx.notify();
            return;
        }
        let Some(base_url) = self.backend.current_base_url() else {
            self.server_error = Some("Not connected to Desk server".to_string());
            cx.notify();
            return;
        };
        let target = match path_suffix {
            Some(suffix) => format!("{base_url}{suffix}"),
            None => format!("{base_url}/"),
        };
        if let Err(err) = open_in_browser(&target) {
            self.server_error = Some(err.to_string());
            cx.notify();
        }
    }

    fn sync_safety_gates(&self, cx: &mut Context<Self>) {
        let host_mode = self.surface_state.host_mode.mode;
        let estop = self.bots_estop;
        let gate_blocked = host_mode != HostMode::Normal || estop || self.latest_gate.blocked;
        self.connections_pane.update(cx, |pane, cx| {
            pane.set_runtime_safety(host_mode, estop, cx);
        });
        self.inbox_pane.update(cx, |pane, cx| {
            if pane.gate_blocked != gate_blocked {
                pane.gate_blocked = gate_blocked;
                cx.notify();
            }
        });
        self.connect_wizard_modal.update(cx, |modal, cx| {
            if modal.gate_blocked != gate_blocked {
                modal.gate_blocked = gate_blocked;
                cx.notify();
            }
        });
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_mode = self.theme_mode.toggle();
        let mode = self.theme_mode;
        self.task_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.provider_account_search_input.update(cx, |input, cx| {
            input.set_theme(mode);
            cx.notify();
        });
        self.thread_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.inbox_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.bots_pane.update(cx, |p, cx| {
            p.set_theme(mode, cx);
        });
        self.diff_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.qa_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.new_session_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.add_bot_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.add_project_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.mcp_marketplace_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.mcp_install_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.routine_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.workflow_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.af_workflow_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.af_start_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.connections_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.agent_config_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.schedule_pane.update(cx, |p, cx| {
            p.set_theme(mode, cx);
        });
        self.health_studio_pane.update(cx, |p, cx| {
            p.set_theme_mode(mode, cx);
        });
        self.factory_stop.update(cx, |control, cx| {
            control.theme_mode = mode;
            cx.notify();
        });
        self.settings_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.reports_pane.update(cx, |p, cx| {
            p.set_theme_mode(mode, cx);
        });
        self.global_search_modal.update(cx, |p, cx| {
            p.set_theme_mode(mode, cx);
        });
        self.automations_pane.update(cx, |p, cx| {
            p.set_theme(mode, cx);
        });
        self.factory_incidents_pane.update(cx, |p, cx| {
            p.set_theme(mode, cx);
        });
        self.studios_think_pane.update(cx, |p, cx| {
            p.set_theme(mode, cx);
        });
        self.connect_wizard_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.mobile_pairing_view.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        cx.notify();
    }

    fn active_session_title(&self, cx: &App) -> Option<String> {
        let thread_title = normalize_session_title(&self.thread_pane.read(cx).session_title);
        if is_human_readable_title(&thread_title, self.active_session_id.as_deref()) {
            return Some(thread_title);
        }
        let sid = self.active_session_id.as_deref()?;
        self.task_pane
            .read(cx)
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| normalize_session_title(&s.title))
            .filter(|title| is_human_readable_title(title, Some(sid)))
    }

    fn render_top_header(
        &self,
        palette: &'static ThemePalette,
        confirm_count: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let session_title = self.active_session_title(cx);
        let active_proj = self.active_project();
        let project_name = active_proj.map(|p| p.name.as_str());
        let project_branch = active_proj.and_then(|p| p.branch.clone());
        let bot_title = self.bots_pane.read(cx).active_bot_title();
        let context_label = resolve_context_label(
            self.center_mode,
            project_name,
            bot_title.as_deref(),
            session_title.as_deref(),
            self.active_session_id.as_deref(),
            confirm_count,
        );
        let in_home = self.center_mode == CenterMode::Home;
        let in_project = self.center_mode == CenterMode::Project;
        let in_workspace = in_home || in_project;
        let show_diff_btn = in_workspace || self.center_mode == CenterMode::WorkspaceEmpty;
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let (action_bg, action_fg) = primary_action_style(palette, true);

        let (thread_ready, thread_status) = {
            let pane = self.thread_pane.read(cx);
            (pane.controls_ready(), pane.session_status.clone())
        };
        let show_interrupt =
            (in_home || in_project) && thread_ready && can_interrupt_session(&thread_status);
        let (status_glyph, status_label, status_tone) = if self.bots_estop {
            ("⊘", "전체 정지", StatusTone::Failed)
        } else if self.server_error.is_some() {
            ("●", "다시 연결 중…", StatusTone::Needs)
        } else if show_interrupt || self.total_working_count() > 0 {
            ("●", "실행 중", StatusTone::Running)
        } else {
            ("●", "준비됨", StatusTone::Done)
        };

        let sidebar_open = self.show_sidebar;
        let is_cloud_target = self.is_cloud_target_selected();
        let switcher_open = self.show_target_switcher_menu;
        let target_label = self.current_target_pill_label();
        let target_icon = if is_cloud_target {
            IconName::BotCloud
        } else {
            IconName::Home
        };
        let target_fg = if is_cloud_target {
            rgb(palette.running)
        } else {
            rgb(palette.text_secondary)
        };
        let mut left = div()
            .flex()
            .items_center()
            .gap(px(space::S2_5U))
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .child(
                div()
                    .id("header-toggle-sidebar-btn")
                    .relative()
                    .flex_shrink_0()
                    .size(px(28.0))
                    .rounded(px(radius::SM))
                    .bg(if sidebar_open {
                        rgb(palette.surface_elevated)
                    } else {
                        rgb(palette.surface_popover)
                    })
                    .hover(|s| s.bg(rgb(palette.surface_popover)))
                    .border_1()
                    .border_color(if sidebar_open {
                        rgba(palette.border_subtle)
                    } else {
                        palette.active_border()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_sidebar = !this.show_sidebar;
                        cx.notify();
                    }))
                    .child(icon_svg(
                        IconName::PanelRight,
                        13.5,
                        Hsla::from(rgb(palette.text_secondary)),
                    )),
            )
            .child(
                div()
                    .id("header-target-switcher-btn")
                    .flex_shrink_0()
                    .max_w(px(target_switcher::PILL_MAX_WIDTH_PX))
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::SM))
                    .bg(if is_cloud_target {
                        palette.tint_bg(palette.running)
                    } else if switcher_open {
                        rgb(palette.surface_popover)
                    } else {
                        rgb(palette.surface_elevated)
                    })
                    .hover(|s| s.bg(rgb(palette.surface_popover)))
                    .border_1()
                    .border_color(if switcher_open || is_cloud_target {
                        palette.active_border()
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next_open = !this.show_target_switcher_menu;
                        if next_open {
                            this.reload_cloud_hosts_registry();
                        }
                        this.show_target_switcher_menu = next_open;
                        cx.notify();
                    }))
                    .child(icon_svg(
                        target_icon,
                        target_switcher::HEADER_ICON_PX,
                        Hsla::from(target_fg),
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_cloud_target {
                                rgb(palette.text_primary)
                            } else {
                                rgb(palette.text_secondary)
                            })
                            .child(target_label),
                    )
                    .child(icon_svg(
                        IconName::ChevronDown,
                        target_switcher::CHEVRON_ICON_PX,
                        Hsla::from(rgb(palette.text_tertiary)),
                    )),
            )
            .child(
                div()
                    .min_w(px(64.0))
                    .max_w_full()
                    .truncate()
                    .text_size(px(14.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(context_label),
            )
            .child(status_pill(palette, status_glyph, status_label, status_tone).flex_shrink_0());

        if in_home {
            left = left.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.text_disabled))
                    .child("프로젝트 진행 상황과 최근 실행 결과 물어보기"),
            );
        } else if in_project && let Some(branch) = project_branch {
            left = left.child(
                div()
                    .px(px(space::legacy::PX7))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::XS))
                    .bg(rgb(palette.surface_elevated))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.text_tertiary))
                    .child(branch),
            );
        }

        let mut right = div()
            .flex()
            .items_center()
            .gap(px(space::legacy::PX7))
            .flex_shrink_0();

        if self.center_mode == CenterMode::Bots {
            let bots_qa_open = self.right_panel.diff_open
                && self.right_panel.browser_in_bots
                && self.right_panel.image_preview.is_none();
            if bots_qa_open {
                right = right.child(
                    div()
                        .id("header-close-bots-browser-btn")
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX5))
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_popover))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(palette.active_border())
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right_panel.close_bots_browser();
                            this.diff_manual_override = Some(false);
                            cx.notify();
                        }))
                        .child(icon_svg(
                            IconName::Close,
                            12.0,
                            Hsla::from(rgb(palette.text_primary)),
                        ))
                        .child("QA · 기기 닫기"),
                );
            } else {
                let qa_fg = rgb(palette.text_secondary);
                right = right.child(
                    div()
                        .id("header-open-bots-qa-btn")
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX5))
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_elevated))
                        .hover(|s| s.bg(rgb(palette.surface_popover)))
                        .border_1()
                        .border_color(rgba(palette.border_strong))
                        .shadow(palette.lift_1())
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(qa_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right_panel.open_qa_browser(true);
                            this.diff_manual_override = Some(true);
                            this.diff_pane
                                .update(cx, |pane, cx| pane.set_tab(InspectorTab::Browser, cx));
                            cx.notify();
                        }))
                        .child(icon_svg(IconName::PanelRight, 13.0, Hsla::from(qa_fg)))
                        .child("QA · 기기"),
                );
            }
        }

        if in_workspace || self.center_mode == CenterMode::WorkspaceEmpty {
            if show_diff_btn {
                let diff_open =
                    self.right_panel.diff_open && self.right_panel.image_preview.is_none();
                let diff_count = self.diff_file_count;
                let diff_fg = if diff_open {
                    rgb(palette.text_primary)
                } else {
                    rgb(palette.text_secondary)
                };
                let diff_toggle = div()
                    .id("header-toggle-diff-btn")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::SM))
                    .bg(if diff_open {
                        rgb(palette.surface_popover)
                    } else {
                        rgb(palette.surface_elevated)
                    })
                    .hover(|s| s.bg(rgb(palette.surface_popover)))
                    .border_1()
                    .border_color(if diff_open {
                        palette.active_border()
                    } else {
                        rgba(palette.border_strong)
                    })
                    .shadow(palette.lift_1())
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(if diff_open {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(diff_fg)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_diff_pane(window, cx);
                    }))
                    .child(icon_svg(IconName::PanelRight, 13.0, Hsla::from(diff_fg)))
                    .child("Diff · PR")
                    .when(diff_count > 0, |d| {
                        d.child(
                            div()
                                .px(px(space::legacy::PX5))
                                .py(px(0.5))
                                .rounded_full()
                                .bg(palette.tint_bg(palette.running))
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.running))
                                .child(format_badge_count(diff_count)),
                        )
                    });
                right = right.child(diff_toggle);
            }

            if in_home {
                let starting_fresh = self.starting_fresh_home;
                let fresh_fg = if starting_fresh {
                    rgb(palette.fg3)
                } else {
                    rgb(palette.fg)
                };
                let fresh_icon_fg = if starting_fresh {
                    rgb(palette.fg3)
                } else {
                    rgb(palette.fg2)
                };
                if studios_think_entry_visible() {
                    right = right.child(
                        div()
                            .id("home-open-studios-think-btn")
                            .flex()
                            .items_center()
                            .gap(px(space::legacy::PX5))
                            .px(px(space::S2_5U))
                            .py(px(space::legacy::PX5))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s1))
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .shadow(palette.lift_1())
                            .text_color(rgb(palette.fg))
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_session_submode(CenterMode::StudiosThink, window, cx);
                            }))
                            .child(icon_svg(
                                IconName::Sparkles,
                                11.5,
                                Hsla::from(rgb(palette.fg2)),
                            ))
                            .child("스튜디오 · 생각"),
                    );
                }
                right = right
                    .child(
                        div()
                            .id("home-start-fresh-btn")
                            .flex()
                            .items_center()
                            .gap(px(space::legacy::PX5))
                            .px(px(space::S2_5U))
                            .py(px(space::legacy::PX5))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s1))
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .shadow(palette.lift_1())
                            .text_color(fresh_fg)
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_fresh_home_conversation(cx);
                            }))
                            .child(icon_svg(IconName::Refresh, 11.5, Hsla::from(fresh_icon_fg)))
                            .child(home_start_fresh_button_label(starting_fresh)),
                    )
                    .child(
                        div()
                            .id("home-new-task-btn")
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .px(px(space::S2_5U))
                            .py(px(space::legacy::PX5))
                            .rounded(px(radius::SM))
                            .bg(action_bg)
                            .text_color(action_fg)
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_new_project_task(None, Some(window), cx);
                            }))
                            .child(icon_svg(IconName::Plus, 11.5, Hsla::from(action_fg)))
                            .child("새 작업"),
                    );
            }
        } else if self.center_mode == CenterMode::Confirm {
            right = right.child(if confirm_count > 0 {
                status_pill(
                    palette,
                    "●",
                    format!("대기 {confirm_count}건"),
                    StatusTone::Needs,
                )
            } else {
                status_pill(palette, "✓", "모두 처리됨", StatusTone::Done)
            });
        }

        let estop_active = self.bots_estop;
        let has_unread_dot =
            has_unread_confirm_notifications(confirm_count, &self.inbox_pane.read(cx).open_items);
        right = right
            .child(
                div()
                    .id("header-confirm-bell-btn")
                    .relative()
                    .size(px(28.0))
                    .rounded(px(radius::MD))
                    .bg(if self.center_mode == CenterMode::Confirm {
                        rgb(palette.surface_popover)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                    .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                    .border_1()
                    .border_color(if self.center_mode == CenterMode::Confirm {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .shadow(palette.lift_1())
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_session_submode(CenterMode::Confirm, window, cx);
                    }))
                    .child(icon_svg(
                        IconName::Inbox,
                        13.0,
                        Hsla::from(rgb(if has_unread_dot {
                            palette.text_primary
                        } else {
                            palette.fg3
                        })),
                    ))
                    .when(has_unread_dot, |btn| {
                        btn.child(
                            div()
                                .id("header-confirm-bell-dot")
                                .absolute()
                                .top(px(space::legacy::PX5))
                                .right(px(space::legacy::PX5))
                                .size(px(6.5))
                                .rounded_full()
                                .bg(rgb(palette.needs)),
                        )
                    }),
            )
            .child(
                div()
                    .id("header-search-pill-btn")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .px(px(space::legacy::PX9))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                    .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .shadow(palette.lift_1())
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, _| {
                        let _ = this.backend.ui_tx.try_send(BackendMsg::OpenGlobalSearch);
                    }))
                    .child(icon_svg(
                        IconName::Search,
                        12.5,
                        Hsla::from(rgb(palette.fg3)),
                    ))
                    .child(
                        div()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(crate::theme::SHORTCUT_SEARCH_HINT),
                    ),
            )
            .child(
                div()
                    .id("header-global-stop-btn")
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .px(px(space::legacy::PX11))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::MD))
                    .bg(if estop_active {
                        rgb(palette.failed)
                    } else {
                        danger_bg
                    })
                    .hover(|s| s.shadow(palette.lift_2()))
                    .active(|s| s.shadow(palette.lift_1()))
                    .border_1()
                    .border_color(if estop_active {
                        rgb(palette.failed)
                    } else {
                        danger_border
                    })
                    .shadow(palette.lift_1())
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if estop_active {
                        rgb(palette.bg)
                    } else {
                        danger_fg
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, _| {
                        if this.surface_state.can_mutate() {
                            this.backend.toggle_bots_estop(!estop_active);
                        }
                    }))
                    .child(if estop_active {
                        "⊘ 전체 정지 해제"
                    } else {
                        "■ 전체 정지"
                    }),
            );

        let header_pad_left = if self.show_sidebar || crate::theme::TRAFFIC_LIGHT_INSET_PX == 0.0 {
            16.0
        } else {
            crate::theme::TRAFFIC_LIGHT_INSET_PX + 4.0
        };
        div()
            .h(px(TOP_HEADER_HEIGHT_PX))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S3U))
            .pl(px(header_pad_left))
            .pr(px(space::S4U))
            .bg(rgb(palette.surface_card))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .child(left)
            .child(right)
    }

    fn render_server_error_banner(
        &self,
        err: &str,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (action_bg, action_fg) = primary_action_style(palette, true);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .px(px(space::S3_5U))
            .py(px(space::legacy::PX7))
            .bg(danger_bg)
            .border_b_1()
            .border_color(danger_border)
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX7))
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(icon_svg(IconName::Alert, 14.0, Hsla::from(danger_fg)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(danger_fg)
                            .child(format!("Desk 서버 연결 오류: {err}")),
                    ),
            )
            .child(
                div()
                    .id("retry-server-btn")
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(action_bg)
                    .text_color(action_fg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.server_error = None;
                        this.backend.retry_discovery(this.args.clone());
                        cx.notify();
                    }))
                    .child("다시 연결"),
            )
    }

    fn current_draft_target_key(
        &self,
        cx: &Context<Self>,
    ) -> project_home_starters::DraftTargetKey {
        match self.center_mode {
            CenterMode::Project => self
                .active_project_id
                .clone()
                .map(project_home_starters::DraftTargetKey::Project)
                .unwrap_or(project_home_starters::DraftTargetKey::Home),
            CenterMode::Bots => {
                if let Some(room_id) = self.bots_pane.read(cx).active_room_id() {
                    project_home_starters::DraftTargetKey::Room(room_id.to_string())
                } else if let Some(bot_id) = self.active_bot_id.clone() {
                    project_home_starters::DraftTargetKey::Bot(bot_id)
                } else {
                    project_home_starters::DraftTargetKey::Home
                }
            }
            _ => project_home_starters::DraftTargetKey::Home,
        }
    }

    fn save_active_isolated_draft(&mut self, cx: &mut Context<Self>) {
        let target = self.current_draft_target_key(cx);
        let mut drafts = std::mem::take(&mut self.project_home_drafts);
        let pane = self.thread_pane.read(cx);
        if !pane.composer.is_composing() {
            drafts.save_current(target, &pane.composer, &pane.pending_attachments);
        }
        self.project_home_drafts = drafts;
    }

    fn restore_isolated_draft_for(
        &mut self,
        next: project_home_starters::DraftTargetKey,
        cx: &mut Context<Self>,
    ) {
        let mut drafts = std::mem::take(&mut self.project_home_drafts);
        self.thread_pane.update(cx, |pane, cx| {
            if drafts.restore_target(next, &mut pane.composer, &mut pane.pending_attachments) {
                cx.notify();
            }
        });
        self.project_home_drafts = drafts;
    }

    fn switch_isolated_draft_target(
        &mut self,
        next: project_home_starters::DraftTargetKey,
        cx: &mut Context<Self>,
    ) {
        let mut drafts = std::mem::take(&mut self.project_home_drafts);
        self.thread_pane.update(cx, |pane, cx| {
            if drafts.switch_target(next, &mut pane.composer, &mut pane.pending_attachments) {
                cx.notify();
            }
        });
        self.project_home_drafts = drafts;
    }

    fn set_target_suggestion(
        &mut self,
        target: project_home_confirm::PreSendTargetKind,
        display_name: String,
        reason: String,
    ) {
        if let Some(existing) = self.pending_target_suggestion.as_mut() {
            existing.replace(target, display_name, reason);
        } else {
            self.pending_target_suggestion = Some(project_home_confirm::TargetSuggestion::new(
                target,
                display_name,
                reason,
            ));
        }
    }

    fn apply_target_suggestion(&mut self, cx: &mut Context<Self>) {
        let Some(suggestion) = self.pending_target_suggestion.take() else {
            return;
        };
        if !suggestion.is_active() {
            return;
        }
        match suggestion.suggested_target {
            project_home_confirm::PreSendTargetKind::HomeGeneral => {
                *self
                    .home_project_target_slot
                    .lock()
                    .expect("home_project_target") = None;
            }
            project_home_confirm::PreSendTargetKind::ProjectPm { project_id, .. } => {
                if let Some(project) = self.projects.iter().find(|p| p.id == project_id) {
                    *self
                        .home_project_target_slot
                        .lock()
                        .expect("home_project_target") =
                        Some(ui_components::home_project_request::HomeProjectTarget {
                            project_id: project.id.clone(),
                            project_name: project.name.clone(),
                            target_epoch: self.project_target_epochs.get(&project.id).cloned(),
                        });
                }
            }
            project_home_confirm::PreSendTargetKind::PersonalBot { bot_id } => {
                let _ = self.backend.ui_tx.try_send(BackendMsg::SelectBot(bot_id));
            }
            project_home_confirm::PreSendTargetKind::GroupRoom { room_id } => {
                let _ = self.backend.ui_tx.try_send(BackendMsg::SelectRoom(room_id));
            }
        }
        self.pending_thread_focus = true;
        cx.notify();
    }

    fn dismiss_target_suggestion(&mut self, cx: &mut Context<Self>) {
        if let Some(suggestion) = self.pending_target_suggestion.as_mut() {
            suggestion.dismiss();
            cx.notify();
        }
    }

    fn handle_project_home_starter_click(
        &mut self,
        starter: &'static project_home_starters::StarterCardSpec,
        cx: &mut Context<Self>,
    ) {
        let target = self.current_draft_target_key(cx);
        let mut undo_slot = self.starter_undo_snapshot.take();
        let outcome = self.thread_pane.update(cx, |pane, cx| {
            let outcome = project_home_starters::handle_starter_tap(
                target,
                starter,
                &mut pane.composer,
                &pane.pending_attachments,
                &mut undo_slot,
            );
            if matches!(
                outcome,
                project_home_starters::StarterTapOutcome::AppliedDirectly
            ) {
                cx.notify();
            }
            outcome
        });
        self.starter_undo_snapshot = undo_slot;
        match outcome {
            project_home_starters::StarterTapOutcome::OpenProjectPicker => {
                self.pick_project(ProjectPicker::Switch, cx);
            }
            project_home_starters::StarterTapOutcome::BlockedByImeComposition => {
                self.action_notice = Some((
                    "한글 조합을 마친 뒤 예시를 선택해 주세요.".to_string(),
                    false,
                ));
                cx.notify();
            }
            project_home_starters::StarterTapOutcome::AppliedDirectly => {
                self.pending_thread_focus = true;
                cx.notify();
            }
            project_home_starters::StarterTapOutcome::NeedsProtectionConfirm(pending) => {
                self.pending_starter_prompt = Some(pending);
                self.pending_starter_modal_focus = true;
                cx.notify();
            }
        }
    }

    fn resolve_project_home_starter_modal(
        &mut self,
        mode: Option<project_home_starters::StarterResolutionMode>,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_starter_prompt.take() else {
            return;
        };
        if let Some(resolution) = mode {
            let mut undo_slot = self.starter_undo_snapshot.take();
            let applied = self.thread_pane.update(cx, |pane, cx| {
                let ok = project_home_starters::resolve_pending_starter(
                    &pending,
                    resolution,
                    &mut pane.composer,
                    &pane.pending_attachments,
                    &mut undo_slot,
                );
                if ok {
                    cx.notify();
                }
                ok
            });
            self.starter_undo_snapshot = undo_slot;
            if applied {
                self.pending_thread_focus = true;
            }
        } else {
            self.schedule_workspace_focus();
        }
        cx.notify();
    }

    fn undo_project_home_starter(&mut self, cx: &mut Context<Self>) {
        let target = self.current_draft_target_key(cx);
        let mut undo_slot = self.starter_undo_snapshot.take();
        let undone = self.thread_pane.update(cx, |pane, cx| {
            let ok = project_home_starters::undo_last_starter_apply(
                &target,
                &mut pane.composer,
                &mut undo_slot,
            );
            if ok {
                cx.notify();
            }
            ok
        });
        self.starter_undo_snapshot = undo_slot;
        if undone {
            self.pending_thread_focus = true;
            cx.notify();
        }
    }

    fn home_resume_session_hint(
        &self,
        cx: &Context<Self>,
    ) -> Option<project_home_starters::ResumeSessionHint> {
        let sessions = &self.task_pane.read(cx).sessions;
        let orch_id = self.orchestrator_session_id.as_deref();
        let picked = sessions
            .iter()
            .find(|s| {
                Some(s.id.as_str()) != orch_id
                    && matches!(
                        s.status.as_str(),
                        "running" | "waiting_approval" | "waiting_input" | "paused" | "failed"
                    )
            })
            .or_else(|| sessions.iter().find(|s| Some(s.id.as_str()) != orch_id))?;
        let project_label = picked
            .project_id
            .as_deref()
            .and_then(|pid| self.projects.iter().find(|p| p.id == pid))
            .map(|p| p.name.as_str())
            .unwrap_or("최근 대화");
        let title = if picked.title.trim().is_empty() {
            "최근 대화 이어가기".to_string()
        } else {
            picked.title.clone()
        };
        Some(project_home_starters::ResumeSessionHint {
            session_id: picked.id.clone(),
            title,
            subtitle: format!("{project_label} · {}", picked.status),
        })
    }

    fn render_bots_pre_send_strip(
        &self,
        workspace_width: f32,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let bots_pane = self.bots_pane.read(cx);
        let summary = if let Some(room_id) = bots_pane.active_room_id() {
            let room = self.rooms_snapshot.iter().find(|r| r.room_id == room_id)?;
            let readers = room
                .member_bot_ids()
                .into_iter()
                .map(|member_id| {
                    bots_pane
                        .bots()
                        .iter()
                        .find(|b| b.bot_id == member_id)
                        .map(|b| display_bot_title(b).to_string())
                        .unwrap_or(member_id)
                })
                .collect();
            let replier = bots_pane.room_reply_target_label(room);
            project_home_confirm::build_group_room_target_summary(
                &room.room_id,
                &room.name,
                readers,
                replier,
            )
        } else if let Some(bot_id) = self.active_bot_id.as_deref() {
            let bot = bots_pane.bots().iter().find(|b| b.bot_id == bot_id)?;
            project_home_confirm::build_personal_bot_target_summary(
                &bot.bot_id,
                display_bot_title(bot),
                &bot.role,
            )
        } else {
            return None;
        };
        let readiness = project_home_confirm::evaluate_pre_send_readiness(
            self.surface_state.connection.connected,
            self.surface_state.can_start_work(),
            self.bots_estop,
            &summary,
        );
        Some(project_home_confirm::render_pre_send_target_bar(
            &summary,
            readiness,
            None,
            workspace_width,
            false,
            palette,
            project_home_confirm::PreSendBarCallbacks {
                on_change_target: None,
                on_clear_target: None,
                on_toggle_evidence_panel: None,
                on_apply_suggestion: None,
                on_dismiss_suggestion: None,
            },
        ))
    }

    fn render_home_body(
        &self,
        palette: &'static ThemePalette,
        confirm_count: usize,
        workspace_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(palette.bg));

        if let Some(dest) = self.connection_mode.remote_destination() {
            col = col.child(render_vm_runtime_notice(
                "홈 조정",
                dest,
                self.surface_state.host_mode.mode,
                palette,
            ));
        }

        if !self.projects.is_empty() || confirm_count > 0 {
            let mut pills = div()
                .w_full()
                .flex_shrink_0()
                .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(space::S2U));

            for (ix, project) in self.projects.iter().take(2).enumerate() {
                let pid = project.id.clone();
                let sidebar_item = ProjectSidebarItem {
                    id: project.id.clone(),
                    name: project.name.clone(),
                    branch: project.branch.clone(),
                    working_count: project.working_count,
                    merge_ready_count: project.merge_ready_count,
                    pending_confirm_count: project.pending_confirm_count,
                    held: project.held,
                    tasks: Vec::new(),
                };
                let live_badge = project_live_status_badge(&sidebar_item);
                let (dot_color, status_text, status_tone) = match live_badge {
                    Some(b) => (rgb(palette.tone_hex(b.tone)), b.label, Some(b.tone)),
                    None => (rgb(palette.idle), "대기".to_string(), None),
                };

                let mut card = div()
                    .id(("home-project-pill", ix))
                    .min_w_0()
                    .max_w_full()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .px(px(space::legacy::PX11))
                    .py(px(6.5))
                    .rounded(px(11.0))
                    .bg(rgb(palette.s1))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .shadow(palette.lift_1())
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, _| {
                        let _ = this
                            .backend
                            .ui_tx
                            .try_send(BackendMsg::SelectProject(pid.clone()));
                    }))
                    .child(icon_svg(
                        IconName::Folder,
                        13.0,
                        Hsla::from(rgb(palette.fg3)),
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .min_w_0()
                            .truncate()
                            .child(project.name.clone()),
                    );

                card = if let Some(tone) = status_tone {
                    let (fg, bg, border) = palette.badge_colors(tone);
                    card.child(
                        div()
                            .px(px(6.5))
                            .py(px(1.5))
                            .rounded_full()
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(status_text),
                    )
                } else {
                    card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.5))
                            .pl(px(space::S0_5U))
                            .child(div().size(px(5.5)).rounded_full().bg(dot_color))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg4))
                                    .whitespace_nowrap()
                                    .child(status_text),
                            ),
                    )
                };

                pills = pills.child(card);
            }
            pills = pills.child(
                ui_components::render_secondary_button(
                    "home-switch-project",
                    format!("프로젝트 전환 · {}개", self.projects.len()),
                    palette,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.pick_project(ProjectPicker::Switch, cx)),
                ),
            );

            if confirm_count > 0 {
                let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
                pills = pills.child(
                    div()
                        .id("home-summary-confirm-pill")
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX5))
                        .px(px(space::legacy::PX11))
                        .py(px(6.5))
                        .rounded(px(11.0))
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .shadow(palette.lift_1())
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_session_submode(CenterMode::Confirm, window, cx);
                        }))
                        .child(format!("⚠ 확인 {confirm_count}건 →")),
                );
            }

            col = col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px_6()
                    .pt(px(space::S3_5U))
                    .pb(px(space::S1U))
                    .flex()
                    .justify_center()
                    .child(pills),
            );
        }

        let recipient = self
            .home_project_target_slot
            .lock()
            .expect("home_project_target")
            .clone();
        let recipient_stale = recipient.as_ref().is_some_and(|target| {
            self.project_target_epochs.get(&target.project_id) != target.target_epoch.as_ref()
                || !self.has_project(&target.project_id)
        });
        let home_summary =
            project_home_confirm::build_home_target_summary(recipient.as_ref().map(|target| {
                (
                    target.project_id.as_str(),
                    target.project_name.as_str(),
                    recipient_stale,
                )
            }));
        let home_readiness = project_home_confirm::evaluate_pre_send_readiness(
            self.surface_state.connection.connected,
            self.surface_state.can_start_work(),
            self.bots_estop,
            &home_summary,
        );
        let evidence_open = self.right_panel.diff_open && self.right_panel.image_preview.is_none();
        let app_change_home = cx.entity();
        let app_clear_home = cx.entity();
        let app_panel_home = cx.entity();
        let app_apply_sugg = cx.entity();
        let app_dismiss_sugg = cx.entity();
        col = col.child(project_home_confirm::render_pre_send_target_bar(
            &home_summary,
            home_readiness,
            self.pending_target_suggestion.as_ref(),
            workspace_width,
            evidence_open,
            palette,
            project_home_confirm::PreSendBarCallbacks {
                on_change_target: (!self.projects.is_empty()).then(|| {
                    Arc::new(move |_: &mut Window, cx: &mut App| {
                        app_change_home.update(cx, |this, cx| {
                            this.pick_project(ProjectPicker::Recipient, cx);
                        });
                    }) as project_home_confirm::PreSendWindowAction
                }),
                on_clear_target: Some(Arc::new(move |_, cx| {
                    app_clear_home.update(cx, |this, cx| {
                        *this
                            .home_project_target_slot
                            .lock()
                            .expect("home_project_target") = None;
                        cx.notify();
                    });
                })),
                on_toggle_evidence_panel: Some(Arc::new(move |window, cx| {
                    app_panel_home.update(cx, |this, cx| {
                        this.toggle_diff_pane(window, cx);
                    });
                })),
                on_apply_suggestion: Some(Arc::new(move |_, cx| {
                    app_apply_sugg.update(cx, |this, cx| {
                        this.apply_target_suggestion(cx);
                    });
                })),
                on_dismiss_suggestion: Some(Arc::new(move |_, cx| {
                    app_dismiss_sugg.update(cx, |this, cx| {
                        this.dismiss_target_suggestion(cx);
                    });
                })),
            },
        ));
        if !self.projects.is_empty() || recipient.is_some() {
            let label = match &recipient {
                Some(target)
                    if self.project_target_epochs.get(&target.project_id)
                        != target.target_epoch.as_ref()
                        || !self.has_project(&target.project_id) =>
                {
                    format!("다시 선택하세요 · {}", target.project_name)
                }
                Some(target) => target.project_name.clone(),
                None => "홈 전체".to_owned(),
            };
            let target_bar = div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child("받는 곳"),
                )
                .child(
                    ui_components::render_secondary_button_frame("home-pick-recipient", palette)
                        .min_w_0()
                        .flex_1()
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .child("변경")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_project(ProjectPicker::Recipient, cx);
                        })),
                )
                .child(
                    ui_components::render_secondary_button(
                        "home-add-project",
                        "프로젝트 추가",
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, _| {
                        let _ = this.backend.ui_tx.try_send(BackendMsg::OpenAddProjectModal);
                    })),
                );
            col = col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(theme::space::S6U))
                    .pt(px(theme::space::S1U))
                    .pb(px(theme::space::S1U))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                            .child(target_bar),
                    ),
            );
        }

        let confirm_tx = self.backend.ui_tx.clone();
        let dismiss_tx = self.backend.ui_tx.clone();
        let open_tx = self.backend.ui_tx.clone();
        if let Some(status_card) =
            ui_components::home_project_request::render_home_project_request_card(
                &self.home_project_request_state,
                palette,
                Arc::new(move |pid| {
                    let _ = confirm_tx.try_send(BackendMsg::ConfirmHomeProjectCandidate(pid));
                }),
                Arc::new(move || {
                    let _ = dismiss_tx.try_send(BackendMsg::DismissHomeProjectRequest);
                }),
                Arc::new(move |pid| {
                    let _ = open_tx.try_send(BackendMsg::SelectProject(pid));
                }),
            )
        {
            col = col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(theme::space::S6U))
                    .pt(px(theme::space::S1U))
                    .pb(px(theme::space::S1U))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(THREAD_READING_MAX_WIDTH_PX))
                            .child(status_card),
                    ),
            );
        }

        let show_home_starters = {
            let thread = self.thread_pane.read(cx);
            !thread.loading && thread.items.is_empty()
        };
        if show_home_starters {
            let resume_hint = self.home_resume_session_hint(cx);
            let app_starter = cx.entity();
            let app_resume = cx.entity();
            let app_undo = cx.entity();
            col = col.child(project_home_starters::render_home_starter_surface(
                workspace_width,
                resume_hint.as_ref(),
                self.starter_undo_snapshot.as_ref(),
                palette,
                project_home_starters::StarterSurfaceCallbacks {
                    on_select_starter: Arc::new(move |starter, _, cx| {
                        app_starter.update(cx, |this, cx| {
                            this.handle_project_home_starter_click(starter, cx);
                        });
                    }),
                    on_resume_session: Some(Arc::new(move |sid, _, cx| {
                        app_resume.update(cx, |this, cx| {
                            this.select_session(sid, cx);
                        });
                    })),
                    on_undo_starter: Some(Arc::new(move |_, cx| {
                        app_undo.update(cx, |this, cx| {
                            this.undo_project_home_starter(cx);
                        });
                    })),
                },
            ));
        }

        col.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(self.thread_pane.clone()),
        )
    }

    fn render_workspace_empty_body(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let has_projects = !self.projects.is_empty();
        let ui_tx = self.backend.ui_tx.clone();
        let app = cx.entity();
        render_workspace_empty_surface(
            has_projects,
            palette,
            Some(Arc::new(move |_, _| {
                let _ = ui_tx.try_send(BackendMsg::OpenAddProjectModal);
            })),
            Some(Arc::new(move |window, cx| {
                app.update(cx, |this, cx| {
                    this.begin_new_project_task(None, Some(window), cx);
                });
            })),
        )
    }

    fn select_session(&mut self, sid: String, cx: &mut Context<Self>) {
        self.project_overview = None;
        self.new_task_draft_mode = false;
        *self.draft_project_slot.lock().expect("draft_project") = None;
        *self.draft_model_slot.lock().expect("draft_model") = None;
        let changed = self.active_session_id.as_deref() != Some(sid.as_str());
        self.active_session_id = Some(sid.clone());
        *self.session_slot.lock().expect("sid") = Some(sid.clone());
        if changed {
            self.load_session_surfaces(&sid, cx);
        } else {
            let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
            self.backend.request_thread(sid.clone(), t_gen);
        }
        if self.orchestrator_session_id.as_deref() == Some(sid.as_str()) {
            self.center_mode = CenterMode::Home;
            self.last_workspace_mode = CenterMode::Home;
        } else if let Some(proj_id) = self
            .task_pane
            .read(cx)
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .and_then(|s| s.project_id.clone())
        {
            self.active_project_id = Some(proj_id.clone());
            self.sync_self_improvement_project_scope();
            self.center_mode = CenterMode::Project;
            self.last_workspace_mode = CenterMode::Project;
            self.project_tab = ProjectTab::Chat;
            self.task_pane.update(cx, |pane, _| {
                pane.collapsed_projects.remove(&proj_id);
            });
        } else if matches!(
            self.center_mode,
            CenterMode::Setup
                | CenterMode::WorkspaceEmpty
                | CenterMode::Confirm
                | CenterMode::Bots
                | CenterMode::Connections
                | CenterMode::AgentConfig
                | CenterMode::Schedule
                | CenterMode::HealthStudio
                | CenterMode::Reports
                | CenterMode::Settings
        ) {
            self.center_mode = CenterMode::Home;
            self.last_workspace_mode = CenterMode::Home;
        }
        self.sync_sidebar_projects(cx);
        self.sync_thread_pending_approvals(cx);
        self.sync_sidebar_selection(cx);
        self.sync_thread_model_picker(cx);
        self.backend
            .refresh_mcp_preview(self.active_project_id.clone(), None);
        self.sync_thread_resumable_session(cx);
        self.sync_thread_side_chat_context(cx);
        self.refresh_thread_slash_commands(cx);
        cx.notify();
    }

    fn open_project_archive(&mut self, cx: &mut Context<Self>) {
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        let load = project_archive_entries(
            self.backend.clone(),
            pid.clone(),
            self.backend.connection_generation(),
        );
        if self.open_directory(
            "보관함 · 읽기 전용 대화",
            Vec::new(),
            move |this, id, _, cx| {
                if this.center_mode == CenterMode::Project
                    && this.active_project_id.as_ref() == Some(&pid)
                    && this.has_project(&pid)
                {
                    this.search_return_focus = None;
                    this.project_tab = ProjectTab::Chat;
                    this.select_session(id.to_owned(), cx);
                    this.thread_pane.update(cx, |pane, cx| {
                        pane.archive_project_id = Some(pid.clone());
                        pane.session_archived = true;
                        cx.notify();
                    });
                }
            },
            cx,
        ) {
            self.global_search_modal
                .update(cx, |modal, cx| modal.load_directory(load, cx));
        }
    }

    fn render_project_archive_button(
        &self,
        id: &'static str,
        palette: &'static ThemePalette,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        ui_components::render_secondary_button(id, "보관함", palette)
            .tab_index(0)
            .focus(|s| s.border_color(palette.active_border()))
            .on_click(cx.listener(|this, _, _, cx| this.open_project_archive(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.open_project_archive(cx);
                    cx.stop_propagation();
                }
            }))
    }

    fn show_project_detail(&mut self, detail: ProjectDetail, cx: &mut Context<Self>) {
        let Some(id) = self.active_project_id.clone() else {
            return;
        };
        if detail == ProjectDetail::Connections && self.surface_state.connection.connected {
            self.backend.refresh_github_connection();
        }
        self.project_overview = Some((id, detail));
        self.project_overview_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn render_project_overview(
        &self,
        project: &ProjectOverview,
        detail: ProjectDetail,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let settings = self.settings_pane.read(cx);
        let source = settings.projects.iter().find(|p| p.id == project.id);
        let mut body = div()
            .w_full()
            .min_w_0()
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .text_size(px(type_scale::BODY))
            .text_color(rgb(palette.fg))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(project.name.clone()),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_color(rgb(palette.fg2))
                    .child(source.map(|p| p.path.clone()).unwrap_or_default()),
            );
        if !self.surface_state.connection.connected {
            body = body.child("오프라인 · 마지막으로 받은 정보입니다.");
        }
        if detail == ProjectDetail::Overview || detail == ProjectDetail::Manager {
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(
                        ui_components::render_secondary_button(
                            "overview-tasks",
                            format!(
                                "작업과 PR · 진행 {} · 병합 준비 {}",
                                project.working_count, project.merge_ready_count
                            ),
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.project_overview = None;
                            this.project_tab = ProjectTab::TasksPr;
                            cx.notify();
                        })),
                    )
                    .child(self.render_project_archive_button("overview-archive", palette, cx))
                    .child(
                        ui_components::render_secondary_button(
                            "overview-vision",
                            "프로젝트 비전",
                            palette,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_session_submode(CenterMode::FactoryIncidents, window, cx);
                            this.factory_incidents_pane.update(cx, |pane, cx| {
                                pane.set_tab(
                                    crate::factory_incidents_pane::FactoryIncidentsTab::Vision,
                                    cx,
                                );
                            });
                        })),
                    ),
            );
        }
        match detail {
            ProjectDetail::Overview => {
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S2U))
                        .child(
                            ui_components::render_secondary_button(
                                "overview-calendar",
                                "일정 보기",
                                palette,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.switch_session_submode(CenterMode::Schedule, window, cx);
                                },
                            )),
                        )
                        .child(
                            ui_components::render_secondary_button(
                                "overview-ideas",
                                "생각 정리",
                                palette,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.switch_session_submode(
                                        CenterMode::StudiosThink,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        ),
                );
            }
            ProjectDetail::Environment => {
                if let Some(p) = source {
                    let pid = p.id.clone();
                    body = body
                        .child("새 세션 기본값")
                        .child(format!(
                            "기본 제공자 · {}",
                            p.default_provider.as_deref().unwrap_or("기본값")
                        ))
                        .child(format!(
                            "기본 모델 · {}",
                            p.default_model.as_deref().unwrap_or("기본값")
                        ))
                        .child(format!(
                            "실행 권한 · {}",
                            p.autonomy.as_deref().unwrap_or("기본값")
                        ))
                        .child(
                            ui_components::render_secondary_button(
                                "overview-environment",
                                "프로젝트 환경 편집",
                                palette,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.open_project_environment(&pid, cx);
                                },
                            )),
                        );
                }
            }
            ProjectDetail::Connections => {
                let repository = source
                    .and_then(|p| p.github.as_ref())
                    .map(|repo| format!("{}/{} · {}", repo.owner, repo.repo, repo.default_branch))
                    .unwrap_or_else(|| "연결된 저장소 없음".to_owned());
                let auth = match settings.github_connection.as_ref() {
                    Some(gh) if gh.connected => gh.effective_login().unwrap_or("연결됨"),
                    Some(_) => "미연결",
                    None => "상태 확인 전",
                };
                body = body
                    .child("프로젝트 연결")
                    .child(format!("GitHub · {repository}"))
                    .child(format!("GitHub CLI · {auth}"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::S2U))
                            .child(
                                ui_components::render_secondary_button(
                                    "overview-github",
                                    "다시 확인",
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, _| {
                                        this.backend.refresh_github_connection();
                                    },
                                )),
                            )
                            .child(
                                ui_components::render_secondary_button(
                                    "overview-mcp",
                                    "MCP 서버와 도구 관리",
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.navigate_to_settings(None, cx);
                                        this.choose_settings_page(SettingsPage::Connections, cx);
                                    },
                                )),
                            )
                            .child(
                                ui_components::render_secondary_button(
                                    "overview-channels",
                                    "메일과 메신저 연결",
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.switch_session_submode(
                                            CenterMode::Connections,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            ),
                    );
                if let Some((message, true)) = &settings.notice {
                    body = body.child(message.clone());
                }
            }
            ProjectDetail::Manager => {
                let sessions = self
                    .global_search_modal
                    .read(cx)
                    .project_pm_sessions(&project.id);
                if sessions.is_empty() {
                    body = body.child("진행 중인 담당 PM 대화가 없습니다.");
                }
                for session in sessions {
                    body = body.child(
                        ui_components::render_secondary_button_frame(
                            SharedString::from(format!("overview-pm-{}", session.id)),
                            palette,
                        )
                        .max_w_full()
                        .child(div().min_w_0().truncate().child(session.title))
                        .child(session.detail)
                        .on_click(cx.listener(move |this, _, _, _| {
                            let _ = this
                                .backend
                                .ui_tx
                                .try_send(BackendMsg::SelectSession(session.id.clone()));
                        })),
                    );
                }
                body = body.child(
                    ui_components::render_secondary_button(
                        "overview-pm-model",
                        "요청의 기본 모델 설정",
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate_to_settings(Some(SettingsTab::Models), cx);
                    })),
                );
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(render_block_scroll_viewport(
                "project-overview-scroll",
                &self.project_overview_scroll,
                body,
            ))
    }

    fn render_project_body(
        &self,
        palette: &'static ThemePalette,
        workspace_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let project = self.active_project().cloned();
        let task_count = project.as_ref().map(|p| p.tasks.len()).unwrap_or(0);
        let can_start = self.surface_state.can_start_work();
        let (action_bg, action_fg) = primary_action_style(palette, can_start);
        let active_tab = match self.project_tab {
            ProjectTab::Chat => project_header_bar::ProjectHeaderTab::Chat,
            ProjectTab::TasksPr => project_header_bar::ProjectHeaderTab::TasksPr,
            ProjectTab::Qa => project_header_bar::ProjectHeaderTab::Qa,
        };
        let project_id = project.as_ref().map(|p| p.id.clone());
        let custom_workflow_count = project_id
            .as_deref()
            .and_then(|pid| self.af_compositions_by_project.get(pid))
            .map(|c| c.customs.len())
            .unwrap_or(0);
        let tab_bar = project_header_bar::render_project_header_tab_bar(
            project_header_bar::ProjectHeaderBarProps {
                palette,
                active_tab,
                task_count,
                branch: project.as_ref().and_then(|p| p.branch.as_deref()),
                custom_workflow_count,
                has_project: project_id.is_some(),
                can_start_work: can_start,
            },
            project_header_bar::ProjectHeaderBarActions {
                on_chat: Box::new(cx.listener(|this, _, window, cx| {
                    this.project_overview = None;
                    this.project_tab = ProjectTab::Chat;
                    this.thread_pane.read(cx).focus_handle.focus(window);
                    cx.notify();
                })),
                on_tasks_pr: Box::new(cx.listener(|this, _, _, cx| {
                    this.project_overview = None;
                    this.project_tab = ProjectTab::TasksPr;
                    cx.notify();
                })),
                on_qa: Box::new(cx.listener(|this, _, _, cx| {
                    this.project_overview = None;
                    this.project_tab = ProjectTab::Qa;
                    let pid = this.active_project_id.clone();
                    let run = this.active_qa_run.clone().or_else(|| {
                        this.active_project()
                            .and_then(|p| p.tasks.iter().find_map(|t| t.af_run.clone()))
                    });
                    let pr_sha = run
                        .as_deref()
                        .and_then(|r| this.pr_sha_by_run.get(r).cloned());
                    this.qa_pane.update(cx, |pane, cx| {
                        pane.set_context(pid.clone(), run.clone(), pr_sha, cx);
                    });
                    this.ensure_qa_hydrated(pid, run);
                    cx.notify();
                })),
                on_factory: Box::new(cx.listener(|this, _, window, cx| {
                    this.switch_session_submode(CenterMode::FactoryIncidents, window, cx);
                })),
                on_workflows: project_id.clone().map(|pid_for_wf| {
                    Box::new(cx.listener(move |this, _, _, cx| {
                        let _ = this
                            .backend
                            .ui_tx
                            .try_send(BackendMsg::OpenAfWorkflowModal {
                                project_id: pid_for_wf.clone(),
                                select_id: None,
                            });
                        cx.notify();
                    })) as _
                }),
                on_new_task: Box::new(cx.listener(|this, _, window, cx| {
                    let pid = this.active_project_id.clone();
                    this.begin_new_project_task(pid, Some(window), cx);
                })),
                on_delete_project: project_id.map(|pid_for_del| {
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.open_project_delete_confirm(&pid_for_del, cx);
                    })) as _
                }),
            },
            None,
        );

        let detail = self
            .project_overview
            .as_ref()
            .filter(|(id, _)| Some(id) == self.active_project_id.as_ref())
            .map(|(_, detail)| *detail);
        let content = match (project.as_ref().zip(detail), self.project_tab) {
            (Some((current, section)), _) => {
                self.render_project_overview(current, section, palette, cx)
            }
            (_, ProjectTab::Chat) => {
                let mut chat_col = div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden();
                if let Some(current_project) = project.as_ref() {
                    let project_summary = project_home_confirm::build_project_target_summary(
                        &current_project.id,
                        &current_project.name,
                        current_project.branch.as_deref(),
                        current_project.held,
                    );
                    let project_readiness = project_home_confirm::evaluate_pre_send_readiness(
                        self.surface_state.connection.connected,
                        self.surface_state.can_start_work(),
                        self.bots_estop,
                        &project_summary,
                    );
                    let evidence_open =
                        self.right_panel.diff_open && self.right_panel.image_preview.is_none();
                    let app_switch_proj = cx.entity();
                    let app_panel_proj = cx.entity();
                    chat_col = chat_col.child(project_home_confirm::render_pre_send_target_bar(
                        &project_summary,
                        project_readiness,
                        None,
                        workspace_width,
                        evidence_open,
                        palette,
                        project_home_confirm::PreSendBarCallbacks {
                            on_change_target: Some(Arc::new(move |_, cx| {
                                app_switch_proj.update(cx, |this, cx| {
                                    this.pick_project(ProjectPicker::Switch, cx);
                                });
                            })),
                            on_clear_target: None,
                            on_toggle_evidence_panel: Some(Arc::new(move |window, cx| {
                                app_panel_proj.update(cx, |this, cx| {
                                    this.toggle_diff_pane(window, cx);
                                });
                            })),
                            on_apply_suggestion: None,
                            on_dismiss_suggestion: None,
                        },
                    ));
                    let show_project_starters = {
                        let thread = self.thread_pane.read(cx);
                        !thread.loading && thread.items.is_empty()
                    };
                    if show_project_starters {
                        let app_starter = cx.entity();
                        let app_undo = cx.entity();
                        chat_col =
                            chat_col.child(project_home_starters::render_project_starter_surface(
                                &current_project.id,
                                &current_project.name,
                                workspace_width,
                                self.starter_undo_snapshot.as_ref(),
                                palette,
                                project_home_starters::StarterSurfaceCallbacks {
                                    on_select_starter: Arc::new(move |starter, _, cx| {
                                        app_starter.update(cx, |this, cx| {
                                            this.handle_project_home_starter_click(starter, cx);
                                        });
                                    }),
                                    on_resume_session: None,
                                    on_undo_starter: Some(Arc::new(move |_, cx| {
                                        app_undo.update(cx, |this, cx| {
                                            this.undo_project_home_starter(cx);
                                        });
                                    })),
                                },
                            ));
                    }
                }
                chat_col.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(self.thread_pane.clone()),
                )
            }
            (_, ProjectTab::TasksPr) => {
                let project_id_for_tab = project
                    .as_ref()
                    .map(|p| p.id.clone())
                    .or_else(|| self.active_project_id.clone());
                let cached_flows = project_id_for_tab
                    .as_deref()
                    .and_then(|pid| self.af_compositions_by_project.get(pid))
                    .cloned();
                let workflows_strip = project_id_for_tab.clone().map(|pid| {
                    let mut strip = div()
                        .w_full()
                        .flex_shrink_0()
                        .p(px(space::S2_5U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U));

                    let mut flow_list = div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child("작업 흐름"),
                        );

                    if let Some(list) = &cached_flows {
                        for (cidx, item) in list.customs.iter().take(4).enumerate() {
                            let pid_chip = pid.clone();
                            let sel_id = item.id.clone();
                            flow_list = flow_list.child(
                                crate::ui_components::render_custom_flow_chip(
                                    ("project-tasks-custom-flow", cidx),
                                    item.id.clone(),
                                    palette,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        let _ = this.backend.ui_tx.try_send(
                                            BackendMsg::OpenAfWorkflowModal {
                                                project_id: pid_chip.clone(),
                                                select_id: Some(sel_id.clone()),
                                            },
                                        );
                                        cx.notify();
                                    },
                                )),
                            );
                        }
                        if list.customs.is_empty() {
                            flow_list = flow_list.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "내장 흐름 {}종 사용 가능",
                                        list.builtins.len()
                                    )),
                            );
                        }
                    } else {
                        flow_list = flow_list.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child("기본 개발 흐름 외 저장소 흐름을 편집·실행할 수 있습니다."),
                        );
                    }

                    let pid_edit = pid.clone();
                    let pid_start = pid;
                    strip = strip.child(flow_list).child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id("project-tasks-workflows-open")
                                    .px(px(space::legacy::PX9))
                                    .py(px(4.5))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.backend.ui_tx.try_send(
                                            BackendMsg::OpenAfWorkflowModal {
                                                project_id: pid_edit.clone(),
                                                select_id: None,
                                            },
                                        );
                                        cx.notify();
                                    }))
                                    .child("흐름 편집"),
                            )
                            .child(
                                div()
                                    .id("project-tasks-start-run-btn")
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .px(px(space::S2_5U))
                                    .py(px(4.5))
                                    .rounded(px(radius::SM))
                                    .bg(action_bg)
                                    .text_color(action_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.backend.ui_tx.try_send(
                                            BackendMsg::OpenAfStartModal {
                                                project_id: pid_start.clone(),
                                            },
                                        );
                                        cx.notify();
                                    }))
                                    .child(icon_svg(IconName::Plus, 11.0, Hsla::from(action_fg)))
                                    .child("새 작업 시작"),
                            ),
                    );
                    strip
                });

                let tasks = project.map(|p| p.tasks).unwrap_or_default();
                if tasks.is_empty() {
                    let pid_empty_start = project_id_for_tab.clone();
                    let pid_empty_wf = project_id_for_tab;
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(space::S2_5U))
                        .p(px(space::S6U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T13))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("진행 중인 작업이나 PR이 없습니다"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.text_tertiary))
                                .child(
                                    "작업 흐름을 선택해 새 작업을 시작하면 변경 사항과 검증 상태가 이곳에 표시됩니다.",
                                ),
                        )
                        .child(
                            div()
                                .mt(px(space::S1U))
                                .flex()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .id("project-empty-new-task-btn")
                                        .flex()
                                        .items_center()
                                        .gap(px(space::legacy::PX5))
                                        .px(px(space::S3_5U))
                                        .py(px(space::legacy::PX7))
                                        .rounded(px(radius::MD))
                                        .bg(action_bg)
                                        .text_color(action_fg)
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .shadow(palette.lift_1())
                                        .hover(|s| s.shadow(palette.lift_2()))
                                        .active(|s| s.shadow(palette.lift_1()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if let Some(pid) = pid_empty_start.clone() {
                                                let _ = this.backend.ui_tx.try_send(
                                                    BackendMsg::OpenAfStartModal {
                                                        project_id: pid,
                                                    },
                                                );
                                                cx.notify();
                                            } else {
                                                let pid = this.active_project_id.clone();
                                                this.begin_new_project_task(pid, Some(window), cx);
                                            }
                                        }))
                                        .child(icon_svg(IconName::Plus, 12.0, Hsla::from(action_fg)))
                                        .child("새 작업 시작"),
                                )
                                .when_some(pid_empty_wf, |row, pid| {
                                    row.child(
                                        div()
                                            .id("project-empty-workflows-btn")
                                            .px(px(space::S3U))
                                            .py(px(space::legacy::PX7))
                                            .rounded(px(radius::MD))
                                            .bg(rgb(palette.s2))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line2))
                                            .text_color(rgb(palette.fg))
                                            .text_size(px(type_scale::legacy::T12))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.backend.ui_tx.try_send(
                                                    BackendMsg::OpenAfWorkflowModal {
                                                        project_id: pid.clone(),
                                                        select_id: None,
                                                    },
                                                );
                                                cx.notify();
                                            }))
                                            .child("작업 흐름 편집"),
                                    )
                                }),
                        )
                } else {
                    let task_len = tasks.len();
                    let mut grouped = div()
                        .relative()
                        .w_full()
                        .flex_shrink_0()
                        .p(px(space::legacy::PX5))
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .shadow(palette.lift_1())
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U));

                    for (ix, task) in tasks.into_iter().enumerate() {
                        let badge = if task.is_card_state {
                            badge_for_card_state(&task.status_key)
                        } else {
                            badge_for_session_status(&task.status_key)
                        };
                        let pid = task.project_id.clone();
                        let sid = task.session_id.clone();
                        let card_key_for_abort = task.id.clone();
                        let pinned_abort_target = if task.is_card_state {
                            if let Some(run_id) = task.af_run.clone() {
                                Some(AbortTarget::Run {
                                    project: task.project_id.clone(),
                                    run: run_id,
                                })
                            } else {
                                task.af_request_id
                                    .clone()
                                    .map(|request_id| AbortTarget::Request {
                                        project: task.project_id.clone(),
                                        request_id,
                                    })
                            }
                        } else {
                            None
                        };
                        let run_for_qa = task.af_run.clone();
                        let can_abort_row = self.surface_state.can_abort()
                            && pinned_abort_target.is_some()
                            && !matches!(
                                task.status_key.trim().to_ascii_uppercase().as_str(),
                                "CANCELLED" | "DONE" | "COMPLETED"
                            );
                        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
                        let is_selected = self
                            .active_session_id
                            .as_deref()
                            .is_some_and(|active| sid.as_deref() == Some(active));
                        let attach_blocked = if task.is_card_state {
                            self.af_attach_blocked_by_task
                                .get(&(task.project_id.clone(), task.id.clone()))
                                .cloned()
                        } else {
                            None
                        };
                        let has_bottom_divider = ix + 1 < task_len;

                        let mut trailing = div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .flex_shrink_0()
                            .child(status_badge(palette, badge));

                        if let Some(run_id) = run_for_qa {
                            trailing = trailing.child(
                                div()
                                    .id(("project-task-qa-btn", ix))
                                    .px(px(space::S2U))
                                    .py(px(3.5))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let _ = this
                                            .backend
                                            .ui_tx
                                            .try_send(BackendMsg::OpenTaskQa(run_id.clone()));
                                    }))
                                    .child("QA"),
                            );
                        }

                        if can_abort_row && let Some(target) = pinned_abort_target {
                            trailing = trailing.child(
                                div()
                                    .id(("project-task-abort-btn", ix))
                                    .px(px(space::S2U))
                                    .py(px(3.5))
                                    .rounded(px(radius::SM))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(danger_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.surface_state.begin_abort(
                                            &card_key_for_abort,
                                            target.clone(),
                                            now_epoch_ms(),
                                        );
                                        this.backend.post_af_abort(
                                            card_key_for_abort.clone(),
                                            target.clone(),
                                        );
                                        cx.notify();
                                    }))
                                    .child("취소"),
                            );
                        }

                        trailing = trailing.child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.text_tertiary))
                                .child("Diff · PR →"),
                        );

                        grouped = grouped.child(
                            div()
                                .id(("project-task-row", ix))
                                .w_full()
                                .px(px(space::S3U))
                                .py(px(space::legacy::PX11))
                                .rounded(px(radius::LG))
                                .bg(if is_selected {
                                    rgb(palette.s2)
                                } else {
                                    transparent()
                                })
                                .hover(|s| s.bg(rgb(palette.s2)))
                                .active(|s| s.bg(rgb(palette.s3)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S3U))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_task_in_project_drawer(
                                        pid.clone(),
                                        sid.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(space::S1U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::legacy::T13))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.text_primary))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(task.title),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(space::S1_5U))
                                                .text_size(px(type_scale::XS2))
                                                .text_color(rgb(palette.text_tertiary))
                                                .child(task.origin)
                                                .when_some(task.branch_or_worktree, |d, br| {
                                                    d.child("·").child(
                                                        div()
                                                            .font_family(
                                                                crate::theme::MONO_FONT_FAMILY,
                                                            )
                                                            .child(br),
                                                    )
                                                }),
                                        )
                                        .when_some(attach_blocked, |d, blocked| {
                                            let tone = attach_blocked_tone(&blocked.code);
                                            let (fg, bg, border) = palette.badge_colors(tone);
                                            let reason =
                                                desk_protocol::format_attach_blocked_reason(
                                                    &blocked,
                                                );
                                            d.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .mt(px(space::S0_5U))
                                                    .px(px(space::S2U))
                                                    .py(px(space::S1U))
                                                    .rounded(px(radius::SM))
                                                    .bg(bg)
                                                    .border_1()
                                                    .border_color(border)
                                                    .text_size(px(type_scale::XS2))
                                                    .line_height(px(type_scale::LH_XS2))
                                                    .text_color(fg)
                                                    .child(reason),
                                            )
                                        }),
                                )
                                .child(trailing),
                        );
                        if has_bottom_divider {
                            grouped = grouped.child(
                                div().px(px(space::S3U)).w_full().child(
                                    div()
                                        .w_full()
                                        .h(px(border::HAIRLINE))
                                        .bg(rgba(palette.line)),
                                ),
                            );
                        }
                    }

                    let body_col = div()
                        .w_full()
                        .px(px(18.0))
                        .py(px(18.0))
                        .flex()
                        .flex_col()
                        .gap(px(space::S3U))
                        .when_some(workflows_strip, |d, strip| d.child(strip))
                        .child(grouped);

                    let list = render_block_scroll_viewport(
                        "project-tasks-scroll",
                        &self.project_tasks_scroll,
                        body_col,
                    );

                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(list)
                }
            }
            (_, ProjectTab::Qa) => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(self.qa_pane.clone()),
        };

        let mut col = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(tab_bar)
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .px(px(space::S4U))
                    .py(px(space::S1U))
                    .children(
                        [
                            ("project-overview", "개요", ProjectDetail::Overview),
                            (
                                "project-environment",
                                "환경 설정",
                                ProjectDetail::Environment,
                            ),
                            ("project-connections", "연결", ProjectDetail::Connections),
                            ("project-manager", "담당 PM", ProjectDetail::Manager),
                        ]
                        .into_iter()
                        .map(|(id, title, section)| {
                            ui_components::render_pill_toggle_button(
                                id,
                                title,
                                detail == Some(section),
                                palette,
                            )
                            .tab_index(0)
                            .focus(|s| s.border_color(palette.active_border()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_project_detail(section, cx);
                            }))
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        this.show_project_detail(section, cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                        }),
                    )
                    .child(
                        self.render_project_archive_button("project-archive", palette, cx)
                            .track_focus(&self.project_archive_focus),
                    )
                    .child(
                        ui_components::render_secondary_button(
                            "project-switch",
                            "프로젝트 전환",
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_project(ProjectPicker::Switch, cx)
                        })),
                    ),
            );

        if let Some(dest) = self.connection_mode.remote_destination() {
            col = col.child(render_vm_runtime_notice(
                "프로젝트 PM",
                dest,
                self.surface_state.host_mode.mode,
                palette,
            ));
        }

        col.child(content)
    }

    fn render_factory_settings_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let settings = self.factory_settings.as_ref();
        let view_generation = self.quota_connection_generation.load(Ordering::Acquire);
        let enabled = settings.is_some_and(|s| s.enabled);
        let busy = self.factory_settings_busy || settings.is_none();
        let status_label = workflow_progress::factory_setting(settings);
        let status_tone = workflow_progress::factory_setting_tone(settings);
        let status_badge = status_pill(palette, "●", status_label, status_tone).flex_shrink_0();

        let (enable_bg, enable_fg) = primary_action_style(palette, !busy);
        let toggle_button = div()
            .id("settings-toggle-factory")
            .flex_shrink_0()
            .px(px(space::S3U))
            .py(px(space::S1_5U))
            .rounded(px(radius::MD))
            .bg(if enabled {
                rgb(palette.surface_elevated)
            } else {
                enable_bg
            })
            .when(!busy, |d| {
                d.cursor_pointer()
                    .hover(|s| s.shadow(palette.lift_2()))
                    .active(|s| s.shadow(palette.lift_1()))
            })
            .when(busy, |d| d.opacity(0.6))
            .border_1()
            .border_color(if enabled {
                rgba(palette.border_strong)
            } else {
                transparent()
            })
            .shadow(palette.lift_1())
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if enabled {
                rgb(palette.text_primary)
            } else {
                enable_fg
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.factory_settings_busy || this.factory_settings.is_none() {
                    return;
                }
                this.factory_settings_busy =
                    this.backend
                        .update_factory_settings(view_generation, Some(!enabled), None);
                this.factory_settings_error = None;
                cx.notify();
            }))
            .child(if enabled {
                "다크 팩토리 끄기"
            } else {
                "다크 팩토리 켜기"
            });

        let mut card = div()
            .relative()
            .w_full()
            .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
            .flex_shrink_0()
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::S2U))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(type_scale::legacy::T13))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.text_primary))
                                            .child("다크 팩토리"),
                                    )
                                    .child(status_badge),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.text_tertiary))
                                    .child("프로젝트의 자율 작업(소프트웨어·다크 팩토리) 사용 여부를 설정합니다."),
                            ),
                    )
                    .child(toggle_button),
            );

        if let Some(err) = self.factory_settings_error.as_ref() {
            card = card.child(
                div()
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX7))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        card
    }

    fn sync_self_improvement_project_scope(&mut self) {
        let matches_active = match (
            self.active_project_id.as_deref(),
            self.self_improvement_project_state.as_ref(),
        ) {
            (Some(active), Some(state)) => state.project_id == active,
            _ => false,
        };
        if !matches_active {
            self.self_improvement_project_state = None;
        }
        if self
            .self_improvement_settings
            .as_ref()
            .is_some_and(|s| s.enabled)
            && let Some(pid) = self.active_project_id.clone()
        {
            self.backend.refresh_self_improvement_project(pid);
        }
    }

    fn render_self_improvement_settings_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let settings = self.self_improvement_settings.as_ref();
        let view_generation = self.quota_connection_generation.load(Ordering::Acquire);
        let enabled = settings.is_some_and(|s| s.enabled);
        let capture = settings.is_some_and(|s| s.capture_review_lessons);
        let card = crate::ui_components::self_improvement::render_self_improvement_settings_card(
            settings,
            self.self_improvement_settings_busy,
            self.self_improvement_settings_error.as_deref(),
            palette,
            cx.listener(move |this, _, _, cx| {
                if this.self_improvement_settings_busy || this.self_improvement_settings.is_none() {
                    return;
                }
                this.self_improvement_settings_busy = this
                    .backend
                    .update_self_improvement_settings(view_generation, Some(!enabled), None);
                this.self_improvement_settings_error = None;
                cx.notify();
            }),
            cx.listener(move |this, _, _, cx| {
                if this.self_improvement_settings_busy {
                    return;
                }
                this.self_improvement_settings_busy = this
                    .backend
                    .update_self_improvement_settings(view_generation, None, Some(!capture));
                this.self_improvement_settings_error = None;
                cx.notify();
            }),
        );

        let mut wrapper = div()
            .w_full()
            .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(card);

        if enabled
            && let Some(active_pid) = self.active_project_id.as_deref()
            && let Some(project_state) = self
                .self_improvement_project_state
                .as_ref()
                .filter(|state| state.project_id == active_pid)
        {
            let backend_refresh = self.backend.clone();
            let backend_dismiss = self.backend.clone();
            let backend_copy = self.backend.clone();
            let backend_forget = self.backend.clone();
            let pid_refresh = project_state.project_id.clone();
            let pid_dismiss = project_state.project_id.clone();
            let pid_copy = project_state.project_id.clone();
            let pid_forget = project_state.project_id.clone();
            let actions = crate::ui_components::self_improvement::SelfImprovementSectionActions {
                on_refresh: std::rc::Rc::new(move |_, _| {
                    backend_refresh
                        .refresh_self_improvement_proposals(view_generation, pid_refresh.clone());
                }),
                on_dismiss_proposal: std::rc::Rc::new(move |proposal_id, _, _| {
                    backend_dismiss.dismiss_self_improvement_proposal(
                        view_generation,
                        pid_dismiss.clone(),
                        proposal_id,
                    );
                }),
                on_copy_draft: std::rc::Rc::new(move |proposal_id, _, _| {
                    backend_copy.export_self_improvement_proposal(
                        view_generation,
                        pid_copy.clone(),
                        proposal_id,
                    );
                }),
                on_forget_lesson: std::rc::Rc::new(move |lesson_id, _, _| {
                    backend_forget.forget_self_improvement_lesson(
                        view_generation,
                        pid_forget.clone(),
                        lesson_id,
                    );
                }),
            };
            wrapper = wrapper.child(
                crate::ui_components::self_improvement::render_self_improvement_project_section(
                    project_state,
                    palette,
                    &actions,
                ),
            );
        }

        wrapper
    }

    fn render_settings_body(
        &self,
        palette: &'static ThemePalette,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let page = self.settings_page;
        let current = SETTINGS_LINKS
            .iter()
            .find(|link| link.page == page)
            .expect("settings page");
        let mut nav = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .p(px(space::S3U));
        let mut group = "";
        for link in SETTINGS_LINKS {
            if group != link.group {
                group = link.group;
                nav = nav.child(
                    div()
                        .pt(px(space::S3U))
                        .pb(px(space::S1U))
                        .px(px(space::S2U))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(group),
                );
            }
            nav = nav.child(
                div()
                    .id(link.title)
                    .tab_index(0)
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(if page == link.page {
                        palette.action_fg
                    } else {
                        palette.fg
                    }))
                    .when(page == link.page, |d| d.bg(rgb(palette.action_bg)))
                    .when(page != link.page, |d| d.hover(|s| s.bg(rgb(palette.s2))))
                    .focus(|s| s.border_1().border_color(palette.active_border()))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.choose_settings_page(link.page, cx)),
                    )
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                        if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                            this.choose_settings_page(link.page, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(link.title),
            );
        }
        let heading = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S2U))
            .items_center()
            .p(px(space::S3U))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                ui_components::render_secondary_button("settings-back", "돌아가기", palette)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_session_submode(this.last_workspace_mode, window, cx);
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(palette.fg))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} · {}", current.group, current.title)),
            )
            .child(
                ui_components::render_secondary_button("settings-find", "설정 검색", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.find_settings(cx))),
            );
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let theme_label = match self.theme_mode {
            ThemeMode::Dark => "다크 모드",
            ThemeMode::Light => "라이트 모드",
        };
        let estop_active = self.bots_estop;
        let estop_badge = if estop_active {
            status_pill(palette, "●", "중지됨", StatusTone::Failed)
        } else {
            status_pill(palette, "●", "정상", StatusTone::Done)
        };

        let provider_accounts_section =
            (page == SettingsPage::Native(SettingsTab::Models)).then(|| {
                let backend = self.backend.clone();
                let view_generation = self.quota_connection_generation.load(Ordering::Acquire);
                let ui_tx = self.backend.ui_tx.clone();
                let search_tx = self.backend.ui_tx.clone();
                let card = render_provider_accounts_settings_observed_with_search(
                    &self.provider_accounts_state,
                    &self.provider_account_search_state.search_query,
                    palette,
                    move |action| match action {
                        ProviderSettingsAction::OpenSetup => {
                            let _ = ui_tx.try_send(BackendMsg::OpenSetupView);
                        }
                        ProviderSettingsAction::OpenAddAccount => {
                            let _ =
                                ui_tx.try_send(BackendMsg::OpenAddAccountModal(view_generation));
                        }
                        ProviderSettingsAction::ToggleProviderEnabled { id, enabled } => {
                            backend.set_provider_enabled(view_generation, id, enabled);
                        }
                        ProviderSettingsAction::ToggleAccountEnabled { id, enabled } => {
                            backend.toggle_provider_account(view_generation, id, enabled);
                        }
                        ProviderSettingsAction::ReorderAccounts(ids) => {
                            backend.reorder_provider_accounts(view_generation, ids);
                        }
                        ProviderSettingsAction::ProbeAccount(id) => {
                            backend.probe_provider_account(view_generation, id);
                        }
                        ProviderSettingsAction::ShowLoginCommand(id) => {
                            backend.fetch_account_login_command(view_generation, id);
                        }
                        ProviderSettingsAction::CopyLoginCommand(command) => {
                            let _ = ui_tx.try_send(BackendMsg::CopyProviderLoginCommand(command));
                        }
                        ProviderSettingsAction::OpenLoginCommandInTerminal(cmd) => {
                            let _ =
                                ui_tx.try_send(BackendMsg::OpenProviderLoginCommandInTerminal(cmd));
                        }
                        ProviderSettingsAction::DeleteAccount(id) => {
                            backend.delete_provider_account(view_generation, id);
                        }
                        ProviderSettingsAction::DismissLoginCommand => {
                            backend.dismiss_account_login_command(view_generation);
                        }
                        ProviderSettingsAction::PatchFailoverSettings(patch) => {
                            backend.patch_provider_settings(view_generation, patch);
                        }
                        ProviderSettingsAction::TriggerProviderCliUpdate(id) => {
                            backend.trigger_provider_cli_update(view_generation, id);
                        }
                        ProviderSettingsAction::ReinstallAfRoot { provider_id, root } => {
                            backend.reinstall_af_root(view_generation, provider_id, root);
                        }
                        ProviderSettingsAction::ReloadProviderCliUpdate(id) => {
                            backend.reload_provider_cli_update(view_generation, id);
                        }
                    },
                    move |search_action| {
                        let _ =
                            search_tx.try_send(BackendMsg::ProviderAccountSearch(search_action));
                    },
                    None,
                );
                div()
                    .w_full()
                    .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(card)
                    .child(self.provider_account_search_input.clone())
            });

        let connections_card = (page == SettingsPage::Connections).then(|| {
            let channel_chips =
                crate::ui_components::render_connections_channel_chips(palette, None);
            let (conn_bg, conn_fg) = primary_action_style(palette, true);
            div()
                .relative()
                .w_full()
                .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow(palette.lift_1())
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S3U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::legacy::PX3))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::legacy::PX7))
                                        .child(icon_svg(
                                            IconName::Link,
                                            14.0,
                                            Hsla::from(rgb(palette.fg2)),
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::legacy::T13))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.text_primary))
                                                .child("외부 채널 · 소셜 연결"),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .text_color(rgb(palette.text_tertiary))
                                        .child("Slack · Discord · Telegram · Gmail · X · Threads · LinkedIn 연동 및 연결 상태 관리"),
                                ),
                        )
                        .child(
                            div()
                                .id("settings-open-connections")
                                .flex_shrink_0()
                                .px(px(space::S3U))
                                .py(px(6.5))
                                .rounded(px(radius::MD))
                                .bg(conn_bg)
                                .hover(|s| s.shadow(palette.lift_2()))
                                .active(|s| s.shadow(palette.lift_1()))
                                .shadow(palette.lift_1())
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(conn_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.switch_session_submode(CenterMode::Connections, window, cx);
                                }))
                                .child("연결 관리 →"),
                        ),
                )
                .child(channel_chips)
        });

        let shortcuts_card = (page == SettingsPage::Native(SettingsTab::General)).then(|| {
            let shortcut_rows: Vec<(&'static str, String)> = vec![
                (
                    "검색 · 명령",
                    crate::theme::SHORTCUT_SEARCH_HINT.to_string(),
                ),
                (
                    "새 작업 시작",
                    crate::theme::SHORTCUT_NEW_SESSION_HINT.to_string(),
                ),
                (
                    "사이드바 토글",
                    crate::theme::SHORTCUT_SIDEBAR_HINT.to_string(),
                ),
                ("화면 전환", crate::theme::primary_shortcut_hint("1–6")),
                (
                    "복사 · 붙여넣기",
                    format!(
                        "{} / {}",
                        crate::theme::SHORTCUT_COPY_HINT,
                        crate::theme::SHORTCUT_PASTE_HINT
                    ),
                ),
                ("대화 내 찾기", crate::theme::SHORTCUT_FIND_HINT.to_string()),
                ("테마 전환", crate::theme::SHORTCUT_THEME_HINT.to_string()),
                (
                    "웹 콘솔 열기",
                    crate::theme::SHORTCUT_WEB_UI_HINT.to_string(),
                ),
                ("앱 종료", crate::theme::SHORTCUT_QUIT_HINT.to_string()),
            ];
            let mut rows_col = div().w_full().flex().flex_col().gap(px(space::S1U));
            for (label, hint) in shortcut_rows {
                rows_col = rows_col.child(
                    div()
                        .w_full()
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_sunk))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S3U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.text_secondary))
                                .child(label),
                        )
                        .child(crate::theme::kbd_chip(palette, hint)),
                );
            }
            div()
                .relative()
                .w_full()
                .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow(palette.lift_1())
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S3U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::legacy::PX3))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S2U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::legacy::T13))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.text_primary))
                                                .child("키보드 단축키"),
                                        )
                                        .child(crate::theme::neutral_chip(
                                            palette,
                                            crate::theme::ACTIVE_OS_SHORTCUT_LABEL,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .text_color(rgb(palette.text_tertiary))
                                        .child(format!(
                                            "현재 운영체제({}) 기준으로 자동 적용됩니다.",
                                            crate::theme::ACTIVE_OS_SHORTCUT_LABEL
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("settings-open-web-shortcuts")
                                .flex_shrink_0()
                                .px(px(space::S2_5U))
                                .py(px(5.5))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.surface_elevated))
                                .hover(|s| {
                                    s.bg(rgb(palette.surface_popover)).shadow(palette.lift_2())
                                })
                                .active(|s| {
                                    s.bg(rgb(palette.surface_elevated)).shadow(palette.lift_1())
                                })
                                .border_1()
                                .border_color(rgba(palette.border_strong))
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.text_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.choose_settings_page(
                                        SettingsPage::Native(SettingsTab::Shortcuts),
                                        cx,
                                    );
                                }))
                                .child("전체 단축키 보기"),
                        ),
                )
                .child(rows_col)
        });

        let wf_target_project = self
            .active_project_id
            .as_ref()
            .and_then(|pid| self.projects.iter().find(|p| &p.id == pid))
            .or_else(|| self.projects.first())
            .map(|p| (p.id.clone(), p.name.clone()));

        let coding_workflow_card = (page == SettingsPage::Flow).then(|| {
            let can_open = wf_target_project.is_some();
            let subtitle = match &wf_target_project {
                Some((_, name)) => format!("{name} 프로젝트의 작업 흐름 단계와 YAML을 편집합니다."),
                None => "프로젝트를 먼저 추가해 주세요.".to_string(),
            };
            let target_pid = wf_target_project.map(|(id, _)| id);
            div()
                .relative()
                .w_full()
                .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow(palette.lift_1())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T13))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("코딩 작업 흐름"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.text_tertiary))
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .id("settings-open-af-workflow")
                        .flex_shrink_0()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(if can_open {
                            rgb(palette.surface_elevated)
                        } else {
                            rgb(palette.surface_sunk)
                        })
                        .border_1()
                        .border_color(if can_open {
                            rgba(palette.border_strong)
                        } else {
                            rgba(palette.border_subtle)
                        })
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if can_open {
                            rgb(palette.text_primary)
                        } else {
                            rgb(palette.text_disabled)
                        })
                        .when_some(target_pid, |btn, pid| {
                            btn.cursor_pointer()
                                .hover(|s| {
                                    s.bg(rgb(palette.surface_popover)).shadow(palette.lift_2())
                                })
                                .active(|s| {
                                    s.bg(rgb(palette.surface_elevated)).shadow(palette.lift_1())
                                })
                                .shadow(palette.lift_1())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.backend.ui_tx.try_send(
                                        BackendMsg::OpenAfWorkflowModal {
                                            project_id: pid.clone(),
                                            select_id: None,
                                        },
                                    );
                                    cx.notify();
                                }))
                        })
                        .child("작업 흐름 편집"),
                )
        });

        let mobile_pairing_card = (page == SettingsPage::Native(SettingsTab::UpdatesNetwork)).then(|| {
            let mobile_state = self.mobile_pairing_view.read(cx);
            let device_count = mobile_state.network.devices.len();
            let ts_enabled = mobile_state.tailscale.as_ref().is_some_and(|t| t.enabled);
            let status_badge = if device_count > 0 {
                status_pill(
                    palette,
                    "●",
                    format!("연결됨 {device_count}대"),
                    StatusTone::Done,
                )
            } else if ts_enabled {
                status_pill(palette, "●", "Tailscale 활성", StatusTone::Done)
            } else {
                status_pill(palette, "●", "QR 페어링 대기", StatusTone::Idle)
            };
            let (pair_bg, pair_fg) = primary_action_style(palette, true);
            div()
                .relative()
                .w_full()
                .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow(palette.lift_1())
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T13))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child("모바일 기기 연결"),
                                )
                                .child(status_badge),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.text_tertiary))
                                .child("QR 코드 스캔, Tailscale HTTPS 원격 접속, 페어링된 모바일 기기 관리를 엽니다."),
                        ),
                )
                .child(
                    div()
                        .id("settings-open-mobile-pairing")
                        .flex_shrink_0()
                        .px(px(space::S3U))
                        .py(px(6.5))
                        .rounded(px(radius::MD))
                        .bg(pair_bg)
                        .hover(|s| s.shadow(palette.lift_2()))
                        .active(|s| s.shadow(palette.lift_1()))
                        .shadow(palette.lift_1())
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pair_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, _cx| {
                            let _ = this.backend.ui_tx.try_send(BackendMsg::OpenMobilePairing);
                        }))
                        .child("모바일 기기 연결"),
                )
        });

        let reports_card = (page == SettingsPage::Usage).then(|| {
            let (rep_bg, rep_fg) = primary_action_style(palette, true);
            div()
                .relative()
                .w_full()
                .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow(palette.lift_1())
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T13))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("사용량 · 리포트"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.text_tertiary))
                                .child("기간별 토큰·비용 추이, 한도 창, 예산 알림 및 CSV 내보내기"),
                        ),
                )
                .child(
                    div()
                        .id("settings-open-reports")
                        .flex_shrink_0()
                        .px(px(space::S3U))
                        .py(px(6.5))
                        .rounded(px(radius::MD))
                        .bg(rep_bg)
                        .hover(|s| s.shadow(palette.lift_2()))
                        .active(|s| s.shadow(palette.lift_1()))
                        .shadow(palette.lift_1())
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rep_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_session_submode(CenterMode::Reports, window, cx);
                        }))
                        .child("리포트 열기 →"),
                )
        });

        let agent_config_card = (page == SettingsPage::Flow).then(|| {
            let (btn_bg, btn_fg) = primary_action_style(palette, true);
            div()
                .relative()
                .w_full()
                .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow(palette.lift_1())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T13))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("에이전트 구성"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.text_tertiary))
                                .child("CLAUDE.md · AGENTS.md · MCP 서버 · 적용된 설정 · 훅 · 스킬 편집"),
                        ),
                )
                .child(
                    div()
                        .id("settings-open-agent-config")
                        .flex_shrink_0()
                        .px(px(space::S3U))
                        .py(px(space::legacy::PX6_5))
                        .rounded(px(radius::MD))
                        .bg(btn_bg)
                        .shadow(palette.lift_1())
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(btn_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_session_submode(CenterMode::AgentConfig, window, cx);
                        }))
                        .child("구성 편집 →"),
                )
        });

        let mut settings_column = div()
            .flex_1()
            .min_w_0()
            .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .when(!self.surface_state.connection.connected, |body| {
                body.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child("오프라인 · 다시 연결한 뒤 최신 설정을 확인하세요."),
                )
            })
            .children(coding_workflow_card)
            .children(reports_card)
            .children(agent_config_card)
            .children(provider_accounts_section)
            .when(page == SettingsPage::Native(SettingsTab::Models), |body| {
                body.child(
                    ui_components::render_secondary_button(
                        "settings-image-model",
                        "이미지 생성 모델과 품질",
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.choose_settings_page(SettingsPage::Native(SettingsTab::Media), cx);
                    })),
                )
            })
            .children(connections_card)
            .children(mobile_pairing_card)
            .when(page == SettingsPage::Native(SettingsTab::General), |body| {
                body.child(
                    div()
                        .relative()
                        .w_full()
                        .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                        .flex_shrink_0()
                        .p(px(space::S4U))
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .shadow(palette.lift_1())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S3U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::legacy::PX3))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T13))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child("화면 테마"),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .text_color(rgb(palette.text_tertiary))
                                        .child(format!("현재 적용: {theme_label}")),
                                ),
                        )
                        .child(
                            div()
                                .id("settings-toggle-theme")
                                .relative()
                                .px(px(space::S3U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.surface_elevated))
                                .hover(|s| {
                                    s.bg(rgb(palette.surface_popover)).shadow(palette.lift_2())
                                })
                                .active(|s| {
                                    s.bg(rgb(palette.surface_elevated)).shadow(palette.lift_1())
                                })
                                .border_1()
                                .border_color(rgba(palette.border_strong))
                                .shadow(palette.lift_1())
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.text_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_theme(cx);
                                }))
                                .child("테마 전환"),
                        ),
                )
            })
            .when(page == SettingsPage::Bots, |body| {
                body.child(
                    ui_components::render_secondary_button(
                        "settings-bots",
                        "봇 프로필과 색상 관리",
                        palette,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_session_submode(CenterMode::Bots, window, cx);
                    })),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .max_w(px(theme::settings_layout::CARD_MAX_WIDTH_PX))
                        .flex_shrink_0()
                        .p(px(space::S4U))
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .shadow(palette.lift_1())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S3U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S2U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::legacy::T13))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.text_primary))
                                                .child("전체 정지"),
                                        )
                                        .child(estop_badge),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .text_color(rgb(palette.text_tertiary))
                                        .child(
                                            "모든 봇의 자동 실행을 즉시 멈추거나 다시 허용합니다.",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("settings-toggle-estop")
                                .px(px(space::S3U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::MD))
                                .bg(if estop_active {
                                    rgb(palette.surface_elevated)
                                } else {
                                    danger_bg
                                })
                                .hover(|s| s.shadow(palette.lift_2()))
                                .active(|s| s.shadow(palette.lift_1()))
                                .border_1()
                                .border_color(if estop_active {
                                    rgba(palette.border_strong)
                                } else {
                                    danger_border
                                })
                                .shadow(palette.lift_1())
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if estop_active {
                                    rgb(palette.text_primary)
                                } else {
                                    danger_fg
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, _| {
                                    this.backend.toggle_bots_estop(!estop_active);
                                }))
                                .child(if estop_active {
                                    "전체 정지 해제"
                                } else {
                                    "전체 정지"
                                }),
                        ),
                )
            })
            .when(page == SettingsPage::Flow, |body| {
                body.child(self.render_factory_settings_card(palette, cx))
                    .child(self.render_self_improvement_settings_card(palette, cx))
                    .child(
                        ui_components::render_secondary_button(
                            "settings-automations",
                            "자동화와 예약 작업",
                            palette,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_session_submode(CenterMode::Automations, window, cx);
                        })),
                    )
            })
            .when(
                page == SettingsPage::Native(SettingsTab::Environment),
                |body| {
                    body.child(
                        ui_components::render_secondary_button(
                            "settings-project",
                            "프로젝트 선택",
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_project(ProjectPicker::Environment, cx);
                        })),
                    )
                },
            )
            .when(matches!(page, SettingsPage::Native(_)), |body| {
                body.child(self.settings_pane.clone())
            })
            .when(page == SettingsPage::Connections, |body| {
                body.child(self.mcp_marketplace_pane.clone())
            })
            .children(shortcuts_card);
        if let SettingsPage::Native(SettingsTab::General | SettingsTab::UpdatesNetwork) = page {
            let server = self.settings_pane.read(cx).server_version.trim();
            let info = format!(
                "AgentFlow Desk {} · 서버 {} · 프로젝트 {}개",
                env!("CARGO_PKG_VERSION"),
                if server.is_empty() {
                    "버전 확인 불가"
                } else {
                    server
                },
                self.projects.len()
            );
            settings_column = settings_column.child(
                div()
                    .p(px(space::S4U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(if page == SettingsPage::Native(SettingsTab::General) {
                        "앱 정보"
                    } else {
                        "문제 해결 정보"
                    })
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(info.clone()),
                    )
                    .child(
                        ui_components::render_secondary_button(
                            "settings-copy-info",
                            "버전과 프로젝트 수 복사",
                            palette,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(info.clone()));
                        })),
                    ),
            );
        }

        let body_col = div()
            .w_full()
            .px(px(space::S6U))
            .py(px(space::S6U))
            .flex()
            .justify_center()
            .child(settings_column);

        let scroll =
            render_block_scroll_viewport("settings-body-scroll", &self.settings_scroll, body_col);

        let wide = viewport_width >= SIDEBAR_WIDTH_PX * 4.0;
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .track_focus(&self.settings_focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.show_global_search_modal
                    || this.settings_pane.read(cx).active_field.is_some()
                {
                    return;
                }
                if e.keystroke.key == "escape" {
                    this.switch_session_submode(this.last_workspace_mode, window, cx);
                    cx.stop_propagation();
                } else if e.keystroke.key == "f"
                    && crate::theme::is_primary_shortcut_modifier(&e.keystroke.modifiers)
                {
                    this.find_settings(cx);
                    cx.stop_propagation();
                }
            }))
            .child(heading)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .when(wide, |row| {
                        row.child(
                            div()
                                .w(px(SIDEBAR_WIDTH_PX))
                                .flex_shrink_0()
                                .min_h_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .border_r_1()
                                .border_color(rgba(palette.line))
                                .child(render_block_scroll_viewport(
                                    "settings-navigation",
                                    &self.settings_navigation_scroll,
                                    nav,
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(scroll),
                    ),
            )
    }

    fn is_workflow_chat(&self) -> bool {
        self.center_mode == CenterMode::Home
            || (self.center_mode == CenterMode::Project && self.project_tab == ProjectTab::Chat)
    }

    fn selected_workflow(&self) -> Option<workflow_progress::WorkflowProgress<'_>> {
        if !self.is_workflow_chat()
            || !self.surface_state.connection.connected
            || self.new_task_draft_mode
        {
            return None;
        }
        let project = match self.center_mode {
            CenterMode::Project => Some(self.active_project_id.as_deref()?),
            _ => None,
        };
        self.workflow_records
            .for_conversation(self.active_session_id.as_deref()?, project)
    }

    fn inspect_workflow(&mut self, cx: &mut Context<Self>) {
        self.workflow_drawer = if let Some(progress) = self.selected_workflow() {
            let pin = Arc::new(progress.pin());
            self.right_panel.close_image_preview();
            self.right_panel.set_diff_open(false);
            self.diff_manual_override = Some(false);
            use workflow_progress::{FactoryObservation, WorkflowDrawer};
            if let Some(client) = self.backend.current_desk_client() {
                let request = Arc::clone(&pin);
                let read = self.backend.runtime.spawn(async move {
                    match client.get_factory_state(&request.project).await {
                        Ok(state) => FactoryObservation::from_project(state, &request),
                        Err(_) => FactoryObservation::Unavailable,
                    }
                });
                let request = Arc::clone(&pin);
                cx.spawn(async move |this, cx| {
                    let observation = read.await.unwrap_or(FactoryObservation::Unavailable);
                    let _ = this.update(cx, |app, cx| {
                        if app.workflow_drawer.accept_factory(&request, observation) {
                            cx.notify();
                        }
                    });
                })
                .detach();
                WorkflowDrawer::Open(pin, FactoryObservation::Loading)
            } else {
                WorkflowDrawer::Open(pin, FactoryObservation::Unavailable)
            }
        } else {
            workflow_progress::WorkflowDrawer::Unavailable(self.active_session_id.clone())
        };
        cx.notify();
    }

    fn render_mode_body(
        &mut self,
        palette: &'static ThemePalette,
        confirm_count: usize,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.home_mode_active_slot.store(
            self.center_mode == CenterMode::Home && !self.new_task_draft_mode,
            Ordering::Release,
        );
        let mode_workspace_width = available_workspace_width(
            viewport_width,
            if self.show_sidebar {
                SIDEBAR_WIDTH_PX
            } else {
                0.0
            },
        );
        let center = match self.center_mode {
            CenterMode::Home => {
                self.render_home_body(palette, confirm_count, mode_workspace_width, cx)
            }
            CenterMode::Setup => {
                let ui_tx = self.backend.ui_tx.clone();
                render_setup_body(
                    &self.setup_state,
                    &self.setup_scroll,
                    palette,
                    move |action| {
                        let _ = ui_tx.try_send(BackendMsg::SetupUiAction(action));
                    },
                )
            }
            CenterMode::WorkspaceEmpty => self.render_workspace_empty_body(palette, cx),
            CenterMode::Confirm => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.inbox_pane.clone()),
            CenterMode::Project => self.render_project_body(palette, mode_workspace_width, cx),
            CenterMode::Bots => {
                let mut bots_col = div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden();
                if let Some(strip) =
                    self.render_bots_pre_send_strip(mode_workspace_width, palette, cx)
                {
                    bots_col = bots_col.child(strip);
                }
                bots_col.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(self.bots_pane.clone()),
                )
            }
            CenterMode::Connections => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.connections_pane.clone()),
            CenterMode::Schedule => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.schedule_pane.clone()),
            CenterMode::HealthStudio => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.health_studio_pane.clone()),
            CenterMode::Reports => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.reports_pane.clone()),
            CenterMode::Automations => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.automations_pane.clone()),
            CenterMode::FactoryIncidents => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.factory_incidents_pane.clone()),
            CenterMode::StudiosThink => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.studios_think_pane.clone()),
            CenterMode::AgentConfig => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.agent_config_pane.clone()),
            CenterMode::Settings => self.render_settings_body(palette, viewport_width, cx),
        };

        let is_chat_workspace = matches!(
            self.center_mode,
            CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
        );
        let is_bots_view = self.center_mode == CenterMode::Bots
            || (!is_chat_workspace && self.right_panel.browser_in_bots);
        let active_right_panel = self
            .right_panel
            .resolve_active_panel(is_chat_workspace, is_bots_view);
        let show_diff_drawer = active_right_panel == ActiveRightPanel::DiffOrBrowser;

        self.diff_pane.update(cx, |pane, cx| {
            pane.set_inspector_context(show_diff_drawer, self.active_project_id.as_deref(), cx);
        });

        use workflow_progress::WorkflowDrawer;
        let progress = self.selected_workflow();
        let detail = match (&self.workflow_drawer, &progress) {
            (WorkflowDrawer::Open(pin, factory), Some(p))
                if p.matches(pin) && active_right_panel == ActiveRightPanel::None =>
            {
                Some(factory)
            }
            _ => None,
        };
        let unavailable = matches!(&self.workflow_drawer, WorkflowDrawer::Unavailable(sid)
            if self.is_workflow_chat() && sid == &self.active_session_id && progress.is_none());
        let mut center = center;
        if let Some(progress) = progress {
            let pin = progress.pin();
            let summary = workflow_progress::summary(
                &progress,
                palette,
                cx.listener(move |this, _, _, cx| {
                    if this.selected_workflow().is_some_and(|p| p.matches(&pin)) {
                        this.inspect_workflow(cx);
                    }
                }),
            );
            center = div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(summary)
                .child(center);
            if let Some(factory) = detail {
                let panel = workflow_progress::detail(
                    &progress,
                    self.factory_settings.as_ref(),
                    self.self_improvement_settings.as_ref(),
                    self.factory_stop.read(cx).state(),
                    factory,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.workflow_drawer = WorkflowDrawer::Closed;
                        cx.notify();
                    }),
                );
                let width = available_workspace_width(
                    viewport_width,
                    if self.show_sidebar {
                        SIDEBAR_WIDTH_PX
                    } else {
                        0.0
                    },
                );
                return workflow_progress::with_drawer(center, panel, width);
            }
        }
        if unavailable {
            center = div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(space::S3U))
                        .py(px(space::S1U))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.text_secondary))
                        .child("이 대화에 연결된 실행 기록을 확인할 수 없습니다."),
                )
                .child(center);
        } else {
            self.workflow_drawer = WorkflowDrawer::Closed;
        }

        let workspace_width = available_workspace_width(
            viewport_width,
            if self.show_sidebar {
                SIDEBAR_WIDTH_PX
            } else {
                0.0
            },
        );

        if show_diff_drawer {
            let layout = resolve_right_drawer_layout(workspace_width, DIFF_PANE_WIDTH_PX);
            return wrap_animated_right_drawer(
                center,
                self.diff_pane.clone().into_any_element(),
                layout,
                palette,
                "diff-drawer-slide",
                "diff-drawer-stacked-fade",
                0.72,
            );
        }

        if active_right_panel == ActiveRightPanel::ImagePreview
            && let Some(gallery) = &self.right_panel.image_preview
        {
            let prev_tx = self.backend.ui_tx.clone();
            let next_tx = self.backend.ui_tx.clone();
            let select_tx = self.backend.ui_tx.clone();
            let close_tx = self.backend.ui_tx.clone();
            let preview_panel = render_image_preview_panel(
                gallery,
                palette,
                ImagePreviewPanelCallbacks {
                    on_prev: Arc::new(move || {
                        let _ = prev_tx.try_send(BackendMsg::ImagePreviewPrev);
                    }),
                    on_next: Arc::new(move || {
                        let _ = next_tx.try_send(BackendMsg::ImagePreviewNext);
                    }),
                    on_select: Arc::new(move |ix| {
                        let _ = select_tx.try_send(BackendMsg::ImagePreviewSelect(ix));
                    }),
                    on_close: Arc::new(move || {
                        let _ = close_tx.try_send(BackendMsg::CloseImagePreview);
                    }),
                },
            );
            let layout = resolve_right_drawer_layout(workspace_width, IMAGE_PREVIEW_PANE_WIDTH_PX);
            return wrap_animated_right_drawer(
                center,
                preview_panel.into_any_element(),
                layout,
                palette,
                "image-preview-drawer-slide",
                "image-preview-drawer-stacked-fade",
                0.76,
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(center)
    }

    fn total_working_count(&self) -> usize {
        self.projects.iter().map(|p| p.working_count).sum()
    }

    fn refresh_provider_usage(&mut self, connection: u64, cx: &mut Context<Self>) {
        if self.refreshing_usage {
            return;
        }
        self.refreshing_usage = self
            .backend
            .refresh_all_provider_usage(connection, self.provider_registry.clone());
        cx.notify();
    }

    fn render_status_bar(
        &self,
        palette: &'static ThemePalette,
        confirm_count: usize,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let has_error = self.server_error.is_some() || !self.surface_state.connection.connected;
        let dot_color = if self.bots_estop || self.surface_state.show_quarantine_banner() {
            rgb(palette.failed)
        } else if has_error || self.surface_state.show_boot_hold_banner() {
            rgb(palette.needs)
        } else {
            rgb(palette.done)
        };
        let status_copy = if let Some(dest) = self.connection_mode.remote_destination() {
            if has_error {
                format!("원격 · {dest} (끊김)")
            } else {
                format!("원격 · {dest}")
            }
        } else {
            status_bar_connection_copy(has_error, self.is_standalone_server).to_string()
        };
        let working_count = self.total_working_count();
        let meters = self.provider_accounts_state.status_bar_meters();
        let session_usage = self
            .active_session_id
            .as_deref()
            .and_then(|sid| self.status_bar_session_usage_cache.get(sid));
        let today_usage = self
            .status_bar_today_usage
            .as_ref()
            .map(|(_, totals)| totals);
        let usage_pill = format_status_bar_usage_pill(
            self.center_mode,
            self.active_session_id.as_deref(),
            session_usage,
            today_usage,
            StatusBarWidthTier::from_width(viewport_width),
        );
        let has_unread_dot =
            has_unread_confirm_notifications(confirm_count, &self.inbox_pane.read(cx).open_items);

        let view_generation = self.quota_connection_generation.load(Ordering::Acquire);
        let on_refresh = cx.listener(move |this, _, _, cx| {
            this.refresh_provider_usage(view_generation, cx);
            this.sync_status_bar_usage(true);
        });
        let on_open_reports = cx.listener(|this, _, window, cx| {
            this.switch_session_submode(CenterMode::Reports, window, cx);
        });
        let on_open_confirm = cx.listener(|this, _, window, cx| {
            this.switch_session_submode(CenterMode::Confirm, window, cx);
        });

        build_status_bar_element(
            palette,
            dot_color,
            status_copy,
            meters,
            self.refreshing_usage,
            usage_pill,
            has_unread_dot,
            working_count,
            viewport_width,
            on_refresh,
            on_open_reports,
            on_open_confirm,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn build_status_bar_element(
    palette: &'static ThemePalette,
    dot_color: gpui::Rgba,
    status_copy: String,
    meters: Vec<StatusBarQuotaMeter>,
    refreshing_usage: bool,
    usage_pill: StatusBarUsagePillContent,
    has_unread_dot: bool,
    working_count: usize,
    viewport_width: f32,
    on_refresh: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_open_reports: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_open_confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    let width_tier = StatusBarWidthTier::from_width(viewport_width);
    let bar_width = if width_tier == StatusBarWidthTier::Narrow {
        22.0
    } else {
        28.0
    };
    let mut meters_strip = div()
        .id("status-account-quotas")
        .flex()
        .items_center()
        .gap(px(if width_tier == StatusBarWidthTier::Narrow {
            6.0
        } else {
            8.0
        }))
        .overflow_x_scroll()
        .min_w_0()
        .flex_1();

    for (idx, meter) in meters.into_iter().enumerate() {
        if idx > 0 {
            meters_strip = meters_strip.child(
                div()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_disabled))
                    .flex_shrink_0()
                    .child("|"),
            );
        }

        let mut windows = status_bar_meter_windows(&meter).peekable();
        let mut item = div()
            .id(("status-quota-meter", idx))
            .flex()
            .items_center()
            .gap(px(space::legacy::PX5))
            .flex_shrink_0()
            .font_family(crate::theme::MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS3))
            .text_color(rgb(palette.text_secondary))
            .child(div().whitespace_nowrap().child(meter.label.clone()));

        if windows.peek().is_some() {
            if let Some(note) = &meter.status_label_ko {
                item = item.child(
                    div()
                        .text_color(rgb(palette.text_tertiary))
                        .child(note.clone()),
                );
            }
            for (win_idx, win) in windows.enumerate() {
                if win_idx > 0 {
                    item = item.child(
                        div()
                            .text_color(rgb(palette.text_disabled))
                            .whitespace_nowrap()
                            .child("·"),
                    );
                }
                let win_color = status_bar_window_tone_color(win, palette);
                let win_label = format_status_bar_window_label(win, win_idx, width_tier);
                let show_reset = width_tier == StatusBarWidthTier::Wide
                    || (width_tier == StatusBarWidthTier::Medium && win_idx == 0);
                let severity = win.severity_label_ko.as_deref().filter(|_| {
                    win.is_limited
                        || win.remaining_percent.is_none()
                        || width_tier != StatusBarWidthTier::Narrow
                });
                item = item.child(crate::ui_components::render_shell_quota_window(
                    win_label,
                    win.remaining_percent,
                    severity,
                    win.resets_at_short.as_deref().filter(|_| show_reset),
                    bar_width,
                    win_color,
                    palette,
                ));
            }
        } else {
            let pct_color = if meter.is_limited {
                palette.failed
            } else if meter.is_warning {
                palette.needs
            } else {
                palette.text_tertiary
            };
            let status_text = match meter.status_label_ko.as_deref() {
                Some("로그아웃됨") => "⚠ 로그아웃됨".to_string(),
                Some(text) => text.to_string(),
                None => "—".to_string(),
            };
            if meter.is_warning {
                item = item.child(
                    div()
                        .px(px(space::legacy::PX5))
                        .py(px(space::legacy::PX1))
                        .rounded(px(radius::SM))
                        .bg(palette.tint_bg(pct_color))
                        .border_1()
                        .border_color(palette.tint_border(pct_color))
                        .text_color(rgb(pct_color))
                        .whitespace_nowrap()
                        .child(status_text),
                );
            } else {
                item = item.child(
                    div()
                        .text_color(rgb(pct_color))
                        .whitespace_nowrap()
                        .child(status_text),
                );
            }
        }
        meters_strip = meters_strip.child(item);
    }

    let refresh_btn = div()
        .id("status-quota-refresh-btn")
        .size(px(20.0))
        .rounded(px(radius::SM))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .when(!refreshing_usage, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(rgb(palette.s2)))
                .on_click(on_refresh)
        })
        .child(icon_svg(
            IconName::Refresh,
            11.5,
            Hsla::from(rgb(if refreshing_usage {
                palette.running
            } else {
                palette.text_secondary
            })),
        ));

    let usage_pill_fg = if usage_pill.has_data {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let active_usage_btn = div()
        .id("status-open-reports-btn")
        .px(px(space::legacy::PX7))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .gap(px(space::legacy::PX5))
        .font_family(crate::theme::MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS3))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(usage_pill_fg))
        .whitespace_nowrap()
        .flex_shrink_0()
        .cursor_pointer()
        .on_click(on_open_reports)
        .child(icon_svg(
            IconName::Sparkles,
            10.5,
            Hsla::from(rgb(if usage_pill.has_data {
                palette.running
            } else {
                palette.text_tertiary
            })),
        ))
        .child(usage_pill.label);

    div()
        .h(px(STATUS_BAR_HEIGHT_PX))
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3_5U))
        .bg(rgb(palette.surface_card))
        .border_t_1()
        .border_color(rgba(palette.border_subtle))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2_5U))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX7))
                        .flex_shrink_0()
                        .child(div().size(px(6.5)).rounded_full().bg(dot_color))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.text_secondary))
                                .whitespace_nowrap()
                                .child(status_copy),
                        ),
                )
                .child(meters_strip)
                .child(refresh_btn)
                .child(active_usage_btn),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2_5U))
                .flex_shrink_0()
                .child(
                    div()
                        .id("status-confirm-indicator")
                        .px(px(space::legacy::PX5))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX5))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .font_weight(if has_unread_dot {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if has_unread_dot {
                            rgb(palette.text_primary)
                        } else {
                            rgb(palette.text_tertiary)
                        })
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(on_open_confirm)
                        .child(div().size(px(6.0)).rounded_full().bg(if has_unread_dot {
                            rgb(palette.needs)
                        } else {
                            rgb(palette.text_disabled)
                        }))
                        .child("확인"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.text_disabled))
                        .child("·"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX5))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if working_count > 0 {
                            rgb(palette.running)
                        } else {
                            rgb(palette.text_tertiary)
                        })
                        .whitespace_nowrap()
                        .child(format!("작업 중 {working_count}")),
                ),
        )
}

fn looks_like_uuid(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn is_human_readable_title(candidate: &str, active_session_id: Option<&str>) -> bool {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || trimmed == "선택된 세션 없음" {
        return false;
    }
    if active_session_id.is_some_and(|sid| sid == trimmed) {
        return false;
    }
    if looks_like_uuid(trimmed) {
        return false;
    }
    if trimmed.starts_with('/') || trimmed.contains("(pid ") {
        return false;
    }
    true
}

fn resolve_context_label(
    mode: CenterMode,
    project_name: Option<&str>,
    bot_title: Option<&str>,
    session_title: Option<&str>,
    active_session_id: Option<&str>,
    confirm_count: usize,
) -> String {
    match mode {
        CenterMode::Home => "홈".to_string(),
        CenterMode::WorkspaceEmpty => "AgentFlow".to_string(),
        CenterMode::Setup => "초기 설정".to_string(),
        CenterMode::Confirm => {
            if confirm_count > 0 {
                format!("확인 · {confirm_count}건")
            } else {
                "확인".to_string()
            }
        }
        CenterMode::Bots => bot_title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or("봇")
            .to_string(),
        CenterMode::Connections => "연결 · 채널".to_string(),
        CenterMode::Schedule => "일정".to_string(),
        CenterMode::HealthStudio => "운영 점검".to_string(),
        CenterMode::Reports => "사용량 · 리포트".to_string(),
        CenterMode::Automations => "자동화 관리".to_string(),
        CenterMode::FactoryIncidents => "팩토리 · 장애".to_string(),
        CenterMode::StudiosThink => "스튜디오 · 생각".to_string(),
        CenterMode::Settings => "설정".to_string(),
        CenterMode::AgentConfig => "에이전트 구성".to_string(),
        CenterMode::Project => {
            if let Some(name) = project_name.map(str::trim).filter(|n| !n.is_empty()) {
                return name.to_string();
            }
            if let Some(title) = session_title
                && is_human_readable_title(title, active_session_id)
            {
                return title.trim().to_string();
            }
            "프로젝트".to_string()
        }
    }
}

fn status_bar_connection_copy(has_error: bool, _is_standalone: bool) -> &'static str {
    if has_error {
        "다시 연결 중…"
    } else {
        "연결됨"
    }
}

fn resolve_thread_new_task_project_id(
    active_session_id: Option<&str>,
    sessions_meta: &HashMap<String, SessionModelMeta>,
    active_project_id: Option<&str>,
) -> Option<String> {
    active_session_id
        .and_then(|sid| sessions_meta.get(sid))
        .and_then(|meta| meta.project_id.as_deref())
        .map(str::trim)
        .filter(|pid| !pid.is_empty())
        .map(str::to_string)
        .or_else(|| {
            active_project_id
                .map(str::trim)
                .filter(|pid| !pid.is_empty())
                .map(str::to_string)
        })
}

fn resolve_new_task_target_project(
    explicit_project_id: Option<String>,
    active_project_id: Option<&str>,
    projects: &[ProjectOverview],
) -> Option<String> {
    explicit_project_id
        .filter(|id| projects.iter().any(|p| &p.id == id))
        .or_else(|| {
            active_project_id
                .filter(|id| projects.iter().any(|p| p.id == *id))
                .map(str::to_string)
        })
        .or_else(|| projects.first().map(|p| p.id.clone()))
}

fn build_af_attach_blocked_by_task(
    af: &desk_protocol::AfState,
    desk_projects: &[(String, String)],
) -> HashMap<(String, String), desk_protocol::AfAttachBlocked> {
    let mut out = HashMap::new();
    if af.state_root_mismatch == Some(true) {
        return out;
    }
    let Some(attach) = af.attach.as_ref() else {
        return out;
    };
    for (desk_id, desk_path) in desk_projects {
        let Some(ap) = af
            .projects
            .iter()
            .find(|ap| ap.id == *desk_id || (!desk_path.is_empty() && ap.path == *desk_path))
        else {
            continue;
        };
        if ap.state_root_mismatch == Some(true) {
            continue;
        }
        for card in &ap.cards {
            if let Some(blocked) = desk_protocol::find_card_attach_blocked(
                Some(attach),
                desk_id,
                &card.key,
                card.origin.as_deref(),
            )
            .or_else(|| {
                desk_protocol::find_card_attach_blocked(
                    Some(attach),
                    &ap.id,
                    &card.key,
                    card.origin.as_deref(),
                )
            }) {
                out.insert((desk_id.clone(), card.key.clone()), blocked.clone());
            }
        }
        for run in &ap.runs {
            if let Some(blocked) =
                desk_protocol::find_run_attach_blocked(Some(attach), desk_id, &run.run).or_else(
                    || desk_protocol::find_run_attach_blocked(Some(attach), &ap.id, &run.run),
                )
            {
                out.entry((desk_id.clone(), run.run.clone()))
                    .or_insert_with(|| blocked.clone());
            }
        }
    }
    out
}

fn resolve_delegated_af_run_project(
    explicit_project_id: Option<&str>,
    active_project_id: Option<&str>,
    projects: &[ProjectOverview],
) -> Option<String> {
    if let Some(req_pid) = explicit_project_id.map(str::trim).filter(|s| !s.is_empty()) {
        return projects
            .iter()
            .find(|p| p.id == req_pid)
            .map(|p| p.id.clone());
    }
    active_project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|aid| projects.iter().find(|p| p.id == aid).map(|p| p.id.clone()))
}

fn cycle_project_id(
    projects: &[ProjectOverview],
    active_project_id: Option<&str>,
    delta: isize,
) -> Option<String> {
    if projects.is_empty() {
        return None;
    }
    let len = projects.len() as isize;
    let target_index = match active_project_id
        .and_then(|active_id| projects.iter().position(|p| p.id == active_id))
    {
        Some(idx) => (idx as isize + delta).rem_euclid(len) as usize,
        None if delta < 0 => projects.len() - 1,
        None => 0,
    };
    Some(projects[target_index].id.clone())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EmptyProjectSessionFallback {
    EnterWorkspaceEmpty,
    ClearSessionOnly,
}

pub(crate) fn resolve_empty_project_session_fallback(
    center_mode: CenterMode,
    active_project_id: Option<&str>,
    target_project_id: Option<&str>,
) -> EmptyProjectSessionFallback {
    let matches_target = match target_project_id {
        Some(target) => active_project_id == Some(target),
        None => true,
    };
    if center_mode == CenterMode::Project && matches_target {
        EmptyProjectSessionFallback::EnterWorkspaceEmpty
    } else {
        EmptyProjectSessionFallback::ClearSessionOnly
    }
}

pub(crate) fn should_enter_workspace_empty_on_project_remove(
    center_mode: CenterMode,
    removed_project_id: &str,
    active_project_id: Option<&str>,
    active_draft_project_id: Option<&str>,
    was_pending_remove: bool,
) -> bool {
    center_mode == CenterMode::Project
        && (active_project_id == Some(removed_project_id)
            || active_draft_project_id == Some(removed_project_id)
            || (was_pending_remove && active_project_id.is_none()))
}

pub(crate) fn workspace_empty_subtitle(has_projects: bool) -> &'static str {
    if has_projects {
        "시작하려면 사이드바에서 프로젝트를 선택하세요."
    } else {
        "시작하려면 프로젝트를 추가하세요."
    }
}

pub(crate) fn workspace_empty_shortcut_rows(
    has_projects: bool,
) -> Vec<(&'static str, Vec<&'static str>)> {
    let primary_mod = crate::theme::PRIMARY_MOD_GLYPH.trim_end_matches('+');
    let shift_mod = crate::theme::SHIFT_MOD_GLYPH.trim_end_matches('+');
    let mut rows = Vec::with_capacity(3);
    if has_projects {
        rows.push(("새 작업 만들기", vec![primary_mod, "N"]));
    }
    rows.push(("이전 프로젝트 선택", vec![primary_mod, shift_mod, "↑"]));
    rows.push(("다음 프로젝트 선택", vec![primary_mod, shift_mod, "↓"]));
    rows
}

type WorkspaceAction = Arc<dyn Fn(&mut Window, &mut App)>;

pub(crate) fn render_workspace_empty_surface(
    has_projects: bool,
    palette: &'static ThemePalette,
    on_add_project: Option<WorkspaceAction>,
    on_new_task: Option<WorkspaceAction>,
) -> gpui::Div {
    let subtitle = workspace_empty_subtitle(has_projects);

    let mut actions_row = div()
        .mt(px(space::S1U))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(px(space::S2_5U))
        .child(
            div()
                .id("empty-workspace-add-project-btn")
                .flex()
                .items_center()
                .gap(px(space::legacy::PX7))
                .px(px(space::S3_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s1))
                .hover(|s| s.bg(rgb(palette.s2)))
                .border_1()
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    if let Some(cb) = &on_add_project {
                        cb(window, cx);
                    }
                })
                .child(icon_svg(
                    IconName::Folder,
                    crate::theme::workspace_empty::BUTTON_ICON_PX,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child("프로젝트 추가"),
        );

    if has_projects {
        actions_row = actions_row.child(
            div()
                .id("empty-workspace-new-task-btn")
                .flex()
                .items_center()
                .gap(px(space::legacy::PX7))
                .px(px(space::S3_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s1))
                .hover(|s| s.bg(rgb(palette.s2)))
                .border_1()
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    if let Some(cb) = &on_new_task {
                        cb(window, cx);
                    }
                })
                .child(icon_svg(
                    IconName::Plus,
                    crate::theme::workspace_empty::BUTTON_ICON_PX,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child("새 작업 만들기"),
        );
    }

    let mut shortcuts = div()
        .mt(px(space::S3U))
        .w_full()
        .max_w(px(crate::theme::workspace_empty::SHORTCUTS_MAX_WIDTH_PX))
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    for (label, keys) in workspace_empty_shortcut_rows(has_projects) {
        shortcuts = shortcuts.child(render_shortcut_hint_row(label, &keys, palette));
    }

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .px(px(space::S6U))
        .bg(rgb(palette.bg))
        .child(
            div()
                .w_full()
                .max_w(px(crate::theme::workspace_empty::CARD_MAX_WIDTH_PX))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::S4U))
                .child(
                    div()
                        .size(px(crate::theme::workspace_empty::BRAND_TILE_SIZE_PX))
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.surface_elevated))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .shadow(palette.lift_2())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_svg(
                            IconName::BrandMark,
                            crate::theme::workspace_empty::BRAND_MARK_ICON_PX,
                            Hsla::from(rgb(palette.fg)),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(space::legacy::PX26))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child("AgentFlow"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T13))
                                .text_color(rgb(palette.fg3))
                                .child(subtitle),
                        ),
                )
                .child(actions_row)
                .child(shortcuts),
        )
}

fn render_shortcut_hint_row(
    label: &'static str,
    keys: &[&'static str],
    palette: &'static ThemePalette,
) -> gpui::Div {
    let mut caps = div().flex().items_center().gap(px(space::S1U));
    for &key in keys {
        caps = caps.child(
            div()
                .min_w(px(22.0))
                .h(px(22.0))
                .px(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_center()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .child(key),
        );
    }

    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U))
        .child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child(label),
        )
        .child(caps)
}

pub(crate) fn is_active_turn_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "active" | "working" | "running" | "busy" | "starting" | "waiting" | "queued"
    )
}

pub(crate) fn should_sync_thread_status_from_desk_state(
    pane_session_id: Option<&str>,
    active_sid: &str,
    pane_status: &str,
    meta_status: &str,
    pane_sending: bool,
) -> bool {
    if pane_session_id != Some(active_sid) {
        return false;
    }
    let current = pane_status.trim();
    let next = meta_status.trim();
    if next.is_empty() || current.eq_ignore_ascii_case(next) {
        return false;
    }
    if current.eq_ignore_ascii_case("loading") || current.eq_ignore_ascii_case("draft") {
        return false;
    }
    if pane_sending && !is_active_turn_status(next) {
        return false;
    }
    true
}

fn should_show_diff_after_load(
    bench_enabled: bool,
    manual_override: Option<bool>,
    file_count: usize,
) -> bool {
    if bench_enabled {
        return true;
    }
    match manual_override {
        Some(explicit) => explicit,
        None => file_count > 0,
    }
}

impl Render for DeskApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_modal_focus {
            self.pending_modal_focus = false;
            self.new_session_modal.read(cx).focus_handle.focus(window);
        }
        if self.pending_add_bot_focus {
            self.pending_add_bot_focus = false;
            self.add_bot_modal.read(cx).focus_handle.focus(window);
        }
        if self.pending_add_project_focus {
            self.pending_add_project_focus = false;
            self.add_project_modal.read(cx).focus(window);
        }
        if self.pending_mcp_install_focus {
            self.pending_mcp_install_focus = false;
            self.mcp_install_modal.read(cx).focus_handle.focus(window);
        }
        if self.pending_routine_focus {
            self.pending_routine_focus = false;
            self.routine_modal.read(cx).focus_handle.focus(window);
        }
        if self.pending_workflow_focus {
            self.pending_workflow_focus = false;
            self.workflow_modal.read(cx).focus_handle.focus(window);
        }
        if self.pending_af_workflow_focus {
            self.pending_af_workflow_focus = false;
            self.af_workflow_modal.read(cx).focus(window);
        }
        if self.pending_af_start_focus {
            self.pending_af_start_focus = false;
            self.af_start_modal.read(cx).focus(window);
        }
        if self.pending_wizard_focus {
            self.pending_wizard_focus = false;
            self.connect_wizard_modal
                .read(cx)
                .focus_handle
                .focus(window);
        }
        if self.pending_mobile_pairing_focus {
            self.pending_mobile_pairing_focus = false;
            self.mobile_pairing_view.read(cx).focus_handle.focus(window);
        }
        if self.pending_add_account_focus {
            self.pending_add_account_focus = false;
            self.add_account_modal.read(cx).focus_handle.focus(window);
        }
        if self.pending_account_search_focus {
            self.pending_account_search_focus = false;
            self.provider_account_search_input
                .read(cx)
                .focus_handle
                .focus(window);
        }
        if !self.show_global_search_modal
            && let Some(focus) = self.search_return_focus.take()
        {
            focus.focus(window);
        }
        if self.pending_settings_focus && self.center_mode == CenterMode::Settings {
            self.pending_settings_focus = false;
            self.settings_focus.focus(window);
        }
        if self.pending_global_search_focus {
            self.pending_global_search_focus = false;
            self.search_return_focus = window.focused(cx);
            self.global_search_modal.update(cx, |modal, cx| {
                modal.open_and_focus(window, cx);
            });
        }
        if self.pending_delete_confirm_focus {
            self.pending_delete_confirm_focus = false;
            if self.pending_delete_confirm.is_some() {
                self.delete_confirm_focus_handle.focus(window);
            }
        }
        if self.pending_starter_modal_focus {
            self.pending_starter_modal_focus = false;
            if self.pending_starter_prompt.is_some() {
                self.pending_starter_focus_handle.focus(window);
            }
        }
        if self.pending_bot_focus {
            self.pending_bot_focus = false;
            self.bots_pane
                .update(cx, |pane, cx| pane.focus_composer(window, cx));
        }
        if self.pending_thread_focus {
            self.pending_thread_focus = false;
            self.thread_pane
                .update(cx, |pane, cx| pane.focus_composer(window, cx));
        }
        if let Some(seq) = self.pending_task_ready_seq.take() {
            let bench_ref = self.bench.clone();
            window.on_next_frame(move |_, _| {
                bench_ref.lock().expect("bench").mark_task_list_ready(seq);
            });
        }
        if let Some((fc, lc)) = self.pending_diff_loaded.take() {
            let bench_ref = self.bench.clone();
            window.on_next_frame(move |_, _| {
                bench_ref.lock().expect("bench").mark_diff_loaded(fc, lc);
            });
        }
        self.bots_pane.update(cx, |pane, cx| {
            pane.set_cloud_context(
                self.connection_mode
                    .remote_destination()
                    .map(str::to_string),
                self.surface_state.host_mode.mode,
                self.surface_state.connection.connected,
                cx,
            );
        });
        let palette = ThemePalette::for_mode(self.theme_mode);
        let confirm_count = self.inbox_pane.read(cx).actionable_count();
        let viewport_width: f32 = window.viewport_size().width.into();

        let mut workspace_col = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_top_header(palette, confirm_count, cx));

        if let Some(banner) = render_disconnect_banner(&self.surface_state.connection, palette, {
            let backend = self.backend.clone();
            let ui_tx = self.backend.ui_tx.clone();
            let args = self.args.clone();
            let is_remote = self.args.is_remote_mode()
                || self.args.remote_ssh.is_some()
                || self.connection_mode.is_remote();
            move || {
                if is_remote {
                    let _ = ui_tx.try_send(BackendMsg::RetryRemoteAttach);
                } else {
                    backend.retry_discovery(args.clone());
                }
            }
        }) {
            workspace_col = workspace_col.child(banner);
        }

        if let Some(host_banner) = render_host_mode_banner(
            &self.surface_state.host_mode,
            self.surface_state.connection.connected,
            palette,
            {
                let backend = self.backend.clone();
                move || backend.resume_host()
            },
        ) {
            workspace_col = workspace_col.child(host_banner);
        }

        let unavailable_caps = collect_unavailable_capabilities(
            self.capabilities.as_ref(),
            surface_capabilities_for_mode(self.center_mode, self.project_tab),
        );
        if let Some(cap_banner) = render_surface_capability_banner(palette, &unavailable_caps) {
            workspace_col = workspace_col.child(cap_banner);
        }

        if let Some(err) = self.server_error.clone() {
            workspace_col = workspace_col.child(self.render_server_error_banner(&err, palette, cx));
        }

        if let Some((notice_text, is_error)) = self.action_notice.clone() {
            let (fg, bg, border) = if is_error {
                let (r_fg, r_bg, r_border) = danger_pill_colors(palette);
                (Hsla::from(r_fg), r_bg, r_border)
            } else {
                palette.badge_colors(StatusTone::Done)
            };
            workspace_col = workspace_col.child(
                div()
                    .id("action-notice-banner")
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S3_5U))
                    .py(px(space::legacy::PX7))
                    .bg(bg)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::legacy::PX7))
                            .min_w_0()
                            .flex_1()
                            .child(icon_svg(IconName::Alert, 13.5, fg))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(fg)
                                    .child(notice_text),
                            ),
                    )
                    .child(
                        div()
                            .id("action-notice-dismiss")
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(4.0))
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .text_size(px(type_scale::XS2))
                            .text_color(fg)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_notice = None;
                                cx.notify();
                            }))
                            .child("닫기"),
                    ),
            );
        }

        let active_abort_banners: Vec<_> = self
            .surface_state
            .active_banners()
            .into_iter()
            .cloned()
            .collect();
        if !active_abort_banners.is_empty() {
            let connected = self.surface_state.connection.connected;
            let mut strip = div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3_5U))
                .py(px(space::S2U))
                .bg(rgb(palette.sunk))
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U));
            for entry in active_abort_banners {
                let ui_tx = self.backend.ui_tx.clone();
                if let Some(b) = render_abort_request_banner(
                    &entry,
                    connected,
                    palette,
                    move |card_key, _target| {
                        let _ = ui_tx.try_send(BackendMsg::RetryPinnedAbort(card_key));
                    },
                ) {
                    strip = strip.child(b);
                }
            }
            workspace_col = workspace_col.child(strip);
        }

        if self.connection_mode.is_remote() && self.center_mode == CenterMode::Settings {
            workspace_col = workspace_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S3_5U))
                    .py(px(space::legacy::PX7))
                    .bg(rgb(palette.s2))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child("네이티브 폴더 선택 · 로컬 키체인 · Mac 로컬 브라우저 연동이 비활성화되어 있습니다."),
                    )
                    .child(render_remote_local_only_badge(palette)),
            );
        }

        if let Some(blocker_state) = &self.project_delete_blocker
            && !blocker_state.timer.is_expired(now_epoch_ms())
        {
            let view_pid = blocker_state.project_id.clone();
            let force_pid = blocker_state.project_id.clone();
            let force_is_af = blocker_state.is_af_managed;
            let app_view = cx.entity().clone();
            let app_force = cx.entity().clone();
            let app_dismiss = cx.entity().clone();
            let app_hover = cx.entity().clone();
            workspace_col = workspace_col.child(render_delete_blocker_banner(
                &blocker_state.project_name,
                &blocker_state.blocker,
                blocker_state.retrying,
                palette,
                move |cx| {
                    let pid = view_pid.clone();
                    app_view.update(cx, |this, cx| {
                        this.active_project_id = Some(pid);
                        this.center_mode = CenterMode::Project;
                        this.last_workspace_mode = CenterMode::Project;
                        this.project_tab = ProjectTab::TasksPr;
                        this.sync_sidebar_selection(cx);
                        cx.notify();
                    });
                },
                move |cx| {
                    let pid = force_pid.clone();
                    app_force.update(cx, |this, cx| {
                        if let Some(b) = this.project_delete_blocker.as_mut() {
                            b.retrying = true;
                        }
                        this.pending_removing_project_id = Some(pid.clone());
                        this.backend
                            .remove_project_with_force(pid, force_is_af, true);
                        cx.notify();
                    });
                },
                move |cx| {
                    app_dismiss.update(cx, |this, cx| {
                        this.project_delete_blocker = None;
                        cx.notify();
                    });
                },
                move |hovered, cx| {
                    app_hover.update(cx, |this, cx| {
                        if let Some(b) = this.project_delete_blocker.as_mut() {
                            b.timer.set_hovered(hovered, now_epoch_ms());
                            cx.notify();
                        }
                    });
                },
            ));
        }

        workspace_col =
            workspace_col.child(self.render_mode_body(palette, confirm_count, viewport_width, cx));
        if self.show_target_switcher_menu {
            workspace_col = workspace_col.child(self.render_target_switcher_overlay(palette, cx));
        }

        let mut root = div()
            .id("desk-app-root")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.show_target_switcher_menu && event.keystroke.key == "escape" {
                    this.show_target_switcher_menu = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.pending_delete_confirm.is_some() && event.keystroke.key == "escape" {
                    this.pending_delete_confirm = None;
                    this.schedule_workspace_focus();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &FocusTasks, window, cx| {
                this.task_pane.update(cx, |p, _| {
                    p.filter_focused = false;
                });
                this.task_pane.read(cx).focus_handle.focus(window);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusThread, window, cx| {
                let target = if this.active_project_id.is_some() {
                    CenterMode::Project
                } else {
                    CenterMode::Home
                };
                this.project_tab = ProjectTab::Chat;
                this.switch_session_submode(target, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusHome, window, cx| {
                this.switch_session_submode(CenterMode::Home, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.navigate_to_settings(None, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusDiff, window, cx| {
                if !matches!(
                    this.center_mode,
                    CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
                ) {
                    this.center_mode = this.last_workspace_mode;
                }
                this.right_panel.close_image_preview();
                this.right_panel.set_diff_open(true);
                this.diff_manual_override = Some(true);
                this.hydrate_diff_if_needed(cx);
                this.sync_sidebar_selection(cx);
                this.diff_pane.read(cx).focus_handle.focus(window);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusInbox, window, cx| {
                this.switch_session_submode(CenterMode::Confirm, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusBots, window, cx| {
                this.focus_bots(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PickProject, _, cx| {
                this.pick_project(ProjectPicker::Switch, cx);
            }))
            .on_action(cx.listener(|this, _: &PickRecipient, _, cx| {
                if this.center_mode == CenterMode::Home {
                    this.pick_project(ProjectPicker::Recipient, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, _, _| {
                if !this.show_global_search_modal {
                    let _ = this.backend.ui_tx.try_send(BackendMsg::OpenGlobalSearch);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.show_sidebar = !this.show_sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| {
                this.toggle_theme(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenWebUi, _, cx| {
                this.open_web_ui(None, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenNewSession, window, cx| {
                let pid = this.active_project_id.clone();
                this.begin_new_project_task(pid, Some(window), cx);
            }))
            .on_action(cx.listener(|this, _: &SelectPrevProject, _, _| {
                if let Some(pid) =
                    cycle_project_id(&this.projects, this.active_project_id.as_deref(), -1)
                {
                    let _ = this.backend.ui_tx.try_send(BackendMsg::SelectProject(pid));
                }
            }))
            .on_action(cx.listener(|this, _: &SelectNextProject, _, _| {
                if let Some(pid) =
                    cycle_project_id(&this.projects, this.active_project_id.as_deref(), 1)
                {
                    let _ = this.backend.ui_tx.try_send(BackendMsg::SelectProject(pid));
                }
            }))
            .on_action(|_: &CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(cx.listener(|this, _: &QuitApp, _, cx| {
                this.bench.lock().expect("bench").flush();
                this.backend.shutdown_managed_server();
                this.backend.shutdown();
                cx.quit();
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .when(self.show_sidebar, |d| {
                        d.child(
                            div()
                                .w(px(SIDEBAR_WIDTH_PX))
                                .h_full()
                                .min_h_0()
                                .flex_shrink_0()
                                .child(self.task_pane.clone()),
                        )
                    })
                    .child(workspace_col),
            )
            .child(self.render_status_bar(palette, confirm_count, viewport_width, cx));

        if self.show_new_session_modal {
            root = root.child(render_modal_scrim(palette, self.new_session_modal.clone()));
        }
        if self.show_add_bot_modal {
            root = root.child(render_modal_scrim(palette, self.add_bot_modal.clone()));
        }
        if self.show_add_project_modal {
            root = root.child(render_modal_scrim(palette, self.add_project_modal.clone()));
        }
        if self.show_mcp_install_modal {
            root = root.child(render_modal_scrim(palette, self.mcp_install_modal.clone()));
        }
        if self.show_routine_modal {
            root = root.child(render_modal_scrim(palette, self.routine_modal.clone()));
        }
        if self.show_workflow_modal {
            root = root.child(render_modal_scrim(palette, self.workflow_modal.clone()));
        }
        if self.show_af_workflow_modal {
            root = root.child(render_modal_scrim(palette, self.af_workflow_modal.clone()));
        }
        if self.show_af_start_modal {
            root = root.child(render_modal_scrim(palette, self.af_start_modal.clone()));
        }
        if self.show_connect_wizard {
            root = root.child(render_modal_scrim(
                palette,
                self.connect_wizard_modal.clone(),
            ));
        }
        if self.show_mobile_pairing_modal {
            root = root.child(render_modal_scrim(
                palette,
                self.mobile_pairing_view.clone(),
            ));
        }
        if self.show_add_account_modal {
            root = root.child(render_modal_scrim(palette, self.add_account_modal.clone()));
        }
        if self.show_global_search_modal {
            root = root.child(render_modal_scrim(
                palette,
                self.global_search_modal.clone(),
            ));
        }
        if let Some(confirm) = self.pending_delete_confirm.clone() {
            root = root.child(self.render_delete_confirm_modal(&confirm, palette, cx));
        }
        if let Some(pending) = self.pending_starter_prompt.clone() {
            let app_append = cx.entity();
            let app_overwrite = cx.entity();
            let app_cancel = cx.entity();
            root = root.child(project_home_starters::render_draft_protection_modal(
                &pending,
                &self.pending_starter_focus_handle,
                palette,
                project_home_starters::DraftProtectionCallbacks {
                    on_append: Arc::new(move |_, cx| {
                        app_append.update(cx, |this, cx| {
                            this.resolve_project_home_starter_modal(
                                Some(project_home_starters::StarterResolutionMode::Append),
                                cx,
                            );
                        });
                    }),
                    on_overwrite: Arc::new(move |_, cx| {
                        app_overwrite.update(cx, |this, cx| {
                            this.resolve_project_home_starter_modal(
                                Some(project_home_starters::StarterResolutionMode::Overwrite),
                                cx,
                            );
                        });
                    }),
                    on_cancel: Arc::new(move |_, cx| {
                        app_cancel.update(cx, |this, cx| {
                            this.resolve_project_home_starter_modal(None, cx);
                        });
                    }),
                },
            ));
        }
        if let Some(toast) = &self.failover_toast
            && !toast.is_expired(now_epoch_ms())
        {
            let open_tx = self.backend.ui_tx.clone();
            let dismiss_tx = self.backend.ui_tx.clone();
            let app_hover = cx.entity().clone();
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(STATUS_BAR_HEIGHT_PX + 12.0))
                    .right(px(space::S4U))
                    .child(render_failover_toast(
                        toast,
                        palette,
                        move || {
                            let _ = open_tx.try_send(BackendMsg::OpenSettingsFromToast);
                        },
                        move || {
                            let _ = dismiss_tx.try_send(BackendMsg::DismissFailoverToast);
                        },
                        move |hovered, cx| {
                            app_hover.update(cx, |this, cx| {
                                if let Some(toast) = this.failover_toast.as_mut() {
                                    toast.set_hovered(hovered, now_epoch_ms());
                                    cx.notify();
                                }
                            });
                        },
                    )),
            );
        }

        if let Some(progress) = &self.remote_attach_progress {
            let ui_tx = self.backend.ui_tx.clone();
            let switch_tx = self.backend.ui_tx.clone();
            root = root.child(render_modal_scrim(
                palette,
                render_remote_attach_card_with_local_switch(
                    progress,
                    palette,
                    move || {
                        let _ = ui_tx.try_send(BackendMsg::RetryRemoteAttach);
                    },
                    Some(Box::new(move || {
                        let _ = switch_tx.try_send(BackendMsg::SwitchToLocalTarget);
                    })),
                ),
            ));
        }

        if let Some(modal) = self.render_limit_switch_modal(palette, window, cx) {
            root = root.child(modal);
        }

        root
    }
}

pub fn should_auto_ensure_orchestrator(
    has_snapshot: bool,
    orchestrator_session_id: Option<&str>,
    can_start_work: bool,
    already_ensured: bool,
) -> bool {
    has_snapshot && orchestrator_session_id.is_none() && can_start_work && !already_ensured
}

pub fn surface_capabilities_for_mode(
    mode: CenterMode,
    project_tab: ProjectTab,
) -> &'static [desk_protocol::CapabilityId] {
    use desk_protocol::CapabilityId as C;
    match mode {
        CenterMode::HealthStudio => &[C::OncallRepro],
        CenterMode::Automations => &[
            C::AutomationsImport,
            C::AutomationsStarter,
            C::AutomationsTemplates,
            C::AutomationsUpcoming,
            C::AutomationsPowerGate,
        ],
        CenterMode::Connections => &[C::ChannelsDelivery, C::ConnectorsRuntime],
        CenterMode::FactoryIncidents => &[C::FactorySetType, C::FactoryFollowUps],
        CenterMode::Bots => &[
            C::BotsBrowser,
            C::BotsComputerControl,
            C::BotsTemplates,
            C::BotsWorkflowDefinitions,
        ],
        CenterMode::AgentConfig => &[C::AgentConfigDiff],
        CenterMode::Project if project_tab == ProjectTab::Qa => {
            &[C::QaHeadlessBrowser, C::QaMobileTooling]
        }
        _ => &[],
    }
}

pub fn build_app_keybindings() -> Vec<KeyBinding> {
    let base = vec![
        KeyBinding::new("secondary-1", FocusTasks, None),
        KeyBinding::new("secondary-2", FocusThread, None),
        KeyBinding::new("secondary-3", FocusHome, None),
        KeyBinding::new("secondary-4", FocusDiff, None),
        KeyBinding::new("secondary-5", FocusInbox, None),
        KeyBinding::new("secondary-6", FocusBots, None),
        KeyBinding::new("secondary-k", FocusSearch, None),
        KeyBinding::new("secondary-p", PickProject, None),
        KeyBinding::new("secondary-shift-p", PickRecipient, None),
        KeyBinding::new("secondary-,", OpenSettings, None),
        KeyBinding::new("secondary-\\", ToggleSidebar, None),
        KeyBinding::new("secondary-shift-t", ToggleTheme, None),
        KeyBinding::new("secondary-shift-w", OpenWebUi, None),
        KeyBinding::new("secondary-n", OpenNewSession, None),
        KeyBinding::new("secondary-shift-up", SelectPrevProject, None),
        KeyBinding::new("secondary-shift-down", SelectNextProject, None),
        KeyBinding::new("secondary-w", CloseWindow, None),
        KeyBinding::new("secondary-q", QuitApp, None),
        KeyBinding::new("secondary-v", ComposerPaste, Some("ThreadPane")),
        KeyBinding::new("secondary-c", ThreadCopySelection, Some("ThreadPane")),
        KeyBinding::new("secondary-x", ThreadCutSelection, Some("ThreadPane")),
        KeyBinding::new("secondary-a", ThreadSelectAll, Some("ThreadPane")),
        KeyBinding::new("secondary-f", ThreadFindInChat, Some("ThreadPane")),
        KeyBinding::new("secondary-v", BotsComposerPaste, Some("BotsPane")),
        KeyBinding::new("secondary-c", BotsCopySelection, Some("BotsPane")),
        KeyBinding::new("secondary-x", BotsCutSelection, Some("BotsPane")),
        KeyBinding::new("secondary-a", BotsSelectAll, Some("BotsPane")),
        KeyBinding::new("secondary-f", BotsFindInChat, Some("BotsPane")),
        KeyBinding::new("secondary-v", NewSessionPaste, Some("NewSessionModal")),
        KeyBinding::new("secondary-v", AddBotPaste, Some("AddBotModal")),
        KeyBinding::new("secondary-v", AddProjectPaste, Some("AddProjectModal")),
        KeyBinding::new(
            "secondary-v",
            McpMarketplaceSearchPaste,
            Some("McpMarketplacePane"),
        ),
        KeyBinding::new("secondary-v", McpInstallPaste, Some("McpInstallModal")),
        KeyBinding::new("secondary-v", RoutineModalPaste, Some("RoutineModal")),
        KeyBinding::new("secondary-v", WorkflowModalPaste, Some("WorkflowModal")),
        KeyBinding::new("secondary-v", AfWorkflowModalPaste, Some("AfWorkflowModal")),
        KeyBinding::new("secondary-v", AfStartModalPaste, Some("AfStartTaskModal")),
        KeyBinding::new("secondary-v", WizardPaste, Some("ConnectWizardModal")),
        KeyBinding::new("secondary-v", AddAccountPaste, Some("AddAccountModal")),
        KeyBinding::new("secondary-v", GlobalSearchPaste, Some("GlobalSearchModal")),
        KeyBinding::new("secondary-v", ReportsPaste, Some("ReportsPane")),
        KeyBinding::new("secondary-v", TaskFilterPaste, Some("TaskListPane")),
        KeyBinding::new("secondary-v", DiffFilterPaste, Some("DiffPane")),
        KeyBinding::new("secondary-v", SettingsPanePaste, Some("SettingsPane")),
        KeyBinding::new(
            "secondary-v",
            ProviderAccountSearchPaste,
            Some("ProviderAccountSearchInput"),
        ),
        KeyBinding::new("secondary-v", ChannelsOpsPaste, Some("ChannelsOpsView")),
        KeyBinding::new("secondary-c", ChannelsOpsCopy, Some("ChannelsOpsView")),
        KeyBinding::new("secondary-v", AgentConfigPaste, Some("AgentConfigPane")),
        KeyBinding::new("secondary-c", AgentConfigCopy, Some("AgentConfigPane")),
    ];

    #[cfg(not(target_os = "macos"))]
    let bindings = {
        let mut b = base;
        b.push(KeyBinding::new("alt-f4", QuitApp, None));
        b
    };
    #[cfg(target_os = "macos")]
    let bindings = base;

    bindings
}

fn platform_titlebar_options() -> TitlebarOptions {
    #[cfg(target_os = "macos")]
    {
        TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(20.0))),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        TitlebarOptions {
            title: Some("AgentFlow Desk".into()),
            appears_transparent: false,
            traffic_light_position: None,
        }
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn current_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() % 86_400)
        .unwrap_or(0);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

pub fn run() -> Result<()> {
    #[cfg(feature = "gallery")]
    if let Some(code) = gallery::dispatch(&std::env::args().skip(1).collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    let app_started_at = Instant::now();
    let mut args = Args::parse();
    args.validate_mode()?;
    let worktree_decision = match check_current_process_worktree_guard(&args) {
        Ok(decision) => decision,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(WORKTREE_REFUSED_EXIT_CODE);
        }
    };
    args.apply_worktree_decision(&worktree_decision);
    if let Some(reg_path) = resolve_registry_path(args.home.as_deref()) {
        let startup_reg = load_registry(&reg_path);
        if apply_saved_startup_target(&mut args, &startup_reg) {
            args.validate_mode()?;
        }
    }
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let resolved = remote_attach::resolve_startup_with_autostart(
        &runtime,
        &args,
        Some(ui_tx.clone()),
        |_| {},
        || resolve_connection_sync(&runtime, &args, Some(ui_tx.clone())),
    )?;
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        app_started_at,
        args.bench_report.clone(),
        args.pty_marker.clone(),
    )));

    let backend = Arc::new(BackendController::new(runtime, ui_tx));

    let backend_for_signal = backend.clone();
    let bench_for_signal = bench.clone();
    let _termination_signal_guard = server_host::install_termination_signal_handler(move || {
        bench_for_signal.lock().expect("bench").flush();
        backend_for_signal.shutdown_managed_server();
        backend_for_signal.shutdown();
    })?;

    let (
        initial_server_error,
        initial_connection_mode,
        initial_host_mode,
        initial_remote_attach_progress,
    ) = match resolved {
        StartupBootstrapOutcome::RemoteConnected(attached) => {
            bench.lock().expect("bench").mark_auto_discovered(false);
            backend.set_remote_tunnel(Some(attached.tunnel));
            backend.connect_client(attached.client);
            (
                None,
                ConnectionMode::Remote {
                    destination: attached.destination,
                    instance_id: attached.instance_id,
                    local_port: attached.local_port,
                },
                attached.host_mode,
                None,
            )
        }
        StartupBootstrapOutcome::RemoteFailed(failure) => {
            if args.bench_report.is_some() {
                bail!(
                    "Remote attach failed for {}: {}",
                    failure.destination,
                    failure.reason
                );
            }
            let destination = failure.destination.clone();
            let local_port = failure.local_port.unwrap_or(0);
            let progress = failure.to_progress();
            (
                None,
                ConnectionMode::Remote {
                    destination,
                    instance_id: String::new(),
                    local_port,
                },
                None,
                Some(progress),
            )
        }
        StartupBootstrapOutcome::Local(local_resolved) => match local_resolved {
            ResolvedConnection::Connected(conn) => {
                bench
                    .lock()
                    .expect("bench")
                    .mark_auto_discovered(conn.auto_discovered);
                backend.set_managed_server_supervised(conn.managed_server, args.clone());
                backend.set_remote_tunnel(conn.remote_tunnel);
                backend.connect_client(conn.client);
                (None, conn.connection_mode, conn.initial_host_mode, None)
            }
            ResolvedConnection::DiscoveryFailed { error } => {
                if args.bench_report.is_some() {
                    bail!("No running Desk server found: {error}");
                }
                (
                    Some(error),
                    ConnectionMode::Local {
                        is_standalone: false,
                        identity: None,
                    },
                    None,
                    None,
                )
            }
            ResolvedConnection::RemoteAttachFailed { destination, error } => {
                if args.bench_report.is_some() {
                    bail!("Remote attach failed for {destination}: {error}");
                }
                let remote_port = (args.remote_attach_port != 0).then_some(args.remote_attach_port);
                let progress =
                    RemoteAttachFailure::from_message(&destination, None, remote_port, error)
                        .to_progress();
                (
                    None,
                    ConnectionMode::Remote {
                        destination,
                        instance_id: String::new(),
                        local_port: 0,
                    },
                    None,
                    Some(progress),
                )
            }
        },
    };

    let backend_for_quit = backend.clone();
    let bench_for_quit = bench.clone();
    let args_clone = args.clone();

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());

            let backend_quit = backend_for_quit.clone();
            let bench_quit = bench_for_quit.clone();
            cx.on_app_quit(move |_| {
                bench_quit.lock().expect("bench").flush();
                backend_quit.shutdown_managed_server();
                backend_quit.shutdown();
                async {}
            })
            .detach();

            let backend_close = backend_for_quit.clone();
            let bench_close = bench_for_quit.clone();
            cx.on_window_closed(move |cx| {
                if cx.windows().is_empty() {
                    bench_close.lock().expect("bench").flush();
                    backend_close.shutdown_managed_server();
                    backend_close.shutdown();
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            let backend_win = backend.clone();
            let bench_win = bench.clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(platform_titlebar_options()),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.activate(true);
                    let bench_for_frame = bench_win.clone();
                    window.on_next_frame(move |_, _| {
                        bench_for_frame.lock().expect("bench").mark_window_open();
                    });
                    cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args_clone,
                            backend_win,
                            bench_win,
                            ui_rx,
                            initial_server_error,
                            initial_connection_mode,
                            initial_host_mode,
                            initial_remote_attach_progress,
                        )
                    })
                },
            )
            .expect("open window");
        });

    Ok(())
}

fn filter_session_pending_approvals(
    items: &[InboxItemView],
    active_session_id: Option<&str>,
) -> Vec<InboxItemView> {
    let Some(sid) = active_session_id else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|item| {
            item.is_actionable()
                && !item.is_af_managed()
                && item.session_id.as_deref() == Some(sid)
                && matches!(
                    item.kind.trim().to_ascii_lowercase().as_str(),
                    "approval" | "approval_request" | "spec_approval"
                )
        })
        .cloned()
        .collect()
}

fn sidebar_task_sort_tier(task: &ProjectTaskItem) -> u8 {
    if task.is_card_state {
        match task.status_key.trim().to_ascii_uppercase().as_str() {
            "NEEDS_YOU" | "WORKING" | "RUNNING" | "QUEUED" | "ABORTING" => 1,
            "MERGED" | "CANCELLED" | "ABORTED" => 3,
            _ => 2,
        }
    } else {
        match task.status_key.trim().to_ascii_lowercase().as_str() {
            "needs_you" | "waiting" | "approval" | "active" | "working" | "running" | "busy"
            | "starting" | "queued" => 1,
            "stopped" | "closed" | "aborted" | "cancelled" | "interrupted" => 3,
            _ => 2,
        }
    }
}

pub(crate) fn next_session_for_project(
    projects: &[ProjectOverview],
    project_id: &str,
    excluded_session_id: Option<&str>,
) -> Option<String> {
    let project = projects.iter().find(|p| p.id == project_id)?;
    if let Some(primary) = project.primary_session_id.as_deref()
        && excluded_session_id != Some(primary)
    {
        return Some(primary.to_string());
    }
    project.tasks.iter().find_map(|t| {
        let sid = t.session_id.as_deref()?;
        if excluded_session_id == Some(sid) {
            None
        } else {
            Some(sid.to_string())
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProjectSelectionTarget {
    OpenSession {
        session_id: String,
        force_reload_if_same: bool,
    },
    OpenNewTaskDraft {
        project_name: Option<String>,
    },
    ShowTasksPrTab,
}

pub(crate) fn resolve_project_selection_target(
    projects: &[ProjectOverview],
    project_id: &str,
    pending_task: Option<(String, Option<String>)>,
    active_draft_project_id: Option<&str>,
) -> ProjectSelectionTarget {
    let project = projects.iter().find(|p| p.id == project_id);
    let project_name = project.map(|p| p.name.clone());
    match pending_task {
        Some((pid, Some(sid))) if pid == project_id => ProjectSelectionTarget::OpenSession {
            session_id: sid,
            force_reload_if_same: true,
        },
        Some((pid, None)) if pid == project_id => {
            if active_draft_project_id == Some(project_id) {
                ProjectSelectionTarget::OpenNewTaskDraft { project_name }
            } else {
                ProjectSelectionTarget::ShowTasksPrTab
            }
        }
        _ => match project.and_then(|p| p.primary_session_id.clone()) {
            Some(sid) => ProjectSelectionTarget::OpenSession {
                session_id: sid,
                force_reload_if_same: false,
            },
            None => ProjectSelectionTarget::OpenNewTaskDraft { project_name },
        },
    }
}

fn resolve_orchestrator_session_id(snap: &desk_protocol::Snapshot) -> Option<String> {
    if let Some(orch_id) = snap
        .role_sessions
        .as_ref()
        .and_then(|v| v.get("orchestrator"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let is_archived = snap
            .sessions
            .iter()
            .any(|s| s.id == orch_id && s.archived_at.is_some());
        if !is_archived {
            return Some(orch_id.to_string());
        }
    }
    snap.sessions
        .iter()
        .filter(|s| s.role == "orchestrator" && s.archived_at.is_none())
        .max_by(|a, b| {
            a.updated_at
                .cmp(&b.updated_at)
                .then_with(|| a.created_at.cmp(&b.created_at))
        })
        .map(|s| s.id.clone())
}

fn is_terminal_sidebar_card(task: &ProjectTaskItem) -> bool {
    task.is_card_state
        && matches!(
            task.status_key.trim().to_ascii_uppercase().as_str(),
            "CANCELLED" | "MERGED" | "ABORTED" | "DONE" | "COMPLETED"
        )
}

pub(crate) fn build_sidebar_project_items(
    projects: &[ProjectOverview],
    active_draft_project_id: Option<&str>,
) -> Vec<ProjectSidebarItem> {
    projects
        .iter()
        .map(|p| {
            let mut tasks = Vec::new();
            if active_draft_project_id == Some(p.id.as_str()) {
                tasks.push(ProjectTaskSidebarItem {
                    id: format!("draft:{}", p.id),
                    project_id: p.id.clone(),
                    session_id: None,
                    title: "새 작업".to_string(),
                    status_key: "draft".to_string(),
                    is_card_state: false,
                    is_draft: true,
                });
            }

            let mut seen_sessions = std::collections::HashSet::new();
            let mut seen_ids = std::collections::HashSet::new();
            let mut non_draft: Vec<&ProjectTaskItem> = Vec::new();
            for t in &p.tasks {
                if is_terminal_sidebar_card(t) {
                    continue;
                }
                if let Some(sid) = &t.session_id
                    && !seen_sessions.insert(sid.as_str())
                {
                    continue;
                }
                if !seen_ids.insert(t.id.as_str()) {
                    continue;
                }
                non_draft.push(t);
            }
            non_draft.sort_by_key(|t| sidebar_task_sort_tier(t));
            for t in non_draft {
                tasks.push(ProjectTaskSidebarItem {
                    id: t.id.clone(),
                    project_id: p.id.clone(),
                    session_id: t.session_id.clone(),
                    title: t.title.clone(),
                    status_key: t.status_key.clone(),
                    is_card_state: t.is_card_state,
                    is_draft: false,
                });
            }

            ProjectSidebarItem {
                id: p.id.clone(),
                name: p.name.clone(),
                branch: p.branch.clone(),
                working_count: p.working_count,
                merge_ready_count: p.merge_ready_count,
                pending_confirm_count: p.pending_confirm_count,
                held: p.held,
                tasks,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProviderLoginTerminalAction {
    CopyOnlyWithNotice {
        clipboard_command: String,
        notice: String,
    },
    LaunchLocalTerminal {
        command: String,
        env: std::collections::BTreeMap<String, String>,
        cwd: Option<String>,
    },
}

fn plan_provider_login_terminal_action(
    is_remote: bool,
    cmd: &desk_protocol::AccountLoginCommandResponse,
) -> ProviderLoginTerminalAction {
    if is_remote {
        return ProviderLoginTerminalAction::CopyOnlyWithNotice {
            clipboard_command: crate::provider_accounts_view::format_isolated_login_command(cmd),
            notice: "원격 연결에서는 서버 경로로 로컬 터미널을 열 수 없어 로그인 명령을 클립보드에 복사했습니다. 원격 호스트 터미널에서 실행한 뒤 '다시 확인'을 눌러 주세요.".to_string(),
        };
    }
    let env: std::collections::BTreeMap<String, String> = cmd.env.clone().into_iter().collect();
    let cwd = (!cmd.cwd.trim().is_empty()).then(|| cmd.cwd.clone());
    ProviderLoginTerminalAction::LaunchLocalTerminal {
        command: cmd.command.clone(),
        env,
        cwd,
    }
}

fn begin_setup_completion(state: &mut SetupViewState) {
    state.completing = true;
    state.error_message = None;
    state.notice_message = None;
}

fn apply_setup_completed(
    state: &mut SetupViewState,
    center_mode: &mut CenterMode,
    last_workspace_mode: &mut CenterMode,
    pending_thread_focus: &mut bool,
    res: Result<desk_protocol::SetupCompleteResponse, String>,
) -> bool {
    state.completing = false;
    match res {
        Ok(done) => {
            if !done.is_completed() {
                state.error_message = Some(
                    "초기 설정 완료 상태를 저장하지 못했습니다. 다시 시도해 주세요.".to_string(),
                );
                return false;
            }
            state.settings_setup_completed = true;
            state.auto_entry_evaluated = true;
            if let Some(status) = &mut state.status {
                status.setup_completed = true;
            }
            state.error_message = None;
            if *center_mode == CenterMode::Setup {
                *center_mode = CenterMode::Home;
                *last_workspace_mode = CenterMode::Home;
                *pending_thread_focus = true;
                return true;
            }
            false
        }
        Err(err) => {
            state.notice_message = None;
            state.error_message = Some(err);
            false
        }
    }
}

fn is_session_or_project_archived(
    session_archived: bool,
    project_archived: bool,
    session_status: &str,
    project_id: Option<&str>,
    archived_project_ids: &HashSet<String>,
) -> bool {
    session_archived
        || project_archived
        || session_status.eq_ignore_ascii_case("archived")
        || project_id
            .map(str::trim)
            .filter(|pid| !pid.is_empty())
            .is_some_and(|pid| archived_project_ids.contains(pid))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingProjectStarterPrefill {
    summary: Option<String>,
    starter_prompt: Option<String>,
}

fn format_start_coding_new_branch_prefill(prefill: Option<&serde_json::Value>) -> Option<String> {
    let prefill = prefill?;
    let branch_name = prefill
        .get("branchName")
        .or_else(|| prefill.get("branch"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let default_branch = prefill
        .get("defaultBranch")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let task = prefill
        .get("task")
        .or_else(|| prefill.get("prompt"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (branch_name, task) {
        (Some(branch), Some(task_body)) => {
            if let Some(base) = default_branch {
                Some(format!("[새 브랜치: {branch} · 기준: {base}]\n{task_body}"))
            } else {
                Some(format!("[새 브랜치: {branch}]\n{task_body}"))
            }
        }
        (Some(branch), None) => {
            if let Some(base) = default_branch {
                Some(format!(
                    "[새 브랜치: {branch} · 기준: {base}]\n이 브랜치에서 코딩 작업을 시작해 주세요."
                ))
            } else {
                Some(format!(
                    "[새 브랜치: {branch}]\n이 브랜치에서 코딩 작업을 시작해 주세요."
                ))
            }
        }
        (None, Some(task_body)) => Some(task_body.to_string()),
        (None, None) => None,
    }
}

fn format_create_new_project_starter_prefill(
    summary: Option<&str>,
    starter_prompt: Option<&str>,
) -> Option<String> {
    let summary = summary.map(str::trim).filter(|s| !s.is_empty());
    let starter = starter_prompt.map(str::trim).filter(|s| !s.is_empty());
    match (summary, starter) {
        (Some(sum), Some(prompt)) if sum == prompt => Some(prompt.to_string()),
        (Some(sum), Some(prompt)) => {
            Some(format!("[프로젝트 요약]\n{sum}\n\n[시작 지시]\n{prompt}"))
        }
        (Some(sum), None) => Some(sum.to_string()),
        (None, Some(prompt)) => Some(prompt.to_string()),
        (None, None) => None,
    }
}

fn dispatch_af_start_modal_close(
    ui_tx: &async_channel::Sender<BackendMsg>,
    open_tasks_pr_slot: &AtomicBool,
    open_tasks_pr: bool,
) {
    open_tasks_pr_slot.store(open_tasks_pr, Ordering::Release);
    let _ = ui_tx.try_send(BackendMsg::CloseAfStartModal);
}

fn build_af_start_modal_callbacks(
    backend: &Arc<BackendController>,
    pending_af_start_open_tasks_pr: &Arc<AtomicBool>,
) -> AfStartModalCallbacks {
    let backend_af_start_submit = backend.clone();
    let backend_af_start_kit = backend.clone();
    let backend_af_start_refresh_models = backend.clone();
    let af_start_edit_tx = backend.ui_tx.clone();
    let af_start_edit_flag = pending_af_start_open_tasks_pr.clone();
    let af_start_tasks_tx = backend.ui_tx.clone();
    let af_start_tasks_flag = pending_af_start_open_tasks_pr.clone();
    let af_start_close_tx = backend.ui_tx.clone();
    let af_start_close_flag = pending_af_start_open_tasks_pr.clone();
    AfStartModalCallbacks {
        on_submit: Arc::new(move |req| {
            backend_af_start_submit.start_af_run(req);
        }),
        on_open_workflow_editor: Arc::new(move |pid, select_id| {
            dispatch_af_start_modal_close(&af_start_edit_tx, &af_start_edit_flag, false);
            let _ = af_start_edit_tx.try_send(BackendMsg::OpenAfWorkflowModal {
                project_id: pid,
                select_id,
            });
        }),
        on_install_kit: Arc::new(move |pid| {
            backend_af_start_kit.install_project_kit(pid);
        }),
        on_refresh_models: Arc::new(move |pid| {
            backend_af_start_refresh_models.refresh_provider_models(pid);
        }),
        on_open_tasks_pr: Arc::new(move || {
            dispatch_af_start_modal_close(&af_start_tasks_tx, &af_start_tasks_flag, true);
        }),
        on_close: Arc::new(move || {
            dispatch_af_start_modal_close(&af_start_close_tx, &af_start_close_flag, false);
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AfStartCloseNavigation {
    center_mode: CenterMode,
    last_workspace_mode: CenterMode,
    project_tab: ProjectTab,
    active_project_id: Option<String>,
}

fn resolve_af_start_close_navigation(
    open_tasks_pr: bool,
    modal_project_id: &str,
    modal_project_exists: bool,
    current_center_mode: CenterMode,
    current_last_workspace_mode: CenterMode,
    current_project_tab: ProjectTab,
    current_active_project_id: Option<&str>,
) -> AfStartCloseNavigation {
    if !open_tasks_pr {
        return AfStartCloseNavigation {
            center_mode: current_center_mode,
            last_workspace_mode: current_last_workspace_mode,
            project_tab: current_project_tab,
            active_project_id: current_active_project_id.map(str::to_string),
        };
    }
    let next_active_project_id = if !modal_project_id.trim().is_empty()
        && (modal_project_exists || current_active_project_id == Some(modal_project_id))
    {
        Some(modal_project_id.to_string())
    } else {
        current_active_project_id.map(str::to_string)
    };
    AfStartCloseNavigation {
        center_mode: CenterMode::Project,
        last_workspace_mode: CenterMode::Project,
        project_tab: ProjectTab::TasksPr,
        active_project_id: next_active_project_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_session_pending_approvals_to_active_session_only() {
        let make = |id: &str, kind: &str, status: &str, sid: Option<&str>| InboxItemView {
            id: id.to_string(),
            kind: kind.to_string(),
            status: status.to_string(),
            priority: "high".to_string(),
            title: id.to_string(),
            body: String::new(),
            project_id: None,
            session_id: sid.map(str::to_string),
            request_id: Some(format!("req-{id}")),
        };

        let items = vec![
            make("a1", "approval", "open", Some("s1")),
            make("a2", "approval_request", "open", Some("s1")),
            make("a3", "spec_approval", "open", Some("s1")),
            make("a4", "message", "open", Some("s1")),
            make("a5", "approval", "resolved", Some("s1")),
            make("af:run-1:gate", "approval", "open", Some("s1")),
            make("a6", "approval", "open", Some("s2")),
            make("a7", "approval", "open", None),
        ];

        assert!(filter_session_pending_approvals(&items, None).is_empty());

        let s1: Vec<String> = filter_session_pending_approvals(&items, Some("s1"))
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(s1, vec!["a1", "a2", "a3"]);

        let s2: Vec<String> = filter_session_pending_approvals(&items, Some("s2"))
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(s2, vec!["a6"]);
    }

    #[test]
    fn context_label_hides_raw_uuids_paths_and_pids() {
        let uuid = "73faf05a-3725-4d86-9b4a-2546bb927fdf";
        assert!(looks_like_uuid(uuid));
        assert!(!looks_like_uuid("결제 웹훅 재시도"));

        assert_eq!(
            resolve_context_label(CenterMode::Home, Some("api-core"), None, None, None, 0),
            "홈"
        );
        assert_eq!(
            resolve_context_label(CenterMode::WorkspaceEmpty, None, None, None, None, 0),
            "AgentFlow"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Setup, None, None, None, None, 0),
            "초기 설정"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Confirm, None, None, None, None, 0),
            "확인"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Confirm, None, None, None, None, 2),
            "확인 · 2건"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Bots, None, Some("보안 봇"), Some(uuid), None, 3),
            "보안 봇"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Bots, None, None, None, None, 0),
            "봇"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Connections, None, None, None, None, 0),
            "연결 · 채널"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Schedule, None, None, None, None, 0),
            "일정"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Settings, None, None, None, None, 0),
            "설정"
        );
        assert_eq!(
            resolve_context_label(CenterMode::AgentConfig, None, None, None, None, 0),
            "에이전트 구성"
        );
        assert_eq!(
            resolve_context_label(
                CenterMode::Project,
                Some("agentflow-desk"),
                None,
                Some(uuid),
                Some(uuid),
                0,
            ),
            "agentflow-desk"
        );
        assert_eq!(
            resolve_context_label(
                CenterMode::Project,
                None,
                None,
                Some("/Users/namdoo/.agentflow (pid 1234)"),
                Some(uuid),
                0,
            ),
            "프로젝트"
        );
    }

    #[test]
    fn status_bar_and_diff_visibility_rules_match_adr0005_defaults() {
        assert_eq!(status_bar_connection_copy(false, true), "연결됨");
        assert_eq!(status_bar_connection_copy(false, false), "연결됨");
        assert_eq!(status_bar_connection_copy(true, true), "다시 연결 중…");
        assert_eq!(status_bar_connection_copy(true, false), "다시 연결 중…");

        assert!(should_show_diff_after_load(true, None, 0));
        assert!(should_show_diff_after_load(true, Some(false), 0));
        assert!(!should_show_diff_after_load(false, None, 0));
        assert!(should_show_diff_after_load(false, None, 3));
        assert!(should_show_diff_after_load(false, Some(true), 0));
        assert!(!should_show_diff_after_load(false, Some(false), 5));
    }

    #[test]
    fn adr0005_primary_labels_and_humanized_origins_enforce_copy_firewall() {
        let primary_labels = [
            resolve_context_label(CenterMode::Home, None, None, None, None, 0),
            resolve_context_label(CenterMode::Confirm, None, None, None, None, 0),
            resolve_context_label(CenterMode::Confirm, None, None, None, None, 1),
            resolve_context_label(CenterMode::Project, None, None, None, None, 0),
            resolve_context_label(CenterMode::Bots, None, None, None, None, 0),
            resolve_context_label(CenterMode::Settings, None, None, None, None, 0),
            humanize_task_origin("user").to_string(),
            humanize_task_origin("bot").to_string(),
            humanize_task_origin("orchestrator").to_string(),
            humanize_task_origin("af").to_string(),
        ];

        for copy in primary_labels {
            let lower = copy.to_ascii_lowercase();
            for forbidden in [
                "orchestrator",
                "run.done",
                "no_git_sha",
                "codeden",
                "soul",
                "bot workspace",
                "inspector",
                "원장",
                "대기함",
            ] {
                assert!(
                    !lower.contains(forbidden),
                    "ADR-0005 copy firewall leaked `{forbidden}` in `{copy}`"
                );
            }
        }
    }

    #[test]
    fn normalizes_dynamic_server_session_titles_for_display() {
        assert_eq!(normalize_session_title("Orchestrator"), "홈");
        assert_eq!(
            normalize_session_title("PM · agentflow-desk"),
            "agentflow-desk 대화"
        );
        assert_eq!(normalize_session_title("PM: mobile"), "mobile 대화");
        assert_eq!(normalize_session_title("결제 오류 수정"), "결제 오류 수정");
        assert_eq!(SIDEBAR_WIDTH_PX, 260.0);
        assert_eq!(TOP_HEADER_HEIGHT_PX, 52.0);
        assert_eq!(STATUS_BAR_HEIGHT_PX, 30.0);
    }

    #[test]
    fn resolves_new_task_target_project_in_priority_order() {
        let projects = vec![
            ProjectOverview {
                id: "p-alpha".to_string(),
                name: "Alpha".to_string(),
                branch: None,
                is_af_managed: false,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: None,
                tasks: Vec::new(),
            },
            ProjectOverview {
                id: "p-beta".to_string(),
                name: "Beta".to_string(),
                branch: None,
                is_af_managed: false,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: None,
                tasks: Vec::new(),
            },
        ];

        assert_eq!(
            resolve_new_task_target_project(Some("p-beta".to_string()), Some("p-alpha"), &projects)
                .as_deref(),
            Some("p-beta")
        );
        assert_eq!(
            resolve_new_task_target_project(None, Some("p-beta"), &projects).as_deref(),
            Some("p-beta")
        );
        assert_eq!(
            resolve_new_task_target_project(None, None, &projects).as_deref(),
            Some("p-alpha")
        );
        assert_eq!(
            resolve_new_task_target_project(Some("missing".to_string()), Some("p-beta"), &projects)
                .as_deref(),
            Some("p-beta")
        );
        assert_eq!(resolve_new_task_target_project(None, None, &[]), None);

        let mut sessions_meta = HashMap::new();
        let _side_chat_sessions: HashSet<String> = HashSet::new();
        sessions_meta.insert(
            "sess-beta".to_string(),
            SessionModelMeta {
                role: "coding".to_string(),
                provider: "codex".to_string(),
                model: None,
                effort: None,
                account_id: None,
                project_id: Some("p-beta".to_string()),
                cwd: "/tmp/beta".to_string(),
                branch: None,
                worktree_path: None,
                status: "idle".to_string(),
            },
        );
        sessions_meta.insert(
            "sess-home".to_string(),
            SessionModelMeta {
                role: "orchestrator".to_string(),
                provider: "codex".to_string(),
                model: None,
                effort: None,
                account_id: None,
                project_id: None,
                cwd: "/tmp".to_string(),
                branch: None,
                worktree_path: None,
                status: "idle".to_string(),
            },
        );
        let preserved_from_thread =
            resolve_thread_new_task_project_id(Some("sess-beta"), &sessions_meta, Some("p-alpha"));
        assert_eq!(preserved_from_thread.as_deref(), Some("p-beta"));
        assert_eq!(
            resolve_new_task_target_project(preserved_from_thread, Some("p-alpha"), &projects)
                .as_deref(),
            Some("p-beta")
        );
        assert_eq!(
            resolve_thread_new_task_project_id(Some("sess-home"), &sessions_meta, Some("p-alpha"))
                .as_deref(),
            Some("p-alpha")
        );
        assert_eq!(
            resolve_thread_new_task_project_id(Some("sess-home"), &sessions_meta, None),
            None
        );
    }

    #[test]
    fn builds_sidebar_project_tasks_with_draft_first_dedup_and_active_priority() {
        let projects = vec![ProjectOverview {
            id: "p-alpha".to_string(),
            name: "Alpha".to_string(),
            branch: Some("main".to_string()),
            is_af_managed: true,
            held: false,
            working_count: 1,
            merge_ready_count: 0,
            pending_confirm_count: 1,
            primary_session_id: Some("s-running".to_string()),
            tasks: vec![
                ProjectTaskItem {
                    id: "card-merged".to_string(),
                    session_id: None,
                    project_id: "p-alpha".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "옛 머지 작업".to_string(),
                    origin: "터미널 CLI".to_string(),
                    status_key: "MERGED".to_string(),
                    is_card_state: true,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
                ProjectTaskItem {
                    id: "card-needs".to_string(),
                    session_id: Some("s-needs".to_string()),
                    project_id: "p-alpha".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "결제 승인".to_string(),
                    origin: "터미널 CLI".to_string(),
                    status_key: "NEEDS_YOU".to_string(),
                    is_card_state: true,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
                ProjectTaskItem {
                    id: "s-needs".to_string(),
                    session_id: Some("s-needs".to_string()),
                    project_id: "p-alpha".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "결제 승인 중복 세션".to_string(),
                    origin: "앱 대화".to_string(),
                    status_key: "waiting".to_string(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
                ProjectTaskItem {
                    id: "s-idle".to_string(),
                    session_id: Some("s-idle".to_string()),
                    project_id: "p-alpha".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "최근 대기 작업".to_string(),
                    origin: "앱 대화".to_string(),
                    status_key: "idle".to_string(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
                ProjectTaskItem {
                    id: "s-running".to_string(),
                    session_id: Some("s-running".to_string()),
                    project_id: "p-alpha".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "진행 중 작업".to_string(),
                    origin: "앱 대화".to_string(),
                    status_key: "running".to_string(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
            ],
        }];

        let items = build_sidebar_project_items(&projects, Some("p-alpha"));
        assert_eq!(items.len(), 1);
        let ids: Vec<&str> = items[0].tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["draft:p-alpha", "card-needs", "s-running", "s-idle"]
        );
        assert!(projects[0].tasks.iter().any(|t| t.id == "card-merged"));
        assert!(items[0].tasks[0].is_draft);
        assert_eq!(items[0].tasks[0].title, "새 작업");
        assert_eq!(items[0].tasks[1].session_id.as_deref(), Some("s-needs"));
    }

    #[test]
    fn filters_terminal_af_cards_from_sidebar_while_preserving_project_history() {
        let make_card = |id: &str, title: &str, status_key: &str| ProjectTaskItem {
            id: id.to_string(),
            session_id: None,
            project_id: "p-alpha".to_string(),
            project_name: "Alpha".to_string(),
            title: title.to_string(),
            origin: "터미널 CLI".to_string(),
            status_key: status_key.to_string(),
            is_card_state: true,
            branch_or_worktree: None,
            af_run: None,
            af_request_id: None,
        };
        let projects = vec![ProjectOverview {
            id: "p-alpha".to_string(),
            name: "Alpha".to_string(),
            branch: Some("main".to_string()),
            is_af_managed: true,
            held: false,
            working_count: 1,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            primary_session_id: Some("s-pm".to_string()),
            tasks: vec![
                make_card("card-cancelled", "Gmail watch + Cloud Pub/Sub", "CANCELLED"),
                make_card("card-cancelled-lower", "Lowercase cancel", "cancelled"),
                make_card("card-merged", "Merged card", "MERGED"),
                make_card("card-aborted", "Aborted card", "ABORTED"),
                make_card("card-done", "Done card", "DONE"),
                make_card("card-completed", "Completed card", "completed"),
                make_card("card-working", "Active card", "WORKING"),
                ProjectTaskItem {
                    id: "s-pm".to_string(),
                    session_id: Some("s-pm".to_string()),
                    project_id: "p-alpha".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "PM 대화".to_string(),
                    origin: "앱 대화".to_string(),
                    status_key: "idle".to_string(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
            ],
        }];

        let sidebar = build_sidebar_project_items(&projects, None);
        assert_eq!(sidebar.len(), 1);
        let sidebar_ids: Vec<&str> = sidebar[0].tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(sidebar_ids, vec!["card-working", "s-pm"]);
        assert_eq!(projects[0].tasks.len(), 8);
        assert!(projects[0].tasks.iter().any(|t| t.id == "card-cancelled"));
    }

    #[test]
    fn picks_next_remaining_session_in_same_project_after_archive() {
        let make_task = |id: &str, sid: Option<&str>| ProjectTaskItem {
            id: id.to_string(),
            session_id: sid.map(str::to_string),
            project_id: "p-alpha".to_string(),
            project_name: "Alpha".to_string(),
            title: id.to_string(),
            origin: "앱 대화".to_string(),
            status_key: "idle".to_string(),
            is_card_state: false,
            branch_or_worktree: None,
            af_run: None,
            af_request_id: None,
        };
        let projects = vec![
            ProjectOverview {
                id: "p-alpha".to_string(),
                name: "Alpha".to_string(),
                branch: Some("main".to_string()),
                is_af_managed: true,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: Some("s-1".to_string()),
                tasks: vec![
                    make_task("s-1", Some("s-1")),
                    make_task("card-no-sess", None),
                    make_task("s-2", Some("s-2")),
                ],
            },
            ProjectOverview {
                id: "p-empty".to_string(),
                name: "Empty".to_string(),
                branch: None,
                is_af_managed: false,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: None,
                tasks: vec![make_task("s-only", Some("s-only"))],
            },
        ];

        assert_eq!(
            next_session_for_project(&projects, "p-alpha", None).as_deref(),
            Some("s-1")
        );
        assert_eq!(
            next_session_for_project(&projects, "p-alpha", Some("s-1")).as_deref(),
            Some("s-2")
        );
        assert_eq!(
            next_session_for_project(&projects, "p-empty", Some("s-only")),
            None
        );
        assert_eq!(next_session_for_project(&projects, "p-missing", None), None);
    }

    #[test]
    fn builds_cross_platform_app_keybindings_without_panicking() {
        let bindings = build_app_keybindings();
        assert!(bindings.len() >= 32);
    }

    #[test]
    fn resolves_orchestrator_session_id_without_leaking_project_sessions() {
        let make_session =
            |id: &str, role: &str, updated_at: &str, archived: bool| desk_protocol::Session {
                id: id.to_string(),
                project_id: if role == "orchestrator" {
                    None
                } else {
                    Some("proj-1".to_string())
                },
                role: role.to_string(),
                session_mode: None,
                parent_session_id: None,
                purpose: String::new(),
                work_key: None,
                scope: None,
                title: None,
                provider: "claude".to_string(),
                model: None,
                effort: None,
                account_id: None,
                autonomy: None,
                status: desk_protocol::SessionStatus::Idle,
                cwd: "/tmp".to_string(),
                worktree_path: None,
                branch: None,
                base_branch: None,
                runner_id: None,
                root_thread_id: None,
                forked_from: None,
                archived_at: archived.then(|| "2026-11-27T00:00:00Z".to_string()),
                af_run: None,
                created_at: updated_at.to_string(),
                updated_at: updated_at.to_string(),
                ended_at: None,
            };

        let mut snap = desk_protocol::Snapshot {
            seq: 1,
            server_version: "0.7.7".to_string(),
            generated_at: "2026-11-27T00:00:00Z".to_string(),
            settings: serde_json::json!({}),
            providers: Vec::new(),
            projects: Vec::new(),
            sessions: vec![make_session(
                "proj-sess-1",
                "pm",
                "2026-11-27T01:00:00Z",
                false,
            )],
            archived_session_counts: Default::default(),
            inbox: Vec::new(),
            af_inbox_version: None,
            automations: Vec::new(),
            scheduled: Vec::new(),
            role_sessions: None,
            runner: desk_protocol::RunnerConnectionStatus {
                state: desk_protocol::RunnerState::Connected,
                runner_id: None,
                version: None,
                providers: Vec::new(),
                last_error: None,
                responsive: Some(true),
            },
            runners: Vec::new(),
            af: None,
            host_mode: None,
            features: None,
            capabilities: None,
        };
        assert_eq!(resolve_orchestrator_session_id(&snap), None);

        snap.sessions.push(make_session(
            "orch-old",
            "orchestrator",
            "2026-11-27T01:00:00Z",
            true,
        ));
        snap.sessions.push(make_session(
            "orch-1",
            "orchestrator",
            "2026-11-27T02:00:00Z",
            false,
        ));
        snap.sessions.push(make_session(
            "orch-2",
            "orchestrator",
            "2026-11-27T03:00:00Z",
            false,
        ));
        assert_eq!(
            resolve_orchestrator_session_id(&snap).as_deref(),
            Some("orch-2")
        );

        snap.role_sessions = Some(serde_json::json!({ "orchestrator": "orch-1", "pms": {} }));
        assert_eq!(
            resolve_orchestrator_session_id(&snap).as_deref(),
            Some("orch-1")
        );
    }

    #[test]
    fn builds_delete_confirm_dialog_copy_with_highlight_and_clean_korean_terms() {
        let project_confirm = PendingDeleteConfirm::Project {
            project_id: "proj-1".into(),
            project_name: "agentflow-desk".into(),
            is_af_managed: true,
            workspace_count: 2,
        };
        let proj_copy = build_delete_confirm_copy(&project_confirm);
        assert_eq!(proj_copy.title, "프로젝트 제거");
        assert_eq!(proj_copy.confirm_label, "제거");
        assert_eq!(
            proj_copy.body,
            "이 작업은 agentflow-desk을(를) AgentFlow에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다."
        );
        assert_eq!(
            proj_copy.secondary_body.as_deref(),
            Some("이 프로젝트의 작업 2개도 AgentFlow에서 제거됩니다.")
        );
        assert_eq!(
            &proj_copy.body[proj_copy.highlight_range.clone()],
            "agentflow-desk"
        );

        let empty_project_confirm = PendingDeleteConfirm::Project {
            project_id: "proj-empty".into(),
            project_name: "empty-repo".into(),
            is_af_managed: false,
            workspace_count: 0,
        };
        let empty_proj_copy = build_delete_confirm_copy(&empty_project_confirm);
        assert_eq!(empty_proj_copy.secondary_body, None);

        let task_confirm = PendingDeleteConfirm::Task {
            project_id: "proj-1".into(),
            session_id: "sess-1".into(),
            task_title: "결제 웹훅 정리".into(),
        };
        let task_copy = build_delete_confirm_copy(&task_confirm);
        assert_eq!(task_copy.title, "대화 삭제");
        assert_eq!(task_copy.confirm_label, "삭제");
        assert_eq!(task_copy.secondary_body, None);
        assert_eq!(
            task_copy.body,
            "이 작업은 결제 웹훅 정리 대화만 삭제합니다. 파일은 디스크에 그대로 남아 있습니다."
        );
        assert_eq!(
            &task_copy.body[task_copy.highlight_range.clone()],
            "결제 웹훅 정리"
        );

        let pm_confirm = PendingDeleteConfirm::Task {
            project_id: "proj-1".into(),
            session_id: "sess-pm".into(),
            task_title: "모바일 앱 대화".into(),
        };
        let pm_copy = build_delete_confirm_copy(&pm_confirm);
        assert_eq!(pm_copy.title, "대화 삭제");
        assert_eq!(pm_copy.confirm_label, "삭제");
        assert_eq!(pm_copy.secondary_body, None);
        assert_eq!(
            pm_copy.body,
            "이 작업은 모바일 앱 대화 대화만 삭제합니다. 파일은 디스크에 그대로 남아 있습니다."
        );
        assert_eq!(
            &pm_copy.body[pm_copy.highlight_range.clone()],
            "모바일 앱 대화"
        );

        let bot_confirm = PendingDeleteConfirm::Bot {
            bot_id: "bot-deep-drill".into(),
            bot_name: "딥 드릴".into(),
        };
        let bot_copy = build_delete_confirm_copy(&bot_confirm);
        assert_eq!(bot_copy.title, "봇을 삭제할까요?");
        assert_eq!(bot_copy.confirm_label, "삭제");
        assert_eq!(bot_copy.secondary_body, None);
        assert_eq!(&bot_copy.body[bot_copy.highlight_range.clone()], "딥 드릴");
        assert_eq!(
            resolve_delete_confirm_action(bot_confirm),
            DeleteConfirmBackendAction::DeleteBot {
                bot_id: "bot-deep-drill".into(),
            }
        );

        let mut bot_pending = Some(PendingDeleteConfirm::Bot {
            bot_id: "bot-deep-drill".into(),
            bot_name: "딥 드릴".into(),
        });
        assert!(!prune_pending_bot_delete_confirm(
            &mut bot_pending,
            &["bot-deep-drill", "bot-other"]
        ));
        assert!(bot_pending.is_some());
        assert!(prune_pending_bot_delete_confirm(
            &mut bot_pending,
            &["bot-other"]
        ));
        assert!(bot_pending.is_none());

        for copy in [
            &proj_copy,
            &empty_proj_copy,
            &task_copy,
            &pm_copy,
            &bot_copy,
        ] {
            for text in [
                copy.title,
                copy.confirm_label,
                copy.body.as_str(),
                copy.secondary_body.as_deref().unwrap_or(""),
            ] {
                let lower = text.to_ascii_lowercase();
                for forbidden in ["codeden", "orca", "e-stop", "비상정지", "arbiter"] {
                    assert!(
                        !lower.contains(forbidden),
                        "forbidden token `{forbidden}` leaked in `{text}`"
                    );
                }
            }
        }
    }

    #[test]
    fn prunes_pending_delete_confirm_when_target_project_or_task_disappears() {
        let projects = vec![ProjectOverview {
            id: "proj-a".into(),
            name: "Alpha".into(),
            branch: Some("main".into()),
            is_af_managed: true,
            held: false,
            working_count: 0,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            primary_session_id: Some("sess-1".into()),
            tasks: vec![ProjectTaskItem {
                id: "sess-1".into(),
                session_id: Some("sess-1".into()),
                project_id: "proj-a".into(),
                project_name: "Alpha".into(),
                title: "대화 1".into(),
                origin: "앱 대화".into(),
                status_key: "idle".into(),
                is_card_state: false,
                branch_or_worktree: None,
                af_run: None,
                af_request_id: None,
            }],
        }];

        let mut pending = Some(PendingDeleteConfirm::Project {
            project_id: "proj-a".into(),
            project_name: "Alpha".into(),
            is_af_managed: true,
            workspace_count: 1,
        });
        assert!(!prune_pending_delete_confirm(&mut pending, &projects));
        assert!(pending.is_some());

        pending = Some(PendingDeleteConfirm::Project {
            project_id: "proj-removed".into(),
            project_name: "Gone".into(),
            is_af_managed: false,
            workspace_count: 0,
        });
        assert!(prune_pending_delete_confirm(&mut pending, &projects));
        assert_eq!(pending, None);

        pending = Some(PendingDeleteConfirm::Task {
            project_id: "proj-a".into(),
            session_id: "sess-1".into(),
            task_title: "대화 1".into(),
        });
        assert!(!prune_pending_delete_confirm(&mut pending, &projects));
        assert!(pending.is_some());

        pending = Some(PendingDeleteConfirm::Task {
            project_id: "proj-a".into(),
            session_id: "sess-gone".into(),
            task_title: "사라진 대화".into(),
        });
        assert!(prune_pending_delete_confirm(&mut pending, &projects));
        assert_eq!(pending, None);
    }

    #[test]
    fn resolves_delete_confirm_action_to_archive_session_without_pm_respawn() {
        let pm_confirm = PendingDeleteConfirm::Task {
            project_id: "proj-1".into(),
            session_id: "sess-pm".into(),
            task_title: "pm session".into(),
        };
        assert_eq!(
            resolve_delete_confirm_action(pm_confirm),
            DeleteConfirmBackendAction::ArchiveSession {
                project_id: "proj-1".into(),
                session_id: "sess-pm".into(),
            }
        );

        let project_confirm = PendingDeleteConfirm::Project {
            project_id: "proj-1".into(),
            project_name: "Alpha".into(),
            is_af_managed: true,
            workspace_count: 2,
        };
        assert_eq!(
            resolve_delete_confirm_action(project_confirm),
            DeleteConfirmBackendAction::RemoveProject {
                project_id: "proj-1".into(),
                is_af_managed: true,
            }
        );
    }

    #[test]
    fn counts_distinct_project_workspaces_from_tasks_and_primary_session() {
        let empty = ProjectOverview {
            id: "proj-0".into(),
            name: "Zero".into(),
            branch: None,
            is_af_managed: false,
            held: false,
            working_count: 0,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            primary_session_id: None,
            tasks: Vec::new(),
        };
        assert_eq!(count_project_workspaces(&empty), 0);

        let deduped = ProjectOverview {
            id: "proj-1".into(),
            name: "One".into(),
            branch: Some("main".into()),
            is_af_managed: true,
            held: false,
            working_count: 0,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            primary_session_id: Some("sess-1".into()),
            tasks: vec![
                ProjectTaskItem {
                    id: "task-1".into(),
                    session_id: Some("sess-1".into()),
                    project_id: "proj-1".into(),
                    project_name: "One".into(),
                    title: "A".into(),
                    origin: "앱 대화".into(),
                    status_key: "idle".into(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
                ProjectTaskItem {
                    id: "task-2".into(),
                    session_id: Some("sess-2".into()),
                    project_id: "proj-1".into(),
                    project_name: "One".into(),
                    title: "B".into(),
                    origin: "앱 대화".into(),
                    status_key: "idle".into(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
            ],
        };
        assert_eq!(count_project_workspaces(&deduped), 2);
    }

    #[test]
    fn project_picker_separates_recipients_from_switches_and_never_offers_archived_projects() {
        let project = |id: &str, updated: &str, pinned: bool| {
            serde_json::from_value::<desk_protocol::Project>(serde_json::json!({
                "id": id,
                "name": "이름이 같은 프로젝트",
                "path": format!("/workspace/{id}"),
                "updatedAt": updated,
                "pinned": pinned,
            }))
            .expect("snapshot project")
        };
        let mut archived = project("gone", "2026-06-01", true);
        archived.archived_at = Some("2026-06-02".into());
        let projects = [
            project("old", "2026-05-01", false),
            archived,
            project("pinned", "2026-04-01", true),
            project("new", "2026-05-30", false),
        ];
        for (picker, expected) in [
            (ProjectPicker::Recipient, vec!["", "pinned", "new", "old"]),
            (ProjectPicker::Switch, vec!["pinned", "new", "old"]),
            (ProjectPicker::Environment, vec!["pinned", "new", "old"]),
        ] {
            let entries = project_directory(&projects, picker);
            let ids: Vec<_> = entries.iter().map(|entry| entry.id.as_str()).collect();
            assert_eq!(ids, expected);
            assert_ne!(entries[1].detail, entries[2].detail);
        }
    }

    #[test]
    fn renamed_recipient_tracks_its_name_but_a_recreated_id_cannot_inherit_a_pending_request() {
        let mut recipient = ui_components::home_project_request::HomeProjectTarget {
            project_id: "p".into(),
            project_name: "이전 이름".into(),
            target_epoch: Some("original".into()),
        };
        let mut project: desk_protocol::Project = serde_json::from_value(serde_json::json!({
            "id": "p", "name": "새 이름", "path": "/workspace/p", "createdAt": "original",
        }))
        .expect("recipient");
        reconcile_home_recipient(&mut recipient, &[&project]);
        assert_eq!(recipient.project_name, "새 이름");
        project.created_at = "replacement".into();
        project.name = "다른 프로젝트".into();
        reconcile_home_recipient(&mut recipient, &[]);
        reconcile_home_recipient(&mut recipient, &[&project]);
        assert_eq!(recipient.target_epoch.as_deref(), Some("original"));
        assert_eq!(recipient.project_name, "새 이름");
    }

    #[test]
    fn cycles_projects_forward_and_backward_with_wraparound() {
        assert_eq!(cycle_project_id(&[], None, 1), None);
        let projects = ["proj-a", "proj-b", "proj-c"]
            .into_iter()
            .map(|id| ProjectOverview {
                id: id.into(),
                name: id.into(),
                branch: None,
                is_af_managed: false,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: None,
                tasks: Vec::new(),
            })
            .collect::<Vec<_>>();

        assert_eq!(
            cycle_project_id(&projects, None, 1).as_deref(),
            Some("proj-a")
        );
        assert_eq!(
            cycle_project_id(&projects, None, -1).as_deref(),
            Some("proj-c")
        );
        assert_eq!(
            cycle_project_id(&projects, Some("proj-a"), -1).as_deref(),
            Some("proj-c")
        );
        assert_eq!(
            cycle_project_id(&projects, Some("proj-c"), 1).as_deref(),
            Some("proj-a")
        );
        assert_eq!(
            cycle_project_id(&projects, Some("proj-b"), 1).as_deref(),
            Some("proj-c")
        );
        assert_eq!(
            workspace_empty_subtitle(true),
            "시작하려면 사이드바에서 프로젝트를 선택하세요."
        );
        assert_eq!(
            workspace_empty_subtitle(false),
            "시작하려면 프로젝트를 추가하세요."
        );
        let with_projects_rows = workspace_empty_shortcut_rows(true);
        assert!(
            with_projects_rows
                .iter()
                .any(|(label, keys)| *label == "새 작업 만들기" && keys.ends_with(&["N"]))
        );
        let empty_rows = workspace_empty_shortcut_rows(false);
        assert!(
            !empty_rows
                .iter()
                .any(|(label, _)| *label == "새 작업 만들기")
        );
        assert_eq!(empty_rows.len(), 2);
    }

    #[test]
    fn enters_workspace_empty_on_project_remove_only_when_viewing_that_project() {
        assert!(should_enter_workspace_empty_on_project_remove(
            CenterMode::Project,
            "proj-a",
            Some("proj-a"),
            None,
            false,
        ));
        assert!(should_enter_workspace_empty_on_project_remove(
            CenterMode::Project,
            "proj-a",
            Some("proj-b"),
            Some("proj-a"),
            false,
        ));
        assert!(should_enter_workspace_empty_on_project_remove(
            CenterMode::Project,
            "proj-a",
            None,
            None,
            true,
        ));
        assert!(!should_enter_workspace_empty_on_project_remove(
            CenterMode::Project,
            "proj-a",
            Some("proj-b"),
            None,
            false,
        ));

        for non_project_mode in [
            CenterMode::Home,
            CenterMode::Bots,
            CenterMode::Settings,
            CenterMode::Confirm,
            CenterMode::Connections,
            CenterMode::Schedule,
            CenterMode::Reports,
            CenterMode::Automations,
            CenterMode::FactoryIncidents,
            CenterMode::StudiosThink,
            CenterMode::AgentConfig,
            CenterMode::WorkspaceEmpty,
        ] {
            assert!(!should_enter_workspace_empty_on_project_remove(
                non_project_mode,
                "proj-a",
                Some("proj-a"),
                Some("proj-a"),
                true,
            ));
        }
    }

    #[test]
    fn enters_workspace_empty_without_ghost_draft_when_last_project_session_or_draft_clears() {
        assert_eq!(
            resolve_empty_project_session_fallback(
                CenterMode::Project,
                Some("proj-a"),
                Some("proj-a"),
            ),
            EmptyProjectSessionFallback::EnterWorkspaceEmpty
        );
        assert_eq!(
            resolve_empty_project_session_fallback(CenterMode::Project, Some("proj-a"), None),
            EmptyProjectSessionFallback::EnterWorkspaceEmpty
        );
        assert_eq!(
            resolve_empty_project_session_fallback(CenterMode::Project, None, None),
            EmptyProjectSessionFallback::EnterWorkspaceEmpty
        );
        assert_eq!(
            resolve_empty_project_session_fallback(
                CenterMode::Project,
                Some("proj-b"),
                Some("proj-a"),
            ),
            EmptyProjectSessionFallback::ClearSessionOnly
        );

        for non_project_mode in [
            CenterMode::Home,
            CenterMode::Bots,
            CenterMode::Settings,
            CenterMode::Confirm,
            CenterMode::Connections,
            CenterMode::Schedule,
            CenterMode::Reports,
            CenterMode::Automations,
            CenterMode::FactoryIncidents,
            CenterMode::StudiosThink,
            CenterMode::AgentConfig,
            CenterMode::WorkspaceEmpty,
        ] {
            assert_eq!(
                resolve_empty_project_session_fallback(
                    non_project_mode,
                    Some("proj-a"),
                    Some("proj-a"),
                ),
                EmptyProjectSessionFallback::ClearSessionOnly
            );
            assert_eq!(
                resolve_empty_project_session_fallback(non_project_mode, Some("proj-a"), None),
                EmptyProjectSessionFallback::ClearSessionOnly
            );
        }
    }

    #[test]
    fn selecting_project_with_zero_sessions_opens_fresh_draft_instead_of_singleton_pm() {
        let projects = vec![
            ProjectOverview {
                id: "proj-empty".into(),
                name: "EmptyRepo".into(),
                branch: Some("main".into()),
                is_af_managed: false,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: None,
                tasks: Vec::new(),
            },
            ProjectOverview {
                id: "proj-active".into(),
                name: "ActiveRepo".into(),
                branch: Some("main".into()),
                is_af_managed: true,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: Some("sess-pm-1".into()),
                tasks: vec![ProjectTaskItem {
                    id: "sess-pm-1".into(),
                    session_id: Some("sess-pm-1".into()),
                    project_id: "proj-active".into(),
                    project_name: "ActiveRepo".into(),
                    title: "첫 PM 대화".into(),
                    origin: "앱 대화".into(),
                    status_key: "idle".into(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                }],
            },
        ];

        assert_eq!(
            resolve_project_selection_target(&projects, "proj-empty", None, None),
            ProjectSelectionTarget::OpenNewTaskDraft {
                project_name: Some("EmptyRepo".into()),
            }
        );

        assert_eq!(
            resolve_project_selection_target(&projects, "proj-active", None, None),
            ProjectSelectionTarget::OpenSession {
                session_id: "sess-pm-1".into(),
                force_reload_if_same: false,
            }
        );

        assert_eq!(
            resolve_project_selection_target(
                &projects,
                "proj-active",
                Some(("proj-active".into(), Some("sess-pm-1".into()))),
                None,
            ),
            ProjectSelectionTarget::OpenSession {
                session_id: "sess-pm-1".into(),
                force_reload_if_same: true,
            }
        );

        assert_eq!(
            resolve_project_selection_target(
                &projects,
                "proj-empty",
                Some(("proj-empty".into(), None)),
                Some("proj-empty"),
            ),
            ProjectSelectionTarget::OpenNewTaskDraft {
                project_name: Some("EmptyRepo".into()),
            }
        );

        assert_eq!(
            resolve_project_selection_target(
                &projects,
                "proj-active",
                Some(("proj-active".into(), None)),
                None,
            ),
            ProjectSelectionTarget::ShowTasksPrTab
        );
    }

    #[test]
    fn resolves_selected_and_highest_priority_enabled_account_including_agy() {
        use desk_protocol::{
            AccountQuotaSnapshot, HostCompatibility, ProfileIsolation, ProviderAccount,
            ProviderAccountAuthMode, ProviderAccountStatus,
        };

        let make_item =
            |id: &str,
             provider_kind: &str,
             enabled: bool,
             priority: u32,
             auth_state: AccountAuthState,
             cooldown_until: Option<&str>,
             archived_at: Option<&str>| ProviderAccountWithStatus {
                account: ProviderAccount {
                    id: id.to_string(),
                    provider_kind: provider_kind.to_string(),
                    label: id.to_string(),
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: ProfileIsolation::HostDefault,
                    profile_dir: None,
                    vault_secret_ref: None,
                    endpoint_url: None,
                    enabled,
                    priority,
                    default_model: None,
                    default_effort: None,
                    created_at: "2026-11-29T00:00:00Z".to_string(),
                    updated_at: "2026-11-29T00:00:00Z".to_string(),
                    archived_at: archived_at.map(str::to_string),
                },
                status: ProviderAccountStatus {
                    account_id: id.to_string(),
                    auth_state,
                    account_email: None,
                    login_expires_at: None,
                    quota_snapshot: AccountQuotaSnapshot {
                        windows: Vec::new(),
                        worst_remaining_percent: None,
                        status: "ok".to_string(),
                        resets_at: None,
                    },
                    cooldown_until: cooldown_until.map(str::to_string),
                    last_checked_at: None,
                    host_compatibility: HostCompatibility::LocalAndCloud,
                    error_message: None,
                },
            };

        let accounts = vec![
            make_item(
                "agy-disabled",
                "agy",
                false,
                0,
                AccountAuthState::Ready,
                None,
                None,
            ),
            make_item(
                "agy-cooldown",
                "agy",
                true,
                0,
                AccountAuthState::Ready,
                Some("2026-11-29T03:00:00Z"),
                None,
            ),
            make_item(
                "agy-backup",
                "agy",
                true,
                2,
                AccountAuthState::Ready,
                None,
                None,
            ),
            make_item(
                "agy-primary",
                "agy",
                true,
                1,
                AccountAuthState::Ready,
                None,
                None,
            ),
            make_item(
                "agy-archived",
                "agy",
                true,
                0,
                AccountAuthState::Ready,
                None,
                Some("2026-11-29T00:00:00Z"),
            ),
            make_item(
                "claude-1",
                "claude",
                true,
                0,
                AccountAuthState::Ready,
                None,
                None,
            ),
        ];

        fn sample_registry() -> desk_protocol::ProviderRegistry {
            let make = |id: &str, display_name: &str, aliases: &[&str]| {
                desk_protocol::ProviderDescriptorDto {
                    id: id.to_string(),
                    display_name: display_name.to_string(),
                    aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
                    enabled: true,
                    setup_label: display_name.to_string(),
                    setup_subtitle: String::new(),
                    login_command: None,
                    login_deferred_to_session: false,
                    manual_refresh_only: false,
                    model_refresh: desk_protocol::ModelRefreshDto::Background,
                    capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
                    cli_sync_supported: false,
                    cli_sync_path: None,
                    config_root: None,
                }
            };
            desk_protocol::ProviderRegistry::new(vec![
                make("claude", "Claude", &["claude-code"]),
                make("codex", "Codex", &[]),
                make("agy", "Antigravity", &["antigravity"]),
            ])
        }
        let registry = sample_registry();

        assert_eq!(
            resolve_account_id_for_provider(&registry, &accounts, Some("agy"), None).as_deref(),
            Some("agy-primary")
        );
        assert_eq!(
            resolve_account_id_for_provider(&registry, &accounts, Some("agy"), Some("agy-backup"))
                .as_deref(),
            Some("agy-backup")
        );
        assert_eq!(
            resolve_account_id_for_provider(
                &registry,
                &accounts,
                Some("agy"),
                Some("agy-disabled")
            )
            .as_deref(),
            Some("agy-primary")
        );
        assert_eq!(
            resolve_account_id_for_provider(&registry, &accounts, Some("claude-code"), None)
                .as_deref(),
            Some("claude-1")
        );
        assert_eq!(
            resolve_account_id_for_provider(&registry, &accounts, None, None),
            None
        );
        assert_eq!(
            resolve_account_id_for_provider(&registry, &accounts, Some("codex"), None),
            None
        );
    }

    #[test]
    fn backend_format_iso_hhmm_with_offset_converts_utc_to_local_and_rolls_over() {
        assert_eq!(
            crate::backend::format_iso_hhmm_with_offset("2026-11-29T04:39:10.123456+00:00", 540)
                .as_deref(),
            Some("13:39")
        );
        assert_eq!(
            crate::backend::format_iso_hhmm_with_offset("2026-11-29T23:30:00Z", 540).as_deref(),
            Some("08:30")
        );
        assert_eq!(
            crate::backend::format_iso_hhmm_with_offset("2026-11-29T01:30:00Z", -300).as_deref(),
            Some("20:30")
        );
    }

    #[test]
    fn resolve_session_model_patch_preserves_account_when_provider_unchanged() {
        use desk_protocol::{
            AccountAuthState, AccountQuotaSnapshot, HostCompatibility, ProfileIsolation,
            ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
        };
        let make_acc = |id: &str, kind: &str| ProviderAccountWithStatus {
            account: ProviderAccount {
                id: id.to_string(),
                provider_kind: kind.to_string(),
                label: id.to_string(),
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: ProfileIsolation::HostDefault,
                profile_dir: None,
                vault_secret_ref: None,
                endpoint_url: None,
                enabled: true,
                priority: 0,
                default_model: None,
                default_effort: None,
                created_at: "2026-11-29T00:00:00Z".to_string(),
                updated_at: "2026-11-29T00:00:00Z".to_string(),
                archived_at: None,
            },
            status: ProviderAccountStatus {
                account_id: id.to_string(),
                auth_state: AccountAuthState::Ready,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: AccountQuotaSnapshot {
                    windows: Vec::new(),
                    worst_remaining_percent: None,
                    status: "ok".to_string(),
                    resets_at: None,
                },
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: HostCompatibility::LocalAndCloud,
                error_message: None,
            },
        };
        let make_desc =
            |id: &str, display_name: &str, aliases: &[&str]| desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
            };
        let registry = desk_protocol::ProviderRegistry::new(vec![
            make_desc("claude", "Claude", &["claude-code"]),
            make_desc("codex", "Codex", &[]),
            make_desc("agy", "Antigravity", &["antigravity"]),
        ]);
        let accounts = vec![make_acc("claude-1", "claude"), make_acc("agy-1", "agy")];
        let same = ModelSelection {
            provider: "claude".to_string(),
            model: Some("sonnet".to_string()),
            effort: Some("high".to_string()),
        };
        assert_eq!(
            resolve_session_model_patch(&registry, Some("claude"), &same, &accounts),
            (None, None)
        );
        assert_eq!(
            resolve_session_model_patch(&registry, Some("claude-code"), &same, &accounts),
            (None, None)
        );

        let to_agy = ModelSelection {
            provider: "antigravity".to_string(),
            model: Some("gemini-3".to_string()),
            effort: None,
        };
        assert_eq!(
            resolve_session_model_patch(&registry, Some("claude"), &to_agy, &accounts),
            (Some("agy".to_string()), Some(Some("agy-1".to_string())))
        );

        let to_codex_unconfigured = ModelSelection {
            provider: "codex".to_string(),
            model: Some("gpt-6.2-sol".to_string()),
            effort: Some("medium".to_string()),
        };
        assert_eq!(
            resolve_session_model_patch(
                &registry,
                Some("claude"),
                &to_codex_unconfigured,
                &accounts
            ),
            (Some("codex".to_string()), Some(None))
        );
    }

    #[test]
    fn resolve_active_session_selection_normalizes_legacy_provider_aliases() {
        use crate::model_picker::{PickerModelOption, PickerProvider};
        let providers = vec![
            PickerProvider {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                supports_effort: true,
                discovery_status: None,
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "opus".to_string(),
                    label: "Claude Opus".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "agy".to_string(),
                display_name: "AGY".to_string(),
                supports_effort: false,
                discovery_status: None,
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "gemini-3".to_string(),
                    label: "Gemini 3".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: Vec::new(),
                    default_effort: None,
                    is_default: true,
                }],
            },
        ];
        let make_desc =
            |id: &str, display_name: &str, aliases: &[&str]| desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
            };
        let registry = desk_protocol::ProviderRegistry::new(vec![
            make_desc("claude", "Claude", &["claude-code"]),
            make_desc("agy", "Antigravity", &["antigravity"]),
        ]);
        let claude_legacy = SessionModelMeta {
            role: "pm".to_string(),
            provider: "claude-code".to_string(),
            model: None,
            effort: Some("high".to_string()),
            account_id: None,
            project_id: None,
            cwd: "/tmp".to_string(),
            branch: None,
            worktree_path: None,
            status: "idle".to_string(),
        };
        assert_eq!(
            resolve_active_session_selection(&registry, &claude_legacy, &providers, None),
            Some(ModelSelection {
                provider: "claude".to_string(),
                model: Some("opus".to_string()),
                effort: Some("high".to_string()),
            })
        );

        let agy_legacy = SessionModelMeta {
            provider: "antigravity".to_string(),
            ..claude_legacy
        };
        assert_eq!(
            resolve_active_session_selection(&registry, &agy_legacy, &providers, None),
            Some(ModelSelection {
                provider: "agy".to_string(),
                model: Some("gemini-3".to_string()),
                effort: None,
            })
        );
    }

    #[test]
    fn bot_deleted_preserves_active_room_in_bots_mode() {
        assert!(!should_leave_bots_mode_after_delete(
            true,
            true,
            true,
            Some("room-1"),
        ));
        assert!(should_leave_bots_mode_after_delete(true, true, false, None));
        assert!(should_leave_bots_mode_after_delete(true, false, true, None));
        assert!(!should_leave_bots_mode_after_delete(
            false, true, true, None
        ));
        assert!(!should_leave_bots_mode_after_delete(
            true, false, false, None
        ));
    }

    #[test]
    fn studios_think_entry_is_hidden_while_scope_unfinalized() {
        assert!(!studios_think_entry_visible());
    }

    #[test]
    fn status_bar_quota_windows_and_usage_pill_adapt_across_widths_and_themes() {
        let meters = vec![
            StatusBarQuotaMeter {
                account_key: "claude-1".to_string(),
                provider_kind: "claude".to_string(),
                label: "Claude".to_string(),
                remaining_percent: Some(0),
                status_label_ko: None,
                is_warning: false,
                is_limited: true,
                primary_window: Some(StatusBarQuotaWindow {
                    window_id: "weekly".to_string(),
                    window_label_ko: "주간 남음".to_string(),
                    remaining_percent: Some(0),
                    resets_at_short: Some("12/1 13:00".to_string()),
                    severity_label_ko: Some("없음".to_string()),
                    is_warning: false,
                    is_limited: true,
                }),
                windows: vec![StatusBarQuotaWindow {
                    window_id: "weekly".to_string(),
                    window_label_ko: "주간 남음".to_string(),
                    remaining_percent: Some(0),
                    resets_at_short: Some("12/1 13:00".to_string()),
                    severity_label_ko: Some("없음".to_string()),
                    is_warning: false,
                    is_limited: true,
                }],
            },
            StatusBarQuotaMeter {
                account_key: "codex-1".to_string(),
                provider_kind: "codex".to_string(),
                label: "Codex".to_string(),
                remaining_percent: Some(45),
                status_label_ko: None,
                is_warning: false,
                is_limited: false,
                primary_window: Some(StatusBarQuotaWindow {
                    window_id: "weekly".to_string(),
                    window_label_ko: "주간 남음".to_string(),
                    remaining_percent: Some(45),
                    resets_at_short: Some("12/3 15:52".to_string()),
                    severity_label_ko: None,
                    is_warning: false,
                    is_limited: false,
                }),
                windows: vec![StatusBarQuotaWindow {
                    window_id: "weekly".to_string(),
                    window_label_ko: "주간 남음".to_string(),
                    remaining_percent: Some(45),
                    resets_at_short: Some("12/3 15:52".to_string()),
                    severity_label_ko: None,
                    is_warning: false,
                    is_limited: false,
                }],
            },
            StatusBarQuotaMeter {
                account_key: "gemini-1".to_string(),
                provider_kind: "gemini".to_string(),
                label: "Gemini".to_string(),
                remaining_percent: Some(21),
                status_label_ko: None,
                is_warning: true,
                is_limited: false,
                primary_window: Some(StatusBarQuotaWindow {
                    window_id: "weekly".to_string(),
                    window_label_ko: "주간 남음".to_string(),
                    remaining_percent: Some(21),
                    resets_at_short: Some("12/3".to_string()),
                    severity_label_ko: Some("적음".to_string()),
                    is_warning: true,
                    is_limited: false,
                }),
                windows: vec![
                    StatusBarQuotaWindow {
                        window_id: "5h".to_string(),
                        window_label_ko: "5시간 남음".to_string(),
                        remaining_percent: Some(74),
                        resets_at_short: Some("11/30 13:30".to_string()),
                        severity_label_ko: None,
                        is_warning: false,
                        is_limited: false,
                    },
                    StatusBarQuotaWindow {
                        window_id: "weekly".to_string(),
                        window_label_ko: "주간 남음".to_string(),
                        remaining_percent: Some(21),
                        resets_at_short: Some("12/3".to_string()),
                        severity_label_ko: Some("적음".to_string()),
                        is_warning: true,
                        is_limited: false,
                    },
                ],
            },
            StatusBarQuotaMeter {
                account_key: "agy-1".to_string(),
                provider_kind: "agy".to_string(),
                label: "Antigravity".to_string(),
                remaining_percent: None,
                status_label_ko: Some("로그아웃됨".to_string()),
                is_warning: true,
                is_limited: false,
                primary_window: None,
                windows: Vec::new(),
            },
        ];

        assert_eq!(
            StatusBarWidthTier::from_width(1440.0),
            StatusBarWidthTier::Wide
        );
        assert_eq!(
            StatusBarWidthTier::from_width(1024.0),
            StatusBarWidthTier::Medium
        );
        assert_eq!(
            StatusBarWidthTier::from_width(720.0),
            StatusBarWidthTier::Narrow
        );

        let mut windows = status_bar_meter_windows(&meters[2]);
        let gemini_weekly = windows.next().unwrap();
        assert!(windows.next().is_none());
        assert_eq!(
            format_status_bar_window_label(gemini_weekly, 0, StatusBarWidthTier::Wide),
            "주간 남음"
        );
        assert_eq!(
            format_status_bar_window_label(gemini_weekly, 0, StatusBarWidthTier::Narrow),
            "주간"
        );

        let mut short_window_limited = meters[2].clone();
        short_window_limited.windows[0].is_limited = true;
        short_window_limited.windows.push(StatusBarQuotaWindow {
            window_id: "account".into(),
            window_label_ko: "계정".into(),
            remaining_percent: None,
            severity_label_ko: Some("사용 제한".into()),
            resets_at_short: None,
            is_warning: false,
            is_limited: true,
        });
        let ids: Vec<_> = status_bar_meter_windows(&short_window_limited)
            .map(|w| w.window_id.as_str())
            .collect();
        assert_eq!(ids, ["weekly", "5h", "account"]);

        let sess_usage = UsageSessionSummary {
            session_id: "sess-1".to_string(),
            totals: TokenCountsSummary {
                total_tokens: 124_500,
                cost_usd: 0.42,
                ..Default::default()
            },
            turns: 4,
            latest_turn_context_tokens: None,
        };
        let today_usage = TokenCountsSummary {
            total_tokens: 1_250_000,
            cost_usd: 3.18,
            ..Default::default()
        };

        let proj_pill = format_status_bar_usage_pill(
            CenterMode::Project,
            Some("sess-1"),
            Some(&sess_usage),
            Some(&today_usage),
            StatusBarWidthTier::Wide,
        );
        assert!(proj_pill.has_data);
        assert_eq!(proj_pill.label, "세션 124k · $0.42");

        let proj_narrow = format_status_bar_usage_pill(
            CenterMode::Project,
            Some("sess-1"),
            Some(&sess_usage),
            Some(&today_usage),
            StatusBarWidthTier::Narrow,
        );
        assert_eq!(proj_narrow.label, "124k · $0.42");

        let home_pill = format_status_bar_usage_pill(
            CenterMode::Home,
            Some("orch-1"),
            Some(&sess_usage),
            Some(&today_usage),
            StatusBarWidthTier::Wide,
        );
        assert!(home_pill.has_data);
        assert_eq!(home_pill.label, "오늘 1.2M · $3.18");

        let empty_pill = format_status_bar_usage_pill(
            CenterMode::Home,
            None,
            None,
            None,
            StatusBarWidthTier::Wide,
        );
        assert!(!empty_pill.has_data);
        assert_eq!(empty_pill.label, "사용량 · 리포트");

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for width in [1440.0, 1024.0, 720.0] {
                let _ = build_status_bar_element(
                    palette,
                    rgb(palette.done),
                    "연결됨".to_string(),
                    meters.clone(),
                    false,
                    proj_pill.clone(),
                    true,
                    2,
                    width,
                    |_, _, _| {},
                    |_, _, _| {},
                    |_, _, _| {},
                );
            }
        }
    }

    #[test]
    fn single_dot_notification_bell_reflects_confirm_and_unread_open_items() {
        assert!(!has_unread_confirm_notifications(0, &[]));
        assert!(has_unread_confirm_notifications(1, &[]));

        let closed_item = InboxItemView {
            id: "i-1".to_string(),
            kind: "message".to_string(),
            status: "resolved".to_string(),
            priority: "normal".to_string(),
            title: "완료됨".to_string(),
            body: String::new(),
            project_id: None,
            session_id: None,
            request_id: None,
        };
        assert!(!has_unread_confirm_notifications(0, &[closed_item]));

        let unread_message = InboxItemView {
            id: "i-2".to_string(),
            kind: "message".to_string(),
            status: "open".to_string(),
            priority: "normal".to_string(),
            title: "새 알림".to_string(),
            body: String::new(),
            project_id: None,
            session_id: None,
            request_id: None,
        };
        assert!(has_unread_confirm_notifications(0, &[unread_message]));
    }

    #[test]
    fn lazy_hydration_gates_secondary_views_and_caps_caches() {
        assert!(!SecondaryHydrationTracker::should_hydrate_qa_now(
            CenterMode::Home,
            ProjectTab::Chat
        ));
        assert!(!SecondaryHydrationTracker::should_hydrate_qa_now(
            CenterMode::Project,
            ProjectTab::TasksPr
        ));
        assert!(SecondaryHydrationTracker::should_hydrate_qa_now(
            CenterMode::Project,
            ProjectTab::Qa
        ));
        assert!(SecondaryHydrationTracker::should_hydrate_qa_now(
            CenterMode::Bots,
            ProjectTab::Chat
        ));

        assert!(!SecondaryHydrationTracker::should_hydrate_connections_now(
            CenterMode::Home,
            false
        ));
        assert!(SecondaryHydrationTracker::should_hydrate_connections_now(
            CenterMode::Connections,
            false
        ));
        assert!(SecondaryHydrationTracker::should_hydrate_connections_now(
            CenterMode::Home,
            true
        ));

        assert!(!SecondaryHydrationTracker::should_hydrate_mcp_marketplace_now(CenterMode::Home));
        assert!(
            SecondaryHydrationTracker::should_hydrate_mcp_marketplace_now(CenterMode::Settings)
        );

        assert!(!SecondaryHydrationTracker::should_hydrate_diff_now(
            false, false
        ));
        assert!(SecondaryHydrationTracker::should_hydrate_diff_now(
            true, false
        ));

        assert!(
            !SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                CenterMode::Home,
                Some("bot-1"),
                "bot-1"
            )
        );
        assert!(
            !SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                CenterMode::Bots,
                Some("bot-1"),
                "bot-2"
            )
        );
        assert!(
            SecondaryHydrationTracker::should_fetch_bot_scope_in_background(
                CenterMode::Bots,
                Some("bot-1"),
                "bot-1"
            )
        );

        assert!(
            !SecondaryHydrationTracker::should_fetch_project_compositions(
                CenterMode::Project,
                Some("proj-a"),
                false,
                "proj-b"
            )
        );
        assert!(
            SecondaryHydrationTracker::should_fetch_project_compositions(
                CenterMode::Project,
                Some("proj-a"),
                false,
                "proj-a"
            )
        );

        let mut usage_cache = BoundedSessionUsageCache::new(3);
        for i in 0..5 {
            usage_cache.insert(
                format!("s-{i}"),
                UsageSessionSummary {
                    session_id: format!("s-{i}"),
                    ..Default::default()
                },
            );
        }
        assert!(usage_cache.get("s-0").is_none());
        assert!(usage_cache.get("s-1").is_none());
        assert!(usage_cache.get("s-2").is_some());
        assert!(usage_cache.get("s-4").is_some());

        let mut ctx_cache = BoundedSessionUsageCache::new(8);
        ctx_cache.insert(
            "missing-context-large-cumulative".to_string(),
            UsageSessionSummary {
                session_id: "missing-context-large-cumulative".to_string(),
                totals: TokenCountsSummary {
                    input_tokens: 400_000,
                    cache_read_tokens: 1_600_000,
                    output_tokens: 40_000,
                    total_tokens: 2_040_000,
                    turns: 1,
                    ..Default::default()
                },
                turns: 1,
                latest_turn_context_tokens: None,
            },
        );
        let missing_ctx = ctx_cache.latest_context_tokens("missing-context-large-cumulative");
        assert_eq!(missing_ctx, None);
        assert!(!thread_pane::should_show_compact_suggestion(
            false,
            missing_ctx,
            false
        ));

        ctx_cache.insert(
            "ten-short-turns".to_string(),
            UsageSessionSummary {
                session_id: "ten-short-turns".to_string(),
                totals: TokenCountsSummary {
                    input_tokens: 100_000,
                    cache_read_tokens: 200_000,
                    output_tokens: 40_000,
                    total_tokens: 340_000,
                    turns: 10,
                    ..Default::default()
                },
                turns: 10,
                latest_turn_context_tokens: Some(30_000),
            },
        );
        let ten_turn_ctx = ctx_cache.latest_context_tokens("ten-short-turns");
        assert_eq!(ten_turn_ctx, Some(30_000));
        assert!(!thread_pane::should_show_compact_suggestion(
            false,
            ten_turn_ctx,
            false
        ));

        ctx_cache.insert(
            "single-large-turn".to_string(),
            UsageSessionSummary {
                session_id: "single-large-turn".to_string(),
                totals: TokenCountsSummary {
                    input_tokens: 40_000,
                    cache_read_tokens: 125_000,
                    output_tokens: 2_000,
                    total_tokens: 167_000,
                    turns: 1,
                    ..Default::default()
                },
                turns: 1,
                latest_turn_context_tokens: Some(165_000),
            },
        );
        let single_turn_ctx = ctx_cache.latest_context_tokens("single-large-turn");
        assert_eq!(single_turn_ctx, Some(165_000));
        assert!(thread_pane::should_show_compact_suggestion(
            false,
            single_turn_ctx,
            false
        ));

        ctx_cache.insert(
            "ten-short-turns".to_string(),
            UsageSessionSummary {
                session_id: "ten-short-turns".to_string(),
                totals: TokenCountsSummary {
                    input_tokens: 160_000,
                    cache_read_tokens: 300_000,
                    output_tokens: 45_000,
                    total_tokens: 505_000,
                    turns: 11,
                    ..Default::default()
                },
                turns: 11,
                latest_turn_context_tokens: None,
            },
        );
        let omitted_after_update = ctx_cache.latest_context_tokens("ten-short-turns");
        assert_eq!(omitted_after_update, None);
        assert!(!thread_pane::should_show_compact_suggestion(
            false,
            omitted_after_update,
            false
        ));

        let mut verdicts = HashMap::new();
        for i in 0..(MAX_QA_VERDICTS_CACHE_ENTRIES + 20) {
            verdicts.insert(format!("run-{i}"), OverallQaVerdict::Pass);
        }
        cap_qa_verdicts_cache(&mut verdicts);
        assert!(verdicts.len() <= MAX_QA_VERDICTS_CACHE_ENTRIES);
    }

    #[test]
    fn estimate_latest_turn_context_tokens_returns_none_without_server_context() {
        let legacy_or_agy = UsageSessionSummary {
            session_id: "s-agy".to_string(),
            totals: TokenCountsSummary {
                input_tokens: 500_000,
                cache_read_tokens: 1_500_000,
                cache_write_tokens: 100_000,
                output_tokens: 20_000,
                total_tokens: 2_120_000,
                turns: 1,
                ..Default::default()
            },
            turns: 1,
            latest_turn_context_tokens: None,
        };
        assert_eq!(estimate_latest_turn_context_tokens(&legacy_or_agy), None);

        let zero_context = UsageSessionSummary {
            latest_turn_context_tokens: Some(0),
            ..legacy_or_agy.clone()
        };
        assert_eq!(estimate_latest_turn_context_tokens(&zero_context), None);

        let explicit_context = UsageSessionSummary {
            latest_turn_context_tokens: Some(182_000),
            ..legacy_or_agy
        };
        assert_eq!(
            estimate_latest_turn_context_tokens(&explicit_context),
            Some(182_000)
        );
    }

    #[test]
    fn provider_account_search_wiring_handles_focus_set_and_clear_actions() {
        let mut search_state = ProviderAccountSearchState::default();
        assert!(!search_state.is_active());

        assert!(apply_account_search_action(
            &mut search_state,
            ProviderAccountSearchAction::FocusSearch
        ));
        assert!(!apply_account_search_action(
            &mut search_state,
            ProviderAccountSearchAction::SetQuery("claude".to_string())
        ));
        assert!(search_state.is_active());
        assert_eq!(search_state.search_query, "claude");

        assert!(!apply_account_search_action(
            &mut search_state,
            ProviderAccountSearchAction::ClearQuery
        ));
        assert!(!search_state.is_active());
        assert!(search_state.search_query.is_empty());
    }

    #[test]
    fn qa_hydration_scope_and_statusbar_usage_scope_guards_hold() {
        let mut tracker = SecondaryHydrationTracker::default();
        assert!(tracker.needs_qa_hydration(&None, &None));

        tracker.mark_qa_hydrated(Some("proj-1".to_string()), Some("run-1".to_string()));
        assert!(tracker.needs_qa_hydration(&None, &None));

        tracker.mark_qa_hydrated(None, None);
        assert!(!tracker.needs_qa_hydration(&None, &None));
        assert!(tracker.needs_qa_hydration(&Some("proj-1".to_string()), &None));
        assert!(tracker.should_apply_qa_requests(&None, &None));
        assert!(
            !tracker
                .should_apply_qa_requests(&Some("proj-1".to_string()), &Some("run-1".to_string()),)
        );
        assert!(!tracker.should_apply_qa_requests(&Some("proj-1".to_string()), &None));

        tracker.mark_qa_hydrated(Some("proj-1".to_string()), Some("run-1".to_string()));
        assert!(!tracker.should_apply_qa_requests(&None, &None));
        assert!(
            tracker
                .should_apply_qa_requests(&Some("proj-1".to_string()), &Some("run-1".to_string()),)
        );

        tracker.qa_dirty = true;
        assert!(tracker.needs_qa_hydration(&None, &None));

        let today_report = UsageReportResponse {
            from: "2026-11-30".to_string(),
            to: "2026-11-30".to_string(),
            totals: Default::default(),
            by_day: Vec::new(),
            by_provider: Vec::new(),
            by_model: Vec::new(),
            by_project: Vec::new(),
        };
        assert!(!should_update_status_bar_today_usage(
            Some("proj-1"),
            Some("2026-11-30"),
            Some("2026-11-30"),
            &today_report,
            "2026-11-30",
        ));
        assert!(should_update_status_bar_today_usage(
            None,
            Some("2026-11-30"),
            Some("2026-11-30"),
            &today_report,
            "2026-11-30",
        ));
        assert!(!should_update_status_bar_session_usage(
            Some("2026-11-01"),
            Some("2026-11-30"),
        ));
        assert!(should_update_status_bar_session_usage(None, None));
    }

    #[test]
    fn stale_bots_loaded_preserves_local_bot_name_and_approval_mode_in_views_and_sidebar() {
        let make_view =
            |id: &str, name: &str, approval_mode: &str, autonomy_level: u8| BotListItemView {
                bot_id: id.to_string(),
                slug: id.to_string(),
                execution_mode: None,
                name: name.to_string(),
                role: "worker".to_string(),
                origin_template_id: None,
                conversation_id: None,
                avatar_seed: None,
                exec_host_id: None,
                state: "idle".to_string(),
                autonomy_level,
                approval_mode: Some(approval_mode.to_string()),
                write_mode: None,
                effective_write_scope: None,
                exec_tier: 1,
                policy_epoch: 1,
                soul_sha256: None,
                instructions_md: None,
                is_primary: id == "bot-1",
            };

        let existing = vec![
            make_view("bot-1", "Renamed Bot", "always_ask", 0),
            make_view("bot-2", "Old Peer", "ask_when_needed", 1),
        ];
        let incoming = vec![
            make_view("bot-1", "Stale Name", "autonomous", 2),
            make_view("bot-2", "Fresh Peer", "autonomous", 2),
        ];

        let merged = merge_bot_views_preserving_recent_patches(incoming, &existing, |bot_id| {
            bot_id != "bot-1"
        });
        assert_eq!(merged[0].name, "Renamed Bot");
        assert_eq!(merged[0].approval_mode.as_deref(), Some("always_ask"));
        assert_eq!(merged[0].autonomy_level, 0);
        assert_eq!(merged[1].name, "Fresh Peer");
        assert_eq!(merged[1].approval_mode.as_deref(), Some("autonomous"));

        let sidebar = build_bot_sidebar_items(&merged, false);
        assert_eq!(sidebar[0].title, "Renamed Bot");
        assert_eq!(
            sidebar[0].permission_hint.as_deref(),
            Some(crate::bots_pane::BotApprovalMode::from_bot(Some("always_ask"), 0).short_label())
        );
        assert_eq!(sidebar[1].title, "Fresh Peer");
        assert_eq!(
            sidebar[1].permission_hint.as_deref(),
            Some(crate::bots_pane::BotApprovalMode::from_bot(Some("autonomous"), 2).short_label())
        );
    }

    #[test]
    fn unrelated_project_qa_result_updated_does_not_hijack_active_project_qa_scope() {
        let mut tracker = SecondaryHydrationTracker::default();
        let proj_a = Some("proj-A".to_string());
        let proj_b = Some("proj-B".to_string());
        tracker.mark_qa_hydrated(proj_a.clone(), None);

        let refresh_scope = resolve_qa_result_updated_scope(
            &mut tracker,
            CenterMode::Project,
            ProjectTab::Qa,
            &proj_a,
            &None,
            &proj_b,
            "run-B",
        );
        assert!(refresh_scope.is_none());
        assert!(tracker.qa_dirty);
        assert_eq!(tracker.qa_hydrated_scope, Some((proj_a.clone(), None)));
        assert!(tracker.should_apply_qa_requests(&proj_a, &None));
        assert!(!tracker.should_apply_qa_requests(&proj_b, &Some("run-B".to_string())));

        let same_project_scope = resolve_qa_result_updated_scope(
            &mut tracker,
            CenterMode::Project,
            ProjectTab::Qa,
            &proj_a,
            &None,
            &proj_a,
            "run-A",
        );
        assert_eq!(same_project_scope, Some((proj_a.clone(), None)));
        assert!(!tracker.qa_dirty);
        assert_eq!(tracker.qa_hydrated_scope, Some((proj_a, None)));
    }

    #[test]
    fn active_model_patch_does_not_block_bots_loaded_approval_mode_on_views_and_sidebar() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, _rx) = async_channel::unbounded();
        let backend = BackendController::new(rt, tx);

        let make_view = |id: &str, name: &str, approval_mode: &str, autonomy_level: u8| {
            crate::bots_pane::BotListItemView {
                bot_id: id.to_string(),
                slug: id.to_string(),
                execution_mode: None,
                name: name.to_string(),
                role: "worker".to_string(),
                origin_template_id: None,
                conversation_id: None,
                avatar_seed: None,
                exec_host_id: None,
                state: "idle".to_string(),
                autonomy_level,
                approval_mode: Some(approval_mode.to_string()),
                write_mode: None,
                effective_write_scope: None,
                exec_tier: 1,
                policy_epoch: 1,
                soul_sha256: None,
                instructions_md: None,
                is_primary: id == "bot-1",
            }
        };

        let existing = vec![
            make_view("bot-1", "Bot One", "always_ask", 0),
            make_view("bot-2", "Bot Two", "ask_when_needed", 1),
        ];
        let incoming = vec![
            make_view("bot-1", "Bot One", "autonomous", 2),
            make_view("bot-2", "Bot Two", "ask_when_needed", 1),
        ];

        backend.begin_bot_model_patch_for_test("bot-1");
        let requested_at = std::time::Instant::now();
        assert!(!backend.should_apply_bot_model_snapshot("bot-1", requested_at));
        assert!(backend.should_apply_bot_metadata_snapshot("bot-1", requested_at));

        let views = merge_bot_views_preserving_recent_patches(incoming, &existing, |bot_id| {
            backend.should_apply_bot_metadata_snapshot(bot_id, requested_at)
        });
        assert_eq!(views[0].approval_mode.as_deref(), Some("autonomous"));
        assert_eq!(views[0].autonomy_level, 2);

        let sidebar_bots = build_bot_sidebar_items(&views, false);
        assert_eq!(
            sidebar_bots[0].permission_hint.as_deref(),
            Some(crate::bots_pane::BotApprovalMode::from_bot(Some("autonomous"), 2).short_label())
        );

        backend.finish_bot_model_patch_for_test("bot-1", true);
    }

    #[test]
    fn setup_completion_waits_for_server_and_stays_on_setup_on_error() {
        let mut state = SetupViewState {
            status: Some(desk_protocol::SetupStatusResponse {
                setup_completed: false,
                ..Default::default()
            }),
            settings_setup_completed: false,
            auto_entry_evaluated: false,
            ..Default::default()
        };
        let mut center_mode = CenterMode::Setup;
        let mut last_workspace_mode = CenterMode::WorkspaceEmpty;
        let mut pending_thread_focus = false;

        begin_setup_completion(&mut state);
        assert!(state.completing);
        assert!(!state.settings_setup_completed);
        assert!(!state.auto_entry_evaluated);

        let switched_on_err = apply_setup_completed(
            &mut state,
            &mut center_mode,
            &mut last_workspace_mode,
            &mut pending_thread_focus,
            Err("서버 저장 실패 (500)".to_string()),
        );
        assert!(!switched_on_err);
        assert!(!state.completing);
        assert!(!state.settings_setup_completed);
        assert_eq!(state.error_message.as_deref(), Some("서버 저장 실패 (500)"));
        assert_eq!(center_mode, CenterMode::Setup);
        assert!(!pending_thread_focus);

        begin_setup_completion(&mut state);
        assert!(state.error_message.is_none());
        let switched_on_incomplete = apply_setup_completed(
            &mut state,
            &mut center_mode,
            &mut last_workspace_mode,
            &mut pending_thread_focus,
            Ok(desk_protocol::SetupCompleteResponse {
                ok: Some(false),
                setup_completed: Some(false),
                setup: None,
            }),
        );
        assert!(!switched_on_incomplete);
        assert!(!state.settings_setup_completed);
        assert!(state.error_message.is_some());
        assert_eq!(center_mode, CenterMode::Setup);

        begin_setup_completion(&mut state);
        let switched_on_ok = apply_setup_completed(
            &mut state,
            &mut center_mode,
            &mut last_workspace_mode,
            &mut pending_thread_focus,
            Ok(desk_protocol::SetupCompleteResponse {
                ok: Some(true),
                setup_completed: Some(true),
                setup: None,
            }),
        );
        assert!(switched_on_ok);
        assert!(!state.completing);
        assert!(state.settings_setup_completed);
        assert!(state.auto_entry_evaluated);
        assert!(state.error_message.is_none());
        assert_eq!(center_mode, CenterMode::Home);
        assert_eq!(last_workspace_mode, CenterMode::Home);
        assert!(pending_thread_focus);
        assert!(state.status.as_ref().is_some_and(|s| s.setup_completed));
    }

    #[test]
    fn provider_login_terminal_action_copies_instead_of_launching_when_remote() {
        let mut env = HashMap::new();
        env.insert(
            "CLAUDE_CONFIG_DIR".to_string(),
            "/srv/remote/profiles/claude-work".to_string(),
        );
        let cmd = desk_protocol::AccountLoginCommandResponse {
            account_id: "acct-1".to_string(),
            command: "claude login".to_string(),
            argv: vec!["claude".to_string(), "login".to_string()],
            env_keys: vec!["CLAUDE_CONFIG_DIR".to_string()],
            env,
            cwd: "/srv/remote/workspace".to_string(),
            profile_dir: "/srv/remote/profiles/claude-work".to_string(),
        };

        let remote_action = plan_provider_login_terminal_action(true, &cmd);
        match remote_action {
            ProviderLoginTerminalAction::CopyOnlyWithNotice {
                clipboard_command,
                notice,
            } => {
                assert_eq!(
                    clipboard_command,
                    "CLAUDE_CONFIG_DIR=/srv/remote/profiles/claude-work claude login"
                );
                assert!(notice.contains("원격 연결"));
                assert!(notice.contains("클립보드"));
            }
            ProviderLoginTerminalAction::LaunchLocalTerminal { .. } => {
                panic!("remote mode must not launch local terminal with server cwd");
            }
        }

        let local_action = plan_provider_login_terminal_action(false, &cmd);
        match local_action {
            ProviderLoginTerminalAction::LaunchLocalTerminal { command, env, cwd } => {
                assert_eq!(command, "claude login");
                assert_eq!(cwd.as_deref(), Some("/srv/remote/workspace"));
                assert_eq!(
                    env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
                    Some("/srv/remote/profiles/claude-work")
                );
            }
            ProviderLoginTerminalAction::CopyOnlyWithNotice { .. } => {
                panic!("local mode should launch local terminal");
            }
        }
    }

    #[test]
    fn archived_project_marks_child_session_read_only_even_without_session_archived_at() {
        let mut archived_projects = HashSet::new();
        archived_projects.insert("proj-archived".to_string());
        let empty_archived_projects = HashSet::new();

        assert!(is_session_or_project_archived(
            false,
            false,
            "idle",
            Some("proj-archived"),
            &archived_projects,
        ));
        assert!(is_session_or_project_archived(
            false,
            true,
            "idle",
            Some("proj-archived-not-in-bootstrap"),
            &empty_archived_projects,
        ));
        assert!(!is_session_or_project_archived(
            false,
            false,
            "idle",
            Some("proj-active"),
            &archived_projects,
        ));
        assert!(is_session_or_project_archived(
            true,
            false,
            "idle",
            Some("proj-active"),
            &archived_projects,
        ));
        assert!(is_session_or_project_archived(
            false,
            false,
            "archived",
            None,
            &archived_projects,
        ));
    }

    #[test]
    fn optimistic_session_archive_suppresses_stale_snapshots_and_rolls_back_on_error() {
        let mut pending = HashSet::new();
        let mut projects = vec![ProjectOverview {
            id: "proj-1".to_string(),
            name: "Alpha".to_string(),
            branch: Some("main".to_string()),
            primary_session_id: Some("sess-1".to_string()),
            held: false,
            is_af_managed: false,
            working_count: 0,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            tasks: vec![
                ProjectTaskItem {
                    id: "sess-1".to_string(),
                    session_id: Some("sess-1".to_string()),
                    project_id: "proj-1".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "첫 대화".to_string(),
                    origin: "앱 대화".to_string(),
                    status_key: "idle".to_string(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
                ProjectTaskItem {
                    id: "sess-2".to_string(),
                    session_id: Some("sess-2".to_string()),
                    project_id: "proj-1".to_string(),
                    project_name: "Alpha".to_string(),
                    title: "둘째 대화".to_string(),
                    origin: "앱 대화".to_string(),
                    status_key: "idle".to_string(),
                    is_card_state: false,
                    branch_or_worktree: None,
                    af_run: None,
                    af_request_id: None,
                },
            ],
        }];

        let next =
            begin_optimistic_session_archive(&mut pending, &mut projects, "proj-1", "sess-1");
        assert_eq!(next.as_deref(), Some("sess-2"));
        assert_eq!(projects[0].tasks.len(), 1);
        assert_eq!(projects[0].primary_session_id.as_deref(), Some("sess-2"));
        assert!(is_session_hidden_from_workspace(None, "sess-1", &pending));
        assert!(!is_session_hidden_from_workspace(None, "sess-2", &pending));

        let rollback_on_err = finish_session_archive(&mut pending, "sess-1", false);
        assert!(rollback_on_err);
        assert!(!is_session_hidden_from_workspace(None, "sess-1", &pending));

        let last_next =
            begin_optimistic_session_archive(&mut pending, &mut projects, "proj-1", "sess-2");
        assert!(last_next.is_none());
        assert!(projects[0].tasks.is_empty());
        assert!(projects[0].primary_session_id.is_none());
        let rollback_on_ok = finish_session_archive(&mut pending, "sess-2", true);
        assert!(!rollback_on_ok);
    }

    #[test]
    fn resolve_send_message_model_selection_resolves_live_subscription_model_and_effort() {
        use crate::model_picker::PickerModelOption;
        use desk_protocol::{
            AccountAuthState, AccountQuotaSnapshot, HostCompatibility, ProfileIsolation,
            ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
        };
        let registry = desk_protocol::ProviderRegistry::default();
        let providers = vec![PickerProvider {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            supports_effort: true,
            discovery_status: Some("live".to_string()),
            discovery_error: None,
            models: vec![PickerModelOption {
                id: "opus".to_string(),
                label: "Opus 5.5".to_string(),
                resolved_id: Some("claude-opus-5-5".to_string()),
                description: None,
                efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                default_effort: Some("medium".to_string()),
                is_default: true,
            }],
        }];
        let sel = ModelSelection {
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("medium".to_string()),
        };

        let host_ctx = SessionModelContext {
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("medium".to_string()),
            account_id: None,
        };
        assert!(
            resolve_send_message_model_selection(
                &registry,
                &[],
                &providers,
                &sel,
                Some(&host_ctx),
                false,
                "일반 메시지",
            )
            .is_none()
        );
        assert!(
            resolve_send_message_model_selection(
                &registry,
                &[],
                &providers,
                &sel,
                Some(&host_ctx),
                true,
                "일반 메시지",
            )
            .is_none()
        );
        let mention_override = resolve_send_message_model_selection(
            &registry,
            &[],
            &providers,
            &sel,
            Some(&host_ctx),
            true,
            "@UI 디자인 검토해줘",
        )
        .unwrap();
        assert_eq!(mention_override.provider.as_deref(), Some("claude"));
        assert_eq!(mention_override.model, "claude-opus-5-5");
        assert_eq!(mention_override.effort.as_deref(), Some("medium"));
        assert_eq!(mention_override.account_id, "host:claude");

        let make_sub =
            |id: &str, priority: u32, isolation: ProfileIsolation| ProviderAccountWithStatus {
                account: ProviderAccount {
                    id: id.to_string(),
                    provider_kind: "claude".to_string(),
                    label: "Work".to_string(),
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: isolation,
                    profile_dir: None,
                    vault_secret_ref: None,
                    endpoint_url: None,
                    enabled: true,
                    priority,
                    default_model: None,
                    default_effort: None,
                    created_at: String::new(),
                    updated_at: String::new(),
                    archived_at: None,
                },
                status: ProviderAccountStatus {
                    account_id: id.to_string(),
                    auth_state: AccountAuthState::Ready,
                    account_email: None,
                    login_expires_at: None,
                    quota_snapshot: AccountQuotaSnapshot {
                        windows: Vec::new(),
                        worst_remaining_percent: None,
                        status: "ok".to_string(),
                        resets_at: None,
                    },
                    cooldown_until: None,
                    last_checked_at: None,
                    host_compatibility: HostCompatibility::LocalAndCloud,
                    error_message: None,
                },
            };
        let sub_p1 = make_sub("sub-claude-1", 1, ProfileIsolation::IsolatedDir);
        let sub_p2 = make_sub("sub-claude-2", 2, ProfileIsolation::IsolatedDir);
        let accounts = vec![sub_p1, sub_p2];
        let sub_p2_ctx = SessionModelContext {
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
            account_id: Some("sub-claude-2".to_string()),
        };
        let preserved = resolve_send_message_model_selection(
            &registry,
            &accounts,
            &providers,
            &sel,
            Some(&sub_p2_ctx),
            true,
            "변경된 effort 전송",
        )
        .unwrap();
        assert_eq!(preserved.account_id, "sub-claude-2");
        assert_eq!(preserved.model, "claude-opus-5-5");

        let host_preserved = resolve_send_message_model_selection(
            &registry,
            &accounts,
            &providers,
            &sel,
            Some(&SessionModelContext {
                provider: "claude".to_string(),
                model: Some("opus".to_string()),
                effort: Some("high".to_string()),
                account_id: None,
            }),
            true,
            "호스트 계정 유지",
        )
        .unwrap();
        assert_eq!(host_preserved.account_id, "host:claude");

        let switched_provider = resolve_send_message_model_selection(
            &registry,
            &accounts,
            &providers,
            &sel,
            Some(&SessionModelContext {
                provider: "codex".to_string(),
                model: Some("gpt-6-luna".to_string()),
                effort: Some("low".to_string()),
                account_id: None,
            }),
            true,
            "@UI 디자인 검토해줘",
        )
        .unwrap();
        assert_eq!(switched_provider.account_id, "sub-claude-1");
        assert_eq!(switched_provider.model, "claude-opus-5-5");
    }

    #[test]
    fn archive_rollback_restores_only_when_workspace_still_at_post_removal_state() {
        let last_session_rollback = PendingSessionArchiveRollback {
            prev_center_mode: CenterMode::Project,
            prev_last_workspace_mode: CenterMode::Project,
            prev_active_project_id: Some("proj-a".to_string()),
            prev_active_session_id: Some("sess-1".to_string()),
            prev_diff_open: true,
            post_center_mode: CenterMode::WorkspaceEmpty,
            post_active_project_id: None,
            post_active_session_id: None,
        };
        assert!(last_session_rollback.should_restore_workspace(
            CenterMode::WorkspaceEmpty,
            None,
            None,
        ));
        assert!(!last_session_rollback.should_restore_workspace(
            CenterMode::Project,
            Some("proj-b"),
            Some("sess-b1"),
        ));
        assert!(!last_session_rollback.should_restore_workspace(CenterMode::Settings, None, None,));

        let first_of_two = PendingSessionArchiveRollback {
            prev_center_mode: CenterMode::Project,
            prev_last_workspace_mode: CenterMode::Project,
            prev_active_project_id: Some("proj-a".to_string()),
            prev_active_session_id: Some("sess-1".to_string()),
            prev_diff_open: false,
            post_center_mode: CenterMode::Project,
            post_active_project_id: Some("proj-a".to_string()),
            post_active_session_id: Some("sess-2".to_string()),
        };
        let second_of_two = PendingSessionArchiveRollback {
            prev_center_mode: CenterMode::Project,
            prev_last_workspace_mode: CenterMode::Project,
            prev_active_project_id: Some("proj-a".to_string()),
            prev_active_session_id: Some("sess-2".to_string()),
            prev_diff_open: false,
            post_center_mode: CenterMode::WorkspaceEmpty,
            post_active_project_id: None,
            post_active_session_id: None,
        };
        assert!(!first_of_two.should_restore_workspace(CenterMode::WorkspaceEmpty, None, None));
        assert!(second_of_two.should_restore_workspace(CenterMode::WorkspaceEmpty, None, None));
    }

    #[test]
    fn desk_state_status_sync_clears_stuck_running_thread_without_clobbering_inflight_send() {
        assert!(should_sync_thread_status_from_desk_state(
            Some("sess-1"),
            "sess-1",
            "running",
            "idle",
            false,
        ));
        assert!(should_sync_thread_status_from_desk_state(
            Some("sess-1"),
            "sess-1",
            "working",
            "failed",
            false,
        ));
        assert!(should_sync_thread_status_from_desk_state(
            Some("sess-1"),
            "sess-1",
            "idle",
            "running",
            true,
        ));
        assert!(!should_sync_thread_status_from_desk_state(
            Some("sess-1"),
            "sess-1",
            "running",
            "idle",
            true,
        ));
        assert!(!should_sync_thread_status_from_desk_state(
            Some("sess-1"),
            "sess-1",
            "loading",
            "idle",
            false,
        ));
        assert!(!should_sync_thread_status_from_desk_state(
            Some("sess-1"),
            "sess-1",
            "draft",
            "idle",
            false,
        ));
        assert!(!should_sync_thread_status_from_desk_state(
            Some("sess-2"),
            "sess-1",
            "running",
            "idle",
            false,
        ));
        assert!(!should_sync_thread_status_from_desk_state(
            Some("sess-1"),
            "sess-1",
            "idle",
            "idle",
            false,
        ));
    }

    #[test]
    fn room_card_prefill_formatters_preserve_branch_task_summary_and_starter_prompt() {
        let coding = format_start_coding_new_branch_prefill(Some(&serde_json::json!({
            "projectId": "proj-1",
            "branchName": "feat/room-ux",
            "defaultBranch": "main",
            "task": "그룹 룸 답장 피커를 구현해 주세요."
        })));
        assert_eq!(
            coding.as_deref(),
            Some("[새 브랜치: feat/room-ux · 기준: main]\n그룹 룸 답장 피커를 구현해 주세요.")
        );

        let coding_branch_only = format_start_coding_new_branch_prefill(Some(&serde_json::json!({
            "branch": "feat/only-branch"
        })));
        assert!(
            coding_branch_only
                .as_deref()
                .is_some_and(|s| s.contains("feat/only-branch"))
        );

        let proj_distinct = format_create_new_project_starter_prefill(
            Some("모바일 결제 MVP"),
            Some("결제 화면 프로토타입을 먼저 구성해 주세요."),
        );
        assert_eq!(
            proj_distinct.as_deref(),
            Some(
                "[프로젝트 요약]\n모바일 결제 MVP\n\n[시작 지시]\n결제 화면 프로토타입을 먼저 구성해 주세요."
            )
        );

        let proj_same =
            format_create_new_project_starter_prefill(Some("동일 문구"), Some("동일 문구"));
        assert_eq!(proj_same.as_deref(), Some("동일 문구"));

        let projects = vec![
            ProjectOverview {
                id: "proj-a".to_string(),
                name: "A".to_string(),
                branch: None,
                is_af_managed: true,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: None,
                tasks: Vec::new(),
            },
            ProjectOverview {
                id: "proj-b".to_string(),
                name: "B".to_string(),
                branch: None,
                is_af_managed: true,
                held: false,
                working_count: 0,
                merge_ready_count: 0,
                pending_confirm_count: 0,
                primary_session_id: None,
                tasks: Vec::new(),
            },
        ];
        assert_eq!(
            resolve_delegated_af_run_project(Some("proj-b"), Some("proj-a"), &projects).as_deref(),
            Some("proj-b")
        );
        assert_eq!(
            resolve_delegated_af_run_project(Some("proj-missing"), Some("proj-a"), &projects),
            None
        );
        assert_eq!(
            resolve_delegated_af_run_project(None, Some("proj-a"), &projects).as_deref(),
            Some("proj-a")
        );
        assert_eq!(
            resolve_delegated_af_run_project(None, None, &projects),
            None
        );
    }

    #[test]
    fn attach_blocked_map_uses_desk_project_id_and_respects_state_root_mismatch() {
        let af: desk_protocol::AfState = serde_json::from_value(serde_json::json!({
            "projects": [{
                "id": "af-proj-hash",
                "path": "/repo/alpha",
                "cards": [{
                    "key": "card:42",
                    "origin": "card:42",
                    "run": "run-42",
                    "card_state": "IDLE"
                }],
                "runs": [
                    { "run": "run-42", "card_state": "IDLE" },
                    { "run": "run-orphan", "card_state": "IDLE" }
                ]
            }],
            "attach": {
                "running": true,
                "host_id": "h1",
                "reason": null,
                "active_runs": [],
                "blocked": [
                    {
                        "project": "af-proj-hash",
                        "card": "card:42",
                        "run": "run-42",
                        "code": "stalled",
                        "until": null,
                        "count": 5,
                        "inbox_id": "af:af-proj-hash:card:42:attach_stalled"
                    },
                    {
                        "project": "af-proj-hash",
                        "card": "card:99",
                        "run": "run-orphan",
                        "code": "no_scope",
                        "until": null,
                        "count": null,
                        "inbox_id": null
                    }
                ]
            }
        }))
        .unwrap();

        let desk_projects = vec![("desk-proj-1".to_string(), "/repo/alpha".to_string())];
        let map = build_af_attach_blocked_by_task(&af, &desk_projects);
        assert_eq!(
            map.get(&("desk-proj-1".to_string(), "card:42".to_string()))
                .map(|b| b.code.as_str()),
            Some("stalled")
        );
        assert_eq!(
            map.get(&("desk-proj-1".to_string(), "run-orphan".to_string()))
                .map(|b| b.code.as_str()),
            Some("no_scope")
        );
        assert!(
            !map.contains_key(&("af-proj-hash".to_string(), "card:42".to_string())),
            "map must key by desk project id, not af project hash"
        );

        let mut mismatched = af;
        mismatched.state_root_mismatch = Some(true);
        assert!(build_af_attach_blocked_by_task(&mismatched, &desk_projects).is_empty());
    }

    #[test]
    fn af_start_refusal_open_tasks_pr_switches_to_tasks_pr_without_breaking_normal_close() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = Arc::new(BackendController::new(rt, tx));
        let open_tasks_pr_slot = Arc::new(AtomicBool::new(false));
        let callbacks = build_af_start_modal_callbacks(&backend, &open_tasks_pr_slot);

        (callbacks.on_open_tasks_pr)();
        assert!(matches!(
            rx.try_recv().expect("close msg after open_tasks_pr"),
            BackendMsg::CloseAfStartModal
        ));
        let nav_from_cta = resolve_af_start_close_navigation(
            open_tasks_pr_slot.swap(false, Ordering::AcqRel),
            "proj-1",
            true,
            CenterMode::Project,
            CenterMode::Project,
            ProjectTab::Chat,
            Some("proj-1"),
        );
        assert_eq!(nav_from_cta.center_mode, CenterMode::Project);
        assert_eq!(nav_from_cta.project_tab, ProjectTab::TasksPr);
        assert_eq!(nav_from_cta.active_project_id.as_deref(), Some("proj-1"));

        (callbacks.on_close)();
        assert!(matches!(
            rx.try_recv().expect("close msg after normal close"),
            BackendMsg::CloseAfStartModal
        ));
        let nav_from_close = resolve_af_start_close_navigation(
            open_tasks_pr_slot.swap(false, Ordering::AcqRel),
            "proj-1",
            true,
            CenterMode::Project,
            CenterMode::Project,
            ProjectTab::Chat,
            Some("proj-1"),
        );
        assert_eq!(nav_from_close.center_mode, CenterMode::Project);
        assert_eq!(nav_from_close.project_tab, ProjectTab::Chat);
        assert_eq!(nav_from_close.active_project_id.as_deref(), Some("proj-1"));

        (callbacks.on_open_tasks_pr)();
        assert!(matches!(
            rx.try_recv()
                .expect("close msg after cta before workflow edit"),
            BackendMsg::CloseAfStartModal
        ));
        (callbacks.on_open_workflow_editor)("proj-1".to_string(), Some("flow-1".to_string()));
        assert!(matches!(
            rx.try_recv().expect("close msg after workflow edit"),
            BackendMsg::CloseAfStartModal
        ));
        assert!(matches!(
            rx.try_recv().expect("open workflow msg"),
            BackendMsg::OpenAfWorkflowModal { .. }
        ));
        let nav_from_edit = resolve_af_start_close_navigation(
            open_tasks_pr_slot.swap(false, Ordering::AcqRel),
            "proj-1",
            true,
            CenterMode::Project,
            CenterMode::Project,
            ProjectTab::Qa,
            Some("proj-1"),
        );
        assert_eq!(nav_from_edit.project_tab, ProjectTab::Qa);

        (callbacks.on_open_tasks_pr)();
        assert!(matches!(
            rx.try_recv().expect("close msg from home mode"),
            BackendMsg::CloseAfStartModal
        ));
        let nav_from_home = resolve_af_start_close_navigation(
            open_tasks_pr_slot.swap(false, Ordering::AcqRel),
            "proj-2",
            true,
            CenterMode::Home,
            CenterMode::Home,
            ProjectTab::Chat,
            Some("proj-1"),
        );
        assert_eq!(nav_from_home.center_mode, CenterMode::Project);
        assert_eq!(nav_from_home.last_workspace_mode, CenterMode::Project);
        assert_eq!(nav_from_home.project_tab, ProjectTab::TasksPr);
        assert_eq!(nav_from_home.active_project_id.as_deref(), Some("proj-2"));
    }

    #[test]
    fn home_boot_auto_ensures_orchestrator_without_connected_runner_g02() {
        assert!(should_auto_ensure_orchestrator(true, None, true, false));
        assert!(!should_auto_ensure_orchestrator(false, None, true, false));
        assert!(!should_auto_ensure_orchestrator(
            true,
            Some("orch-1"),
            true,
            false
        ));
        assert!(!should_auto_ensure_orchestrator(true, None, false, false));
        assert!(!should_auto_ensure_orchestrator(true, None, true, true));
    }

    #[test]
    fn settings_shortcuts_ssot_matches_live_app_keybindings_g77() {
        let bindings = build_app_keybindings();
        let live_keystrokes: std::collections::HashSet<String> = bindings
            .iter()
            .map(|b| {
                b.keystrokes()
                    .iter()
                    .map(|ks| ks.unparse())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();

        let normalize = |spec: &str| -> String {
            gpui::Keystroke::parse(spec)
                .expect("valid keystroke spec")
                .unparse()
        };

        let listed_keystrokes: std::collections::HashSet<String> = settings_pane::SHORTCUT_ENTRIES
            .iter()
            .filter_map(|entry| entry.binding_keystroke)
            .map(normalize)
            .collect();

        for entry in settings_pane::SHORTCUT_ENTRIES {
            if let Some(spec) = entry.binding_keystroke {
                let norm = normalize(spec);
                assert!(
                    live_keystrokes.contains(&norm),
                    "Settings shortcut '{}' ({spec} -> {norm}) is NOT bound in build_app_keybindings()",
                    entry.label_ko
                );
            }
        }

        let alt_f4 = normalize("alt-f4");
        for binding in &bindings {
            if binding.predicate().is_none() {
                let norm = binding
                    .keystrokes()
                    .iter()
                    .map(|ks| ks.unparse())
                    .collect::<Vec<_>>()
                    .join(" ");
                if norm == alt_f4 {
                    continue;
                }
                assert!(
                    listed_keystrokes.contains(&norm),
                    "Live global keybinding '{norm}' is missing from settings_pane::SHORTCUT_ENTRIES"
                );
            }
        }

        assert!(listed_keystrokes.contains(&normalize("secondary-3")));
        assert!(listed_keystrokes.contains(&normalize("secondary-,")));
        assert!(listed_keystrokes.contains(&normalize("secondary-k")));
    }

    #[test]
    fn surface_capabilities_read_snapshot_and_report_unavailable_honestly_g28_g69() {
        use desk_protocol::{
            CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
            CapabilityUnavailableReason,
        };
        let mut items = std::collections::BTreeMap::new();
        items.insert(
            CapabilityId::OncallRepro.id().to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        );
        items.insert(
            CapabilityId::AgentConfigDiff.id().to_string(),
            CapabilityState::Available,
        );
        items.insert(
            CapabilityId::AutomationsImport.id().to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::NotBuilt,
            },
        );
        let caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items,
        };

        let hs_missing = collect_unavailable_capabilities(
            Some(&caps),
            surface_capabilities_for_mode(CenterMode::HealthStudio, ProjectTab::Chat),
        );
        assert_eq!(hs_missing.len(), 1);
        assert_eq!(hs_missing[0].id, CapabilityId::OncallRepro);
        assert_eq!(hs_missing[0].reason_ko, "비활성화됨");
        assert!(
            render_surface_capability_banner(ThemePalette::for_mode(ThemeMode::Dark), &hs_missing)
                .is_some()
        );

        let ac_missing = collect_unavailable_capabilities(
            Some(&caps),
            surface_capabilities_for_mode(CenterMode::AgentConfig, ProjectTab::Chat),
        );
        assert!(ac_missing.is_empty());
        assert!(
            render_surface_capability_banner(ThemePalette::for_mode(ThemeMode::Dark), &ac_missing)
                .is_none()
        );

        let auto_missing = collect_unavailable_capabilities(
            Some(&caps),
            surface_capabilities_for_mode(CenterMode::Automations, ProjectTab::Chat),
        );
        assert_eq!(auto_missing.len(), 1);
        assert_eq!(auto_missing[0].id, CapabilityId::AutomationsImport);
        assert_eq!(auto_missing[0].reason_ko, "미지원 기능");

        assert!(
            collect_unavailable_capabilities(
                None,
                surface_capabilities_for_mode(CenterMode::HealthStudio, ProjectTab::Chat)
            )
            .is_empty()
        );
    }

    #[test]
    fn desk_state_and_host_status_revision_guards_handle_stale_and_resync_epochs() {
        let mut state_guard = MonotonicRevisionGuard::with_connection_epoch(1);
        let mk_state = |resync_count: u64, last_seq: u64| DeskState {
            snapshot: None,
            inbox: Vec::new(),
            last_seq,
            connection: ConnectionState::Open,
            resync_count,
            last_error: None,
        };

        let s10 = mk_state(0, 10);
        assert!(state_guard.accept_at_least(RevisionStamp::new(1, s10.resync_count, s10.last_seq)));

        let s5 = mk_state(0, 5);
        assert!(!state_guard.accept_at_least(RevisionStamp::new(1, s5.resync_count, s5.last_seq)));

        let resync = mk_state(1, 2);
        assert!(state_guard.accept_at_least(RevisionStamp::new(
            1,
            resync.resync_count,
            resync.last_seq
        )));

        let stale_pre_resync = mk_state(0, 99);
        assert!(!state_guard.accept_at_least(RevisionStamp::new(
            1,
            stale_pre_resync.resync_count,
            stale_pre_resync.last_seq
        )));

        state_guard.reset_for_connection_epoch(2);
        let reconnect_initial = mk_state(0, 1);
        assert!(state_guard.accept_at_least(RevisionStamp::new(
            2,
            reconnect_initial.resync_count,
            reconnect_initial.last_seq
        )));

        let mut host_guard = MonotonicRevisionGuard::with_connection_epoch(2);
        assert!(host_guard.accept_strict(RevisionStamp::new(2, 0, 1)));
        host_guard.advance_resync_epoch(2, 1);
        assert!(!host_guard.accept_strict(RevisionStamp::new(2, 0, 2)));
        assert!(host_guard.accept_strict(RevisionStamp::new(2, 1, 1)));
    }

    fn recovery_test_accounts_state() -> ProviderAccountsViewState {
        ProviderAccountsViewState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                desk_protocol::ProviderDescriptorDto {
                    id: "claude".to_string(),
                    display_name: "Claude Code".to_string(),
                    ..Default::default()
                },
                desk_protocol::ProviderDescriptorDto {
                    id: "codex".to_string(),
                    display_name: "Codex".to_string(),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        }
    }

    fn recovery_test_account(
        id: &str,
        provider: &str,
        auth_state: desk_protocol::AccountAuthState,
    ) -> desk_protocol::ProviderAccountWithStatus {
        desk_protocol::ProviderAccountWithStatus {
            account: desk_protocol::ProviderAccount {
                id: id.to_string(),
                provider_kind: provider.to_string(),
                label: provider.to_string(),
                auth_mode: desk_protocol::ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: desk_protocol::ProfileIsolation::IsolatedDir,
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
            status: desk_protocol::ProviderAccountStatus {
                account_id: id.to_string(),
                auth_state,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: desk_protocol::AccountQuotaSnapshot {
                    windows: Vec::new(),
                    worst_remaining_percent: None,
                    status: "ok".to_string(),
                    resets_at: None,
                },
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: desk_protocol::HostCompatibility::LocalOnly,
                error_message: None,
            },
        }
    }

    #[test]
    fn probe_recovery_recheck_requires_latest_probe_request_and_success() {
        assert_eq!(
            probe_recovery_recheck_account(Some(7), Some("acct-claude"), 7, true, true).as_deref(),
            Some("acct-claude")
        );
        assert_eq!(
            probe_recovery_recheck_account(Some(7), Some("acct-claude"), 7, false, true),
            None
        );
        assert_eq!(
            probe_recovery_recheck_account(Some(7), Some("acct-claude"), 8, true, true),
            None
        );
        assert_eq!(
            probe_recovery_recheck_account(None, Some("acct-claude"), 8, true, true),
            None
        );
        assert_eq!(
            probe_recovery_recheck_account(Some(7), Some("acct-claude"), 7, true, false),
            None
        );
        assert_eq!(
            probe_recovery_recheck_account(Some(7), None, 7, true, true),
            None
        );
    }

    #[test]
    fn probe_recovery_clears_expiry_only_for_probed_account_provider() {
        use desk_protocol::AccountAuthState;

        let mut state = recovery_test_accounts_state();
        state.mark_provider_auth_expired("claude");
        state.mark_provider_auth_expired("codex");
        let mut pending = PendingAuthExpiredSessions::new();
        let refreshed = vec![
            recovery_test_account("acct-claude", "claude", AccountAuthState::Ready),
            recovery_test_account("acct-codex", "codex", AccountAuthState::Ready),
        ];

        assert!(apply_probed_account_recovery(
            &mut state,
            &mut pending,
            &refreshed,
            "acct-claude",
        ));
        assert!(!state.auth_expired_providers.contains("claude"));
        assert!(state.auth_expired_providers.contains("codex"));

        let codex_still_expired = vec![recovery_test_account(
            "acct-codex",
            "codex",
            AccountAuthState::NeedsLogin,
        )];
        assert!(!apply_probed_account_recovery(
            &mut state,
            &mut pending,
            &codex_still_expired,
            "acct-codex",
        ));
        assert!(state.auth_expired_providers.contains("codex"));
    }

    fn pending_test_session_meta(provider: &str) -> SessionModelMeta {
        SessionModelMeta {
            role: "orchestrator".to_string(),
            provider: provider.to_string(),
            model: None,
            effort: None,
            account_id: None,
            project_id: None,
            cwd: "/tmp".to_string(),
            branch: None,
            worktree_path: None,
            status: "idle".to_string(),
        }
    }

    fn pending_test_setup_ok(provider: &str) -> desk_protocol::SetupStatusResponse {
        desk_protocol::SetupStatusResponse {
            setup_completed: true,
            ready: true,
            checks: vec![desk_protocol::SetupCheck {
                id: provider.to_string(),
                label: provider.to_string(),
                state: desk_protocol::SetupCheckState::Ok,
                installed: true,
                version: None,
                executable_path: None,
                logged_in: Some(true),
                auth_method: None,
                account: None,
                login_expires_at: None,
                login_deferred_to_session: false,
                message: String::new(),
                detail: None,
                fix: None,
                broken: Vec::new(),
                duration_ms: 1,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn unresolved_pending_without_recovery_marks_provider_once_resolved() {
        let mut state = recovery_test_accounts_state();
        let mut pending =
            PendingAuthExpiredSessions::from([("sess-auto".to_string(), HashSet::new())]);
        assert!(!resolve_pending_auth_expired_sessions(
            &mut state,
            &mut pending,
            &HashMap::from([("sess-auto".to_string(), pending_test_session_meta(""))]),
        ));
        assert!(pending.contains_key("sess-auto"));
        assert!(resolve_pending_auth_expired_sessions(
            &mut state,
            &mut pending,
            &HashMap::from([("sess-auto".to_string(), pending_test_session_meta("claude"))]),
        ));
        assert!(pending.is_empty());
        assert!(state.auth_expired_providers.contains("claude"));
    }

    #[test]
    fn probe_recovery_drops_pending_session_that_resolves_to_recovered_provider() {
        use desk_protocol::AccountAuthState;

        let mut state = recovery_test_accounts_state();
        state.mark_provider_auth_expired("claude");
        let mut pending =
            PendingAuthExpiredSessions::from([("sess-auto".to_string(), HashSet::new())]);
        assert!(apply_probed_account_recovery(
            &mut state,
            &mut pending,
            &[recovery_test_account(
                "acct-claude",
                "claude",
                AccountAuthState::Ready,
            )],
            "acct-claude",
        ));
        assert!(pending.contains_key("sess-auto"));
        assert!(!resolve_pending_auth_expired_sessions(
            &mut state,
            &mut pending,
            &HashMap::from([("sess-auto".to_string(), pending_test_session_meta("claude"))]),
        ));
        assert!(pending.is_empty());
        assert!(!state.auth_expired_providers.contains("claude"));
    }

    #[test]
    fn probe_recovery_of_other_provider_keeps_pending_session_expiry() {
        use desk_protocol::AccountAuthState;

        let mut state = recovery_test_accounts_state();
        state.mark_provider_auth_expired("claude");
        let mut pending =
            PendingAuthExpiredSessions::from([("sess-codex".to_string(), HashSet::new())]);
        assert!(apply_probed_account_recovery(
            &mut state,
            &mut pending,
            &[recovery_test_account(
                "acct-claude",
                "claude",
                AccountAuthState::Ready,
            )],
            "acct-claude",
        ));
        assert!(pending.contains_key("sess-codex"));
        assert!(resolve_pending_auth_expired_sessions(
            &mut state,
            &mut pending,
            &HashMap::from([("sess-codex".to_string(), pending_test_session_meta("codex"))]),
        ));
        assert!(pending.is_empty());
        assert!(state.auth_expired_providers.contains("codex"));
        assert!(!state.auth_expired_providers.contains("claude"));
    }

    #[test]
    fn pending_session_inserted_after_recovery_still_marks_provider() {
        use desk_protocol::AccountAuthState;

        let mut state = recovery_test_accounts_state();
        let mut pending = PendingAuthExpiredSessions::new();
        assert!(apply_probed_account_recovery(
            &mut state,
            &mut pending,
            &[recovery_test_account(
                "acct-claude",
                "claude",
                AccountAuthState::Ready,
            )],
            "acct-claude",
        ));
        pending.insert("sess-late".to_string(), HashSet::new());
        assert!(resolve_pending_auth_expired_sessions(
            &mut state,
            &mut pending,
            &HashMap::from([("sess-late".to_string(), pending_test_session_meta("claude"))]),
        ));
        assert!(state.auth_expired_providers.contains("claude"));
    }

    #[test]
    fn setup_status_recovery_records_recovered_provider_on_pending_sessions() {
        let mut state = recovery_test_accounts_state();
        state.mark_provider_auth_expired("claude");
        let mut pending = PendingAuthExpiredSessions::from([
            ("sess-claude".to_string(), HashSet::new()),
            ("sess-codex".to_string(), HashSet::new()),
        ]);
        clear_recovered_provider_auth_expiry(
            &mut state,
            &mut pending,
            &pending_test_setup_ok("claude"),
        );
        assert!(!state.auth_expired_providers.contains("claude"));
        assert_eq!(pending.len(), 2);

        assert!(!resolve_pending_auth_expired_sessions(
            &mut state,
            &mut pending,
            &HashMap::from([
                (
                    "sess-claude".to_string(),
                    pending_test_session_meta("claude")
                ),
                ("sess-codex".to_string(), pending_test_session_meta("")),
            ]),
        ));
        assert!(!state.auth_expired_providers.contains("claude"));
        assert!(pending.contains_key("sess-codex"));
        assert!(!pending.contains_key("sess-claude"));

        assert!(resolve_pending_auth_expired_sessions(
            &mut state,
            &mut pending,
            &HashMap::from([("sess-codex".to_string(), pending_test_session_meta("codex"))]),
        ));
        assert!(pending.is_empty());
        assert!(state.auth_expired_providers.contains("codex"));
        assert!(!state.auth_expired_providers.contains("claude"));
    }

    #[test]
    fn turn_failure_auth_required_marks_provider_expired_and_setup_ok_clears_it() {
        let mut state = ProviderAccountsViewState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                desk_protocol::ProviderDescriptorDto {
                    id: "claude".to_string(),
                    display_name: "Claude Code".to_string(),
                    ..Default::default()
                },
            ]),
            accounts: vec![desk_protocol::ProviderAccountWithStatus {
                account: desk_protocol::ProviderAccount {
                    id: "acct-claude".to_string(),
                    provider_kind: "claude".to_string(),
                    label: "Claude".to_string(),
                    auth_mode: desk_protocol::ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: desk_protocol::ProfileIsolation::IsolatedDir,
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
                status: desk_protocol::ProviderAccountStatus {
                    account_id: "acct-claude".to_string(),
                    auth_state: desk_protocol::AccountAuthState::Ready,
                    account_email: Some("dev@example.com".to_string()),
                    login_expires_at: None,
                    quota_snapshot: desk_protocol::AccountQuotaSnapshot {
                        windows: Vec::new(),
                        worst_remaining_percent: Some(50.0),
                        status: "ok".to_string(),
                        resets_at: None,
                    },
                    cooldown_until: None,
                    last_checked_at: None,
                    host_compatibility: desk_protocol::HostCompatibility::LocalOnly,
                    error_message: None,
                },
            }],
            ..Default::default()
        };

        assert!(
            !state
                .provider_toggle_rows()
                .iter()
                .find(|row| row.id == "claude")
                .expect("claude row")
                .needs_login
        );
        assert!(!apply_turn_failure_auth_expiry(
            &mut state,
            "claude",
            Some("cli_error"),
        ));
        assert!(
            !state
                .provider_toggle_rows()
                .iter()
                .find(|row| row.id == "claude")
                .expect("claude row")
                .needs_login
        );

        assert!(apply_turn_failure_auth_expiry(
            &mut state,
            "claude",
            Some("auth_required"),
        ));
        let expired_row = state
            .provider_toggle_rows()
            .into_iter()
            .find(|row| row.id == "claude")
            .expect("claude row");
        assert!(expired_row.needs_login);

        let recovered_status = desk_protocol::SetupStatusResponse {
            setup_completed: true,
            ready: true,
            checks: vec![desk_protocol::SetupCheck {
                id: "claude".to_string(),
                label: "Claude Code".to_string(),
                state: desk_protocol::SetupCheckState::Ok,
                installed: true,
                version: Some("2.1.300".to_string()),
                executable_path: None,
                logged_in: Some(true),
                auth_method: Some("oauth".to_string()),
                account: Some("dev@example.com".to_string()),
                login_expires_at: None,
                login_deferred_to_session: false,
                message: "로그인됨".to_string(),
                detail: None,
                fix: None,
                broken: Vec::new(),
                duration_ms: 1,
            }],
            ..Default::default()
        };
        let mut pending = PendingAuthExpiredSessions::new();
        clear_recovered_provider_auth_expiry(&mut state, &mut pending, &recovered_status);
        assert!(
            !state
                .provider_toggle_rows()
                .iter()
                .find(|row| row.id == "claude")
                .expect("claude row")
                .needs_login
        );
    }
}
