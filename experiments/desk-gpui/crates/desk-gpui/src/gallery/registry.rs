use gpui::{AnyElement, App};

use super::fixtures;
use crate::settings_pane::SettingsTab;
use crate::theme::ThemeMode;
use crate::{CenterMode, ProjectTab};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScreenId {
    BotsChat,
    ThreadComposer,
    ProjectHeader,
    SettingsGeneral,
    AddBotModal,
}

impl ScreenId {
    pub const ALL: [ScreenId; 5] = [
        ScreenId::BotsChat,
        ScreenId::ThreadComposer,
        ScreenId::ProjectHeader,
        ScreenId::SettingsGeneral,
        ScreenId::AddBotModal,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ScreenId::BotsChat => "bots.chat",
            ScreenId::ThreadComposer => "thread.composer",
            ScreenId::ProjectHeader => "project.header",
            ScreenId::SettingsGeneral => "settings.general",
            ScreenId::AddBotModal => "modal.add-bot",
        }
    }

    pub fn entries(self) -> &'static [GalleryEntry] {
        match self {
            ScreenId::BotsChat => fixtures::bots_chat::ENTRIES,
            ScreenId::ThreadComposer => fixtures::thread_composer::ENTRIES,
            ScreenId::ProjectHeader => fixtures::project_header::ENTRIES,
            ScreenId::SettingsGeneral => fixtures::settings_general::ENTRIES,
            ScreenId::AddBotModal => fixtures::add_bot_modal::ENTRIES,
        }
    }

    pub fn required_classes(self) -> &'static [StateClass] {
        match self {
            ScreenId::BotsChat => &[
                StateClass::Typical,
                StateClass::Empty,
                StateClass::Dense,
                StateClass::LongText,
            ],
            ScreenId::ThreadComposer => &[StateClass::Typical, StateClass::Blocked],
            ScreenId::ProjectHeader => &[
                StateClass::Typical,
                StateClass::Empty,
                StateClass::LongText,
            ],
            ScreenId::SettingsGeneral => &[StateClass::Typical],
            ScreenId::AddBotModal => &[StateClass::Typical, StateClass::Dense],
        }
    }

    pub fn frame(self) -> Frame {
        match self {
            ScreenId::BotsChat
            | ScreenId::ThreadComposer
            | ScreenId::ProjectHeader
            | ScreenId::SettingsGeneral => Frame::Center,
            ScreenId::AddBotModal => Frame::Window,
        }
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    Center,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

pub const DEFAULT_VIEWPORTS: [Viewport; 5] = [
    Viewport { width: 900.0, height: 640.0 },
    Viewport { width: 1024.0, height: 700.0 },
    Viewport { width: 1120.0, height: 720.0 },
    Viewport { width: 1280.0, height: 800.0 },
    Viewport { width: 1440.0, height: 900.0 },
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
}

impl GalleryEntry {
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
    ScreenId::ALL.into_iter().flat_map(ScreenId::entries)
}

pub const CENTER_MODES: [CenterMode; 15] = [
    CenterMode::Home,
    CenterMode::Setup,
    CenterMode::WorkspaceEmpty,
    CenterMode::Project,
    CenterMode::Confirm,
    CenterMode::Bots,
    CenterMode::Connections,
    CenterMode::Schedule,
    CenterMode::HealthStudio,
    CenterMode::Reports,
    CenterMode::Automations,
    CenterMode::FactoryIncidents,
    CenterMode::StudiosThink,
    CenterMode::Settings,
    CenterMode::AgentConfig,
];

pub const PROJECT_TABS: [ProjectTab; 3] = [ProjectTab::Chat, ProjectTab::TasksPr, ProjectTab::Qa];

pub fn center_mode_screens(mode: CenterMode) -> &'static [ScreenId] {
    match mode {
        CenterMode::Project => &[ScreenId::ProjectHeader],
        CenterMode::Bots => &[ScreenId::BotsChat],
        CenterMode::Settings => &[ScreenId::SettingsGeneral],
        CenterMode::Home
        | CenterMode::Setup
        | CenterMode::WorkspaceEmpty
        | CenterMode::Confirm
        | CenterMode::Connections
        | CenterMode::Schedule
        | CenterMode::HealthStudio
        | CenterMode::Reports
        | CenterMode::Automations
        | CenterMode::FactoryIncidents
        | CenterMode::StudiosThink
        | CenterMode::AgentConfig => &[],
    }
}

pub fn project_tab_screens(tab: ProjectTab) -> &'static [ScreenId] {
    match tab {
        ProjectTab::Chat => &[ScreenId::ThreadComposer],
        ProjectTab::TasksPr | ProjectTab::Qa => &[],
    }
}

pub fn settings_tab_screens(tab: SettingsTab) -> &'static [ScreenId] {
    match tab {
        SettingsTab::General => &[ScreenId::SettingsGeneral],
        SettingsTab::Models
        | SettingsTab::Environment
        | SettingsTab::Media
        | SettingsTab::UpdatesNetwork
        | SettingsTab::Shortcuts => &[],
    }
}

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
        sort(format!("CenterMode::{mode:?}"), center_mode_screens(mode));
    }
    for tab in PROJECT_TABS {
        sort(format!("ProjectTab::{tab:?}"), project_tab_screens(tab));
    }
    for tab in SettingsTab::ALL {
        sort(format!("SettingsTab::{tab:?}"), settings_tab_screens(tab));
    }
    NavigationCoverage {
        registered,
        pending,
    }
}

pub fn class_gaps() -> Vec<String> {
    let mut gaps = Vec::new();
    for screen in ScreenId::ALL {
        for class in screen.required_classes() {
            if !screen.entries().iter().any(|entry| entry.class == *class) {
                gaps.push(format!("{} lacks {class:?}", screen.key()));
            }
        }
        for entry in screen.entries() {
            if entry.screen != screen {
                gaps.push(format!(
                    "{} is listed under {}",
                    entry.name(),
                    screen.key()
                ));
            }
            if entry.sources.is_empty() {
                gaps.push(format!("{} has no sources", entry.name()));
            }
        }
    }
    gaps
}
