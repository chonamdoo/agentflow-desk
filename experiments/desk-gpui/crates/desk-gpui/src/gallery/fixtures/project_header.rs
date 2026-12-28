use gpui::{App, ClickEvent, IntoElement, Window};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::project_header_bar::{
    ProjectHeaderBarActions, ProjectHeaderBarProps, ProjectHeaderClickHandler, ProjectHeaderTab,
    render_project_header_tab_bar,
};
use crate::theme::ThemePalette;

const SOURCES: &[&str] = &["project_header_bar.rs"];

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::ProjectHeader,
        state: "chat",
        class: StateClass::Typical,
        build: chat,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: None,
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ProjectHeader,
        state: "long-branch",
        class: StateClass::LongText,
        build: long_branch,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: None,
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ProjectHeader,
        state: "no-project",
        class: StateClass::Empty,
        build: no_project,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: None,
        min_nodes: None,
    },
];

#[derive(Clone, Copy)]
struct HeaderState {
    active_tab: ProjectHeaderTab,
    task_count: usize,
    branch: Option<&'static str>,
    custom_workflow_count: usize,
    has_project: bool,
    can_start_work: bool,
}

fn chat(fx: &mut FixtureCx) -> GalleryView {
    header(
        fx,
        HeaderState {
            active_tab: ProjectHeaderTab::Chat,
            task_count: 12,
            branch: Some("main"),
            custom_workflow_count: 2,
            has_project: true,
            can_start_work: true,
        },
    )
}

fn long_branch(fx: &mut FixtureCx) -> GalleryView {
    header(
        fx,
        HeaderState {
            active_tab: ProjectHeaderTab::TasksPr,
            task_count: 128,
            branch: Some("feature/very-long-branch-name-for-clip-verification-한국어-브랜치"),
            custom_workflow_count: 3,
            has_project: true,
            can_start_work: false,
        },
    )
}

fn no_project(fx: &mut FixtureCx) -> GalleryView {
    header(
        fx,
        HeaderState {
            active_tab: ProjectHeaderTab::Chat,
            task_count: 0,
            branch: None,
            custom_workflow_count: 0,
            has_project: false,
            can_start_work: false,
        },
    )
}

fn header(fx: &mut FixtureCx, state: HeaderState) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        render_project_header_tab_bar(
            ProjectHeaderBarProps {
                palette,
                lang: crate::ui_components::nara::NaraDisplayLang::Ko,
                active_tab: state.active_tab,
                task_count: state.task_count,
                branch: state.branch,
                custom_workflow_count: state.custom_workflow_count,
                has_project: state.has_project,
                can_start_work: state.can_start_work,
                is_general_project: false,
            },
            ProjectHeaderBarActions {
                on_chat: noop(),
                on_tasks_pr: noop(),
                on_qa: noop(),
                on_factory: noop(),
                on_workflows: Some(noop()),
                on_new_task: noop(),
                on_delete_project: Some(noop()),
            },
            None,
        )
        .into_any_element()
    })
}

fn noop() -> ProjectHeaderClickHandler {
    Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
}
