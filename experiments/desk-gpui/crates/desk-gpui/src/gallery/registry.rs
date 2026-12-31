use std::collections::BTreeSet;

use gpui::{AnyElement, App};

use super::fixtures;
use crate::settings_pane::SettingsTab;
use crate::theme::ThemeMode;
use crate::{CenterMode, ProjectTab};

macro_rules! screens {
    ($($variant:ident => {
        key: $key:literal,
        entries: $entries:expr,
        frame: $frame:ident,
        required: [$($class:ident),* $(,)?] $(,)?
    }),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum ScreenId {
            $($variant),*
        }

        impl ScreenId {
            pub const ALL: &'static [ScreenId] = &[$(ScreenId::$variant),*];

            pub fn key(self) -> &'static str {
                match self {
                    $(ScreenId::$variant => $key),*
                }
            }

            pub fn entries(self) -> &'static [GalleryEntry] {
                match self {
                    $(ScreenId::$variant => $entries),*
                }
            }

            pub fn frame(self) -> Frame {
                match self {
                    $(ScreenId::$variant => Frame::$frame),*
                }
            }

            pub fn required_classes(self) -> &'static [StateClass] {
                match self {
                    $(ScreenId::$variant => &[$(StateClass::$class),*]),*
                }
            }
        }
    };
}

screens! {
    BotsChat => {
        key: "bots.chat",
        entries: fixtures::bots_chat::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText],
    },
    ThreadComposer => {
        key: "thread.composer",
        entries: fixtures::thread_composer::ENTRIES,
        frame: Center,
        required: [Typical, Blocked],
    },
    ThreadWorkingCard => {
        key: "thread.working-card",
        entries: fixtures::thread_working_card::ENTRIES,
        frame: Center,
        required: [Typical, Busy],
    },
    ThreadApprovals => {
        key: "thread.approvals",
        entries: fixtures::thread_approvals::ENTRIES,
        frame: Center,
        required: [Typical, Blocked],
    },
    ThreadSecretRequest => {
        key: "thread.secret-request",
        entries: fixtures::thread_secret_request::ENTRIES,
        frame: Center,
        required: [Typical, Busy, Blocked],
    },
    TodoList => {
        key: "thread.todo-list",
        entries: fixtures::todo_list::ENTRIES,
        frame: Center,
        required: [Typical, Dense, Blocked, LongText],
    },
    CompletionCheck => {
        key: "thread.completion-check",
        entries: fixtures::completion_check::ENTRIES,
        frame: Center,
        required: [Typical, Blocked, Empty, Busy],
    },
    ProjectHeader => {
        key: "project.header",
        entries: fixtures::project_header::ENTRIES,
        frame: Center,
        required: [Typical, Empty, LongText],
    },
    SettingsGeneral => {
        key: "settings.general",
        entries: fixtures::settings_general::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    SettingsOverlay => {
        key: "overlay.settings",
        entries: fixtures::settings_overlay::ENTRIES,
        frame: Modal,
        required: [Typical],
    },
    SettingsUpdates => {
        key: "settings.updates",
        entries: fixtures::settings_updates::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked],
    },
    AddBotModal => {
        key: "modal.add-bot",
        entries: fixtures::add_bot_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Dense],
    },
    NewSessionModal => {
        key: "modal.new-session",
        entries: fixtures::new_session_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, LongText, Blocked],
    },
    FactoryAutonomy => {
        key: "factory.autonomy",
        entries: fixtures::factory_autonomy::ENTRIES,
        frame: Center,
        required: [Typical, Blocked],
    },
    HealthStudio => {
        key: "health.studio",
        entries: fixtures::health_studio::ENTRIES,
        frame: Center,
        required: [Typical, Empty, LongText, Blocked],
    },
    DecisionCardRoom => {
        key: "decision.room-card",
        entries: fixtures::decision_cards::ROOM_ENTRIES,
        frame: Center,
        required: [Empty, Typical, Dense, LongText, Blocked, Busy],
    },
    DecisionCardChoice => {
        key: "decision.choice-list",
        entries: fixtures::decision_cards::CHOICE_ENTRIES,
        frame: Center,
        required: [Empty, Typical, Dense, LongText, Blocked],
    },
    InlineReport => {
        key: "thread.inline-report",
        entries: fixtures::inline_report::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked],
    },
    SessionHtmlView => {
        key: "thread.session-html",
        entries: fixtures::session_html_view::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    PmWorkTasks => {
        key: "thread.pm-work-tasks",
        entries: fixtures::pm_work_tasks::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    ConnectionsOverview => {
        key: "connections.overview",
        entries: fixtures::connections_overview::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked],
    },
    ChannelsOps => {
        key: "channels.ops",
        entries: fixtures::channels_ops::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText],
    },
    AddAccountModal => {
        key: "modal.add-account",
        entries: fixtures::add_account_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Blocked, LongText],
    },
    FailoverToast => {
        key: "overlay.failover-toast",
        entries: fixtures::failover_toast::ENTRIES,
        frame: Center,
        required: [Typical, Blocked, LongText],
    },
    BannersShowcase => {
        key: "banners.showcase",
        entries: fixtures::banners_showcase::ENTRIES,
        frame: Center,
        required: [Typical, Blocked, Busy, LongText],
    },
    FactoryStop => {
        key: "component.factory-stop",
        entries: fixtures::factory_stop::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Busy, Blocked],
    },
    SelfImprovement => {
        key: "component.self-improvement",
        entries: fixtures::self_improvement::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    HomeProjectRequest => {
        key: "component.home-project-request",
        entries: fixtures::home_project_request::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Busy, Blocked, LongText],
    },
    ProjectHome => {
        key: "component.project-home",
        entries: fixtures::project_home::ENTRIES,
        frame: Center,
        required: [Typical, Dense, Blocked, LongText],
    },
    ProjectHomeDraftModal => {
        key: "modal.project-home-draft",
        entries: fixtures::project_home::MODAL_ENTRIES,
        frame: Modal,
        required: [Typical, LongText],
    },
    BotAvatars => {
        key: "component.bot-avatars",
        entries: fixtures::bot_avatars::ENTRIES,
        frame: Center,
        required: [Typical, Dense],
    },
    IconsCatalog => {
        key: "component.icons",
        entries: fixtures::icons::ENTRIES,
        frame: Center,
        required: [Typical, Dense],
    },
    McpMarketplace => {
        key: "mcp.marketplace",
        entries: fixtures::mcp_marketplace::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    McpInstallModal => {
        key: "modal.mcp-install",
        entries: fixtures::mcp_install_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Dense, Blocked, LongText],
    },
    AddProjectModal => {
        key: "modal.add-project",
        entries: fixtures::add_project_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Busy, Blocked, LongText],
    },
    ConnectWizardModal => {
        key: "modal.connect-wizard",
        entries: fixtures::connect_wizard_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Busy, Blocked, LongText],
    },
    RemoteLoginModal => {
        key: "modal.remote-login",
        entries: fixtures::remote_login_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Dense, Busy, Blocked, LongText],
    },
    HostOnboardingModal => {
        key: "modal.host-onboarding",
        entries: fixtures::host_onboarding_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Dense, Busy, Blocked, LongText],
    },
    GlobalSearchModal => {
        key: "modal.global-search",
        entries: fixtures::global_search_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Dense, Busy, Blocked, LongText],
    },
    RoutineModal => {
        key: "modal.routine",
        entries: fixtures::routine_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Dense, Blocked, LongText],
    },
    SetupView => {
        key: "setup.onboarding",
        entries: fixtures::setup_view::ENTRIES,
        frame: Window,
        required: [Typical, Empty, Busy, Blocked, LongText],
    },
    MobilePairingView => {
        key: "modal.mobile-pairing",
        entries: fixtures::mobile_pairing_view::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Busy, Blocked, LongText],
    },
    ProviderAccountsView => {
        key: "settings.provider-accounts",
        entries: fixtures::provider_accounts_view::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    AfStartModal => {
        key: "modal.af-start",
        entries: fixtures::af_start_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    AfWorkflowModal => {
        key: "modal.af-workflow",
        entries: fixtures::af_workflow_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    WorkflowModal => {
        key: "modal.workflow",
        entries: fixtures::workflow_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Dense, Blocked, LongText],
    },
    WorkflowProgress => {
        key: "workflow.progress",
        entries: fixtures::workflow_progress::ENTRIES,
        frame: Center,
        required: [Typical, Busy, Blocked, LongText],
    },
    AgentConfig => {
        key: "agent.config",
        entries: fixtures::agent_config_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    ModelPicker => {
        key: "component.model-picker",
        entries: fixtures::model_picker::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    SelectableText => {
        key: "component.selectable-text",
        entries: fixtures::selectable_text::ENTRIES,
        frame: Center,
        required: [Typical, Dense, LongText],
    },
    TurnDiff => {
        key: "thread.turn-diff",
        entries: fixtures::turn_diff::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    BotImportViews => {
        key: "modal.bot-import",
        entries: fixtures::bot_import_views::ENTRIES,
        frame: Modal,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    ComposerAttachments => {
        key: "component.composer",
        entries: fixtures::composer::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    DiffInspector => {
        key: "inspector.diff",
        entries: fixtures::diff_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    StudiosThink => {
        key: "studios.think",
        entries: fixtures::studios_think_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText],
    },
    SidebarTasks => {
        key: "sidebar.tasks",
        entries: fixtures::task_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    WorkbenchGit => {
        key: "workbench.git",
        entries: fixtures::workbench_git_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    QaBrowserField => {
        key: "qa.browser-field",
        entries: fixtures::qa_browser_field::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText],
    },
    QaBrowserFrame => {
        key: "qa.browser-frame",
        entries: fixtures::qa_browser_frame::ENTRIES,
        frame: Center,
        required: [Typical, Dense, LongText],
    },
    QaBrowserPanel => {
        key: "qa.browser-panel",
        entries: fixtures::qa_browser_panel::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    QaPane => {
        key: "qa.pane",
        entries: fixtures::qa_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    AutomationsPane => {
        key: "pane.automations",
        entries: fixtures::automations_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText],
    },
    InboxPane => {
        key: "pane.inbox",
        entries: fixtures::inbox_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    ReportsPane => {
        key: "pane.reports",
        entries: fixtures::reports_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    SchedulePane => {
        key: "pane.schedule",
        entries: fixtures::schedule_pane::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, Blocked, LongText],
    },
    MediaPreview => {
        key: "component.media-preview",
        entries: fixtures::media_preview::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText],
    },
    ThemeCatalog => {
        key: "theme.catalog",
        entries: fixtures::theme::ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText],
    },
    LimitSwitchModal => {
        key: "modal.limit-switch",
        entries: fixtures::limit_switch_modal::ENTRIES,
        frame: Modal,
        required: [Typical, Dense, Blocked, Busy, LongText],
    },
    WorkspaceEmpty => {
        key: "workspace.empty",
        entries: fixtures::main_workspace::ENTRIES,
        frame: Center,
        required: [Typical, Empty],
    },
    NaraParts => {
        key: "nara.parts",
        entries: fixtures::nara_parts::PARTS_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraShell => {
        key: "nara.shell",
        entries: fixtures::nara_parts::SHELL_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraProjects => {
        key: "nara.projects",
        entries: fixtures::nara_projects_bots_rooms::PROJECTS_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraBots => {
        key: "nara.bots",
        entries: fixtures::nara_projects_bots_rooms::BOTS_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraRooms => {
        key: "nara.rooms",
        entries: fixtures::nara_projects_bots_rooms::ROOMS_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraChat => {
        key: "nara.chat",
        entries: fixtures::nara_chat_inbox::CHAT_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraInbox => {
        key: "nara.inbox",
        entries: fixtures::nara_chat_inbox::INBOX_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraTools => {
        key: "nara.tools",
        entries: fixtures::nara_tools::TOOLS_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraUsage => {
        key: "nara.usage",
        entries: fixtures::nara_usage::USAGE_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    NaraSettings => {
        key: "nara.settings",
        entries: fixtures::nara_settings::SETTINGS_ENTRIES,
        frame: Center,
        required: [Typical, Empty, Dense, LongText, Blocked, Busy],
    },
    ConnectionsHub => {
        key: "connections.hub",
        entries: fixtures::connections_hub::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    FirstRunAf => {
        key: "component.first-run-af",
        entries: fixtures::first_run_af::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    LiveSurface => {
        key: "component.live-surface",
        entries: fixtures::live_surface::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    MediaLightbox => {
        key: "overlay.media-lightbox",
        entries: fixtures::media_lightbox::ENTRIES,
        frame: Modal,
        required: [Typical],
    },
    ParityPanels => {
        key: "component.parity-panels",
        entries: fixtures::parity_panels::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    QuestionDock => {
        key: "component.question-dock",
        entries: fixtures::question_dock::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    SwarmBatches => {
        key: "component.swarm-batches",
        entries: fixtures::swarm_view::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    SwarmReviseEditor => {
        key: "component.swarm-revise-editor",
        entries: fixtures::swarm_revise_editor::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    TurnJumpRail => {
        key: "component.turn-jump-rail",
        entries: fixtures::turn_jump_rail::ENTRIES,
        frame: Center,
        required: [Typical],
    },
    UsageOverlay => {
        key: "overlay.usage",
        entries: fixtures::usage_overlay::ENTRIES,
        frame: Modal,
        required: [Typical],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateClass {
    Empty,
    Typical,
    Dense,
    LongText,
    Blocked,
    Busy,
}

impl StateClass {
    pub const ALL: [StateClass; 6] = [
        StateClass::Empty,
        StateClass::Typical,
        StateClass::Dense,
        StateClass::LongText,
        StateClass::Blocked,
        StateClass::Busy,
    ];

    pub const fn default_min_nodes(self) -> usize {
        match self {
            StateClass::Typical => TYPICAL_MIN_NODES,
            StateClass::Empty
            | StateClass::Dense
            | StateClass::LongText
            | StateClass::Blocked
            | StateClass::Busy => NON_TYPICAL_MIN_NODES,
        }
    }

    pub const fn min_nodes_lower_bound(self) -> usize {
        match self {
            StateClass::Typical => TYPICAL_MIN_NODES_FLOOR,
            StateClass::Empty
            | StateClass::Dense
            | StateClass::LongText
            | StateClass::Blocked
            | StateClass::Busy => NON_TYPICAL_MIN_NODES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    Center,
    Window,
    Modal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

pub const DEFAULT_VIEWPORTS: [Viewport; 5] = [
    Viewport {
        width: 900.0,
        height: 640.0,
    },
    Viewport {
        width: 1024.0,
        height: 700.0,
    },
    Viewport {
        width: 1120.0,
        height: 720.0,
    },
    Viewport {
        width: 1280.0,
        height: 800.0,
    },
    Viewport {
        width: 1440.0,
        height: 900.0,
    },
];

pub const DEFAULT_THEMES: [ThemeMode; 2] = [ThemeMode::Dark, ThemeMode::Light];

#[derive(Debug, Clone, Copy)]
pub struct ViewportSet(pub &'static [Viewport]);

impl ViewportSet {
    pub const DEFAULT: ViewportSet = ViewportSet(&DEFAULT_VIEWPORTS);
}

#[derive(Debug, Clone, Copy)]
pub struct ThemeSet(pub &'static [ThemeMode]);

impl ThemeSet {
    pub const DEFAULT: ThemeSet = ThemeSet(&DEFAULT_THEMES);
}

pub struct FixtureCx<'a> {
    pub app: &'a mut App,
    pub theme: ThemeMode,
}

pub type GalleryView = Box<dyn Fn() -> AnyElement>;

pub struct GalleryEntry {
    pub screen: ScreenId,
    pub state: &'static str,
    pub class: StateClass,
    pub build: fn(&mut FixtureCx) -> GalleryView,
    pub viewports: ViewportSet,
    pub themes: ThemeSet,
    pub sources: &'static [&'static str],
    pub expect: Option<fn() -> Vec<String>>,
    pub min_nodes: Option<usize>,
}

pub const TYPICAL_MIN_NODES: usize = 20;
pub const TYPICAL_MIN_NODES_FLOOR: usize = 10;
pub const NON_TYPICAL_MIN_NODES: usize = 1;

impl GalleryEntry {
    pub fn node_floor(&self) -> usize {
        match self.min_nodes {
            Some(min_nodes) => min_nodes.max(self.class.min_nodes_lower_bound()),
            None => self.class.default_min_nodes(),
        }
    }

    pub fn name(&self) -> String {
        format!("{}/{}", self.screen.key(), self.state)
    }

    pub fn is_reduced(&self) -> bool {
        self.viewports.0.len() < DEFAULT_VIEWPORTS.len()
            || self.themes.0.len() < DEFAULT_THEMES.len()
    }
}

pub fn item_key(entry: &GalleryEntry, viewport: Viewport, theme: ThemeMode) -> String {
    let theme = match theme {
        ThemeMode::Dark => "dark",
        ThemeMode::Light => "light",
    };
    format!(
        "{}@{:.0}x{:.0}/{theme}",
        entry.name(),
        viewport.width,
        viewport.height
    )
}

pub fn all_entries() -> impl Iterator<Item = &'static GalleryEntry> {
    ScreenId::ALL
        .iter()
        .flat_map(|screen| screen.entries().iter())
}

macro_rules! navigation_table {
    ($kind:ident, $all:ident, $screens:ident, { $($variant:ident => [$($screen:ident),* $(,)?]),* $(,)? }) => {
        pub const $all: &[$kind] = &[$($kind::$variant),*];

        pub fn $screens(value: $kind) -> &'static [ScreenId] {
            match value {
                $($kind::$variant => &[$(ScreenId::$screen),*]),*
            }
        }
    };
}

navigation_table!(CenterMode, CENTER_MODES, center_mode_screens, {
    Home => [],
    Setup => [SetupView],
    WorkspaceEmpty => [WorkspaceEmpty],
    Project => [ProjectHeader],
    Confirm => [InboxPane],
    Bots => [BotsChat, DecisionCardRoom, DecisionCardChoice],
    Connections => [ConnectionsOverview],
    Schedule => [SchedulePane],
    HealthStudio => [HealthStudio],
    Reports => [ReportsPane],
    Automations => [AutomationsPane],
    FactoryIncidents => [FactoryAutonomy],
    StudiosThink => [StudiosThink],
    Settings => [SettingsGeneral, SettingsUpdates],
    AgentConfig => [AgentConfig],
});

navigation_table!(ProjectTab, PROJECT_TABS, project_tab_screens, {
    Chat => [
        ThreadComposer,
        ThreadWorkingCard,
        ThreadApprovals,
        ThreadSecretRequest,
        TodoList,
        CompletionCheck,
        SessionHtmlView,
        PmWorkTasks,
    ],
    TasksPr => [],
    Qa => [QaPane, QaBrowserPanel],
});

navigation_table!(SettingsTab, SETTINGS_TABS, settings_tab_screens, {
    General => [SettingsGeneral],
    Models => [],
    CodeReview => [SettingsGeneral],
    Environment => [],
    Media => [],
    UpdatesNetwork => [SettingsUpdates],
    Shortcuts => [],
    About => [SettingsGeneral],
});

pub struct NavigationCoverage {
    pub registered: Vec<String>,
    pub pending: Vec<String>,
}

pub fn navigation_coverage() -> NavigationCoverage {
    let mut registered = Vec::new();
    let mut pending = Vec::new();
    let mut sort = |label: String, screens: &[ScreenId]| {
        if screens.is_empty() {
            pending.push(label);
        } else {
            registered.push(label);
        }
    };
    for mode in CENTER_MODES {
        sort(format!("CenterMode::{mode:?}"), center_mode_screens(*mode));
    }
    for tab in PROJECT_TABS {
        sort(format!("ProjectTab::{tab:?}"), project_tab_screens(*tab));
    }
    for tab in SETTINGS_TABS {
        sort(format!("SettingsTab::{tab:?}"), settings_tab_screens(*tab));
    }
    NavigationCoverage {
        registered,
        pending,
    }
}

pub fn class_gaps() -> Vec<String> {
    gaps_over(ScreenId::ALL, ScreenId::entries, ScreenId::required_classes)
}

pub fn gaps_over(
    screens: &[ScreenId],
    entries: fn(ScreenId) -> &'static [GalleryEntry],
    required: fn(ScreenId) -> &'static [StateClass],
) -> Vec<String> {
    screens
        .iter()
        .flat_map(|screen| entry_gaps(*screen, entries(*screen), required(*screen)))
        .collect()
}

pub fn entry_gaps(
    screen: ScreenId,
    entries: &[GalleryEntry],
    required: &[StateClass],
) -> Vec<String> {
    let mut gaps = Vec::new();
    let mut wanted = vec![StateClass::Typical];
    wanted.extend(
        required
            .iter()
            .filter(|class| **class != StateClass::Typical),
    );
    for class in wanted {
        if !entries.iter().any(|entry| entry.class == class) {
            gaps.push(format!("{} lacks {class:?}", screen.key()));
        }
    }
    let mut seen = BTreeSet::new();
    for entry in entries {
        if entry.screen != screen {
            gaps.push(format!("{} is listed under {}", entry.name(), screen.key()));
        }
        if entry.sources.is_empty() {
            gaps.push(format!("{} has no sources", entry.name()));
        }
        if !seen.insert(entry.state) {
            gaps.push(format!("{} is registered twice", entry.name()));
        }
        if let Some(min_nodes) = entry.min_nodes {
            let lower = entry.class.min_nodes_lower_bound();
            if min_nodes < lower {
                gaps.push(format!(
                    "{} has min_nodes={min_nodes} below the {:?} lower bound {lower}",
                    entry.name(),
                    entry.class
                ));
            }
        }
    }
    gaps
}

#[cfg(test)]
mod tests {
    use gpui::{IntoElement, div};

    use super::{
        FixtureCx, GalleryEntry, GalleryView, NON_TYPICAL_MIN_NODES, ScreenId, StateClass,
        TYPICAL_MIN_NODES, TYPICAL_MIN_NODES_FLOOR, ThemeSet, ViewportSet, class_gaps, entry_gaps,
        gaps_over,
    };

    fn blank(_: &mut FixtureCx) -> GalleryView {
        Box::new(|| div().into_any_element())
    }

    const fn entry(
        screen: ScreenId,
        state: &'static str,
        class: StateClass,
        sources: &'static [&'static str],
    ) -> GalleryEntry {
        GalleryEntry {
            screen,
            state,
            class,
            build: blank,
            viewports: ViewportSet::DEFAULT,
            themes: ThemeSet::DEFAULT,
            sources,
            expect: None,
            min_nodes: None,
        }
    }

    const SRC: &[&str] = &["bots_pane.rs"];

    const BOTS: [GalleryEntry; 2] = [
        entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC),
        entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC),
    ];

    fn table_entries(screen: ScreenId) -> &'static [GalleryEntry] {
        match screen {
            ScreenId::BotsChat => &BOTS,
            _ => &[],
        }
    }

    fn table_required(screen: ScreenId) -> &'static [StateClass] {
        match screen {
            ScreenId::BotsChat => &[StateClass::Dense],
            _ => &[],
        }
    }

    #[test]
    fn node_floor_defaults_by_class_and_enforces_lower_bound() {
        let typical = entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC);
        let busy = entry(ScreenId::BotsChat, "busy", StateClass::Busy, SRC);
        let pinned_valid = GalleryEntry {
            min_nodes: Some(TYPICAL_MIN_NODES_FLOOR + 1),
            ..entry(ScreenId::BotsChat, "pinned-valid", StateClass::Typical, SRC)
        };
        let pinned_above_default = GalleryEntry {
            min_nodes: Some(TYPICAL_MIN_NODES + 5),
            ..entry(ScreenId::BotsChat, "pinned-high", StateClass::Typical, SRC)
        };
        let pinned_too_low = GalleryEntry {
            min_nodes: Some(TYPICAL_MIN_NODES_FLOOR - 1),
            ..entry(ScreenId::BotsChat, "pinned-low", StateClass::Typical, SRC)
        };
        let busy_zero = GalleryEntry {
            min_nodes: Some(0),
            ..entry(ScreenId::BotsChat, "busy-zero", StateClass::Busy, SRC)
        };
        let busy_pinned = GalleryEntry {
            min_nodes: Some(12),
            ..entry(ScreenId::BotsChat, "busy-pinned", StateClass::Busy, SRC)
        };
        assert_eq!(typical.node_floor(), TYPICAL_MIN_NODES);
        assert_eq!(busy.node_floor(), NON_TYPICAL_MIN_NODES);
        assert_eq!(pinned_valid.node_floor(), TYPICAL_MIN_NODES_FLOOR + 1);
        assert_eq!(pinned_above_default.node_floor(), TYPICAL_MIN_NODES + 5);
        assert_eq!(pinned_too_low.node_floor(), TYPICAL_MIN_NODES_FLOOR);
        assert_eq!(busy_zero.node_floor(), NON_TYPICAL_MIN_NODES);
        assert_eq!(busy_pinned.node_floor(), 12);
    }

    #[test]
    fn min_nodes_below_typical_lower_bound_is_a_gap() {
        let entries = [
            GalleryEntry {
                min_nodes: Some(TYPICAL_MIN_NODES_FLOOR - 1),
                ..entry(ScreenId::BotsChat, "too-low", StateClass::Typical, SRC)
            },
            GalleryEntry {
                min_nodes: Some(0),
                ..entry(ScreenId::BotsChat, "zero", StateClass::Typical, SRC)
            },
            GalleryEntry {
                min_nodes: Some(TYPICAL_MIN_NODES_FLOOR),
                ..entry(ScreenId::BotsChat, "at-floor", StateClass::Typical, SRC)
            },
        ];
        assert_eq!(
            entry_gaps(ScreenId::BotsChat, &entries, &[]),
            vec![
                format!(
                    "bots.chat/too-low has min_nodes={} below the Typical lower bound {TYPICAL_MIN_NODES_FLOOR}",
                    TYPICAL_MIN_NODES_FLOOR - 1
                ),
                format!(
                    "bots.chat/zero has min_nodes=0 below the Typical lower bound {TYPICAL_MIN_NODES_FLOOR}"
                ),
            ]
        );
    }

    #[test]
    fn min_nodes_zero_on_any_non_typical_class_is_a_gap() {
        for class in StateClass::ALL
            .into_iter()
            .filter(|class| *class != StateClass::Typical)
        {
            let zero = [
                entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC),
                GalleryEntry {
                    min_nodes: Some(0),
                    ..entry(ScreenId::BotsChat, "non-typical", class, SRC)
                },
            ];
            assert_eq!(
                entry_gaps(ScreenId::BotsChat, &zero, &[class]),
                vec![format!(
                    "bots.chat/non-typical has min_nodes=0 below the {class:?} lower bound {NON_TYPICAL_MIN_NODES}"
                )]
            );
            let at_floor = [
                entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC),
                GalleryEntry {
                    min_nodes: Some(NON_TYPICAL_MIN_NODES),
                    ..entry(ScreenId::BotsChat, "non-typical", class, SRC)
                },
            ];
            assert!(entry_gaps(ScreenId::BotsChat, &at_floor, &[class]).is_empty());
        }
    }

    #[test]
    fn registered_gallery_has_no_gaps() {
        assert_eq!(class_gaps(), Vec::<String>::new());
    }

    #[test]
    fn gaps_are_collected_across_every_listed_screen() {
        assert_eq!(
            gaps_over(
                &[ScreenId::BotsChat, ScreenId::ProjectHeader],
                table_entries,
                table_required,
            ),
            vec![
                "bots.chat lacks Dense".to_string(),
                "bots.chat/typical is registered twice".to_string(),
                "project.header lacks Typical".to_string(),
            ]
        );
    }

    #[test]
    fn complete_entries_have_no_gaps() {
        let entries = [
            entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC),
            entry(ScreenId::BotsChat, "empty", StateClass::Empty, SRC),
        ];
        assert!(entry_gaps(ScreenId::BotsChat, &entries, &[StateClass::Empty]).is_empty());
    }

    #[test]
    fn typical_is_required_even_when_not_listed() {
        let entries = [entry(ScreenId::BotsChat, "empty", StateClass::Empty, SRC)];
        assert_eq!(
            entry_gaps(ScreenId::BotsChat, &entries, &[StateClass::Empty]),
            vec!["bots.chat lacks Typical".to_string()]
        );
    }

    #[test]
    fn missing_required_class_is_a_gap() {
        let entries = [entry(
            ScreenId::BotsChat,
            "typical",
            StateClass::Typical,
            SRC,
        )];
        assert_eq!(
            entry_gaps(ScreenId::BotsChat, &entries, &[StateClass::Dense]),
            vec!["bots.chat lacks Dense".to_string()]
        );
    }

    #[test]
    fn duplicate_wrong_screen_and_sourceless_entries_are_gaps() {
        let entries = [
            entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC),
            entry(ScreenId::BotsChat, "typical", StateClass::Typical, SRC),
            entry(ScreenId::ProjectHeader, "chat", StateClass::Typical, SRC),
            entry(ScreenId::BotsChat, "bare", StateClass::Typical, &[]),
        ];
        assert_eq!(
            entry_gaps(ScreenId::BotsChat, &entries, &[]),
            vec![
                "bots.chat/typical is registered twice".to_string(),
                "project.header/chat is listed under bots.chat".to_string(),
                "bots.chat/bare has no sources".to_string(),
            ]
        );
    }
}
