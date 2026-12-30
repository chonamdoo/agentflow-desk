use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, ClickEvent, Div, FontWeight, Hsla, InteractiveElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, StyledText, Window, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, ThemePalette, component_size, dim, nara_layout, primary_action_style, radius,
    space, transparent, type_scale,
};
use crate::ui_components::nara::{NaraDisplayLang, UiCopyKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectHeaderTab {
    Chat,
    TasksPr,
    Qa,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BranchTextMetrics {
    pub shown: String,
    pub bounds: Bounds<Pixels>,
    pub shaped_width: Pixels,
    pub wrapped_lines: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectHeaderLayoutProbe {
    pub groups: Vec<Bounds<Pixels>>,
    pub left_tabs: Vec<Bounds<Pixels>>,
    pub right_items: Vec<Bounds<Pixels>>,
    pub branch_text: Option<BranchTextMetrics>,
}

pub struct ProjectHeaderBarProps<'a> {
    pub palette: &'static ThemePalette,
    pub lang: NaraDisplayLang,
    pub active_tab: ProjectHeaderTab,
    pub task_count: usize,
    pub branch: Option<&'a str>,
    pub custom_workflow_count: usize,
    pub has_project: bool,
    pub can_start_work: bool,
    pub is_general_project: bool,
}

pub type ProjectHeaderClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub struct ProjectHeaderBarActions {
    pub on_chat: ProjectHeaderClickHandler,
    pub on_tasks_pr: ProjectHeaderClickHandler,
    pub on_qa: ProjectHeaderClickHandler,
    pub on_factory: ProjectHeaderClickHandler,
    pub on_workflows: Option<ProjectHeaderClickHandler>,
    pub on_new_task: ProjectHeaderClickHandler,
    pub on_delete_project: Option<ProjectHeaderClickHandler>,
}

fn nara_header_tab(
    id: &'static str,
    label: &'static str,
    active: bool,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .tab_index(0)
        .flex()
        .flex_shrink_0()
        .whitespace_nowrap()
        .items_center()
        .gap(px(space::S1_5U))
        .min_h(px(nara_layout::FILTER_CAPSULE_HEIGHT_PX))
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .bg(if active {
            rgb(palette.s2)
        } else {
            transparent()
        })
        .hover(|s| s.bg(palette.sidebar_hover_bg()))
        .focus(|s| s.bg(palette.sidebar_active_bg()))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            rgb(palette.fg)
        } else {
            rgb(palette.fg3)
        })
        .child(label)
}

fn nara_header_secondary_btn(
    id: &'static str,
    palette: &'static ThemePalette,
    danger_hover: bool,
) -> gpui::Stateful<gpui::Div> {
    let hover_bg = if danger_hover {
        palette.danger_bg()
    } else {
        palette.sidebar_hover_bg()
    };
    div()
        .id(id)
        .tab_index(0)
        .flex()
        .flex_shrink_0()
        .whitespace_nowrap()
        .items_center()
        .gap(px(space::S1U))
        .min_h(px(nara_layout::FILTER_CAPSULE_HEIGHT_PX))
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .hover(move |s| s.bg(hover_bg))
        .focus(|s| s.bg(palette.sidebar_active_bg()))
        .text_color(rgb(palette.fg2))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
}

pub fn render_project_header_tab_bar(
    props: ProjectHeaderBarProps<'_>,
    actions: ProjectHeaderBarActions,
    probe: Option<Rc<RefCell<ProjectHeaderLayoutProbe>>>,
) -> Div {
    render_project_header_tab_bar_inner(props, actions, probe, false)
}

pub fn render_project_header_tab_bar_compact(
    props: ProjectHeaderBarProps<'_>,
    actions: ProjectHeaderBarActions,
    probe: Option<Rc<RefCell<ProjectHeaderLayoutProbe>>>,
    compact_height: bool,
) -> Div {
    render_project_header_tab_bar_inner(props, actions, probe, compact_height)
}

fn render_project_header_tab_bar_inner(
    props: ProjectHeaderBarProps<'_>,
    actions: ProjectHeaderBarActions,
    probe: Option<Rc<RefCell<ProjectHeaderLayoutProbe>>>,
    compact_height: bool,
) -> Div {
    let palette = props.palette;
    let lang = props.lang;
    let chat_active = props.active_tab == ProjectHeaderTab::Chat;
    let tasks_active = props.active_tab == ProjectHeaderTab::TasksPr;
    let qa_active = props.active_tab == ProjectHeaderTab::Qa;
    let (action_bg, action_fg) = primary_action_style(palette, props.can_start_work);

    let mut left_group = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(space::S1U))
        .gap_y(px(space::S1U))
        .child(
            nara_header_tab(
                "project-tab-chat",
                UiCopyKey::ProjectTabChat.text(lang),
                chat_active,
                palette,
            )
            .on_click(actions.on_chat),
        )
        .when(!props.is_general_project, |el| {
            el.child(
                nara_header_tab(
                    "project-tab-tasks-pr",
                    UiCopyKey::ProjectTabTasksPr.text(lang),
                    tasks_active,
                    palette,
                )
                .on_click(actions.on_tasks_pr)
                .when(props.task_count > 0, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S1_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.s1))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(props.task_count.to_string()),
                    )
                }),
            )
        })
        .child(
            nara_header_tab(
                "project-tab-qa",
                UiCopyKey::ProjectTabQa.text(lang),
                qa_active,
                palette,
            )
            .on_click(actions.on_qa),
        )
        .child(
            nara_header_tab(
                "project-tab-factory-incidents",
                UiCopyKey::ProjectTabFactory.text(lang),
                false,
                palette,
            )
            .on_click(actions.on_factory),
        );

    let mut right_group = div()
        .flex()
        .flex_wrap()
        .max_w_full()
        .items_center()
        .gap_x(px(space::S2U))
        .gap_y(px(space::S1U))
        .when(!props.is_general_project, |d| {
            d.when_some(props.branch, |d, branch| {
                let branch_text = StyledText::new(branch.to_string());
                let branch_probe = probe.clone();
                d.child(
                    div()
                        .max_w(px(dim::legacy::D140))
                        .overflow_hidden()
                        .line_clamp(1)
                        .text_ellipsis()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s1))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .when_some(branch_probe, |badge, probe| {
                            let branch_layout = branch_text.layout().clone();
                            badge.on_children_prepainted(move |_, _, _| {
                                let shaped_width = branch_layout
                                    .line_layout_for_index(0)
                                    .map_or(Pixels::ZERO, |line| line.unwrapped_layout.width);
                                let wrapped_lines =
                                    branch_layout.wrapped_text().split('\n').count();
                                probe.borrow_mut().branch_text = Some(BranchTextMetrics {
                                    shown: branch_layout.text(),
                                    bounds: branch_layout.bounds(),
                                    shaped_width,
                                    wrapped_lines,
                                });
                            })
                        })
                        .child(branch_text),
                )
            })
        })
        .when(props.has_project && !props.is_general_project, |d| {
            let mut btn = nara_header_secondary_btn("project-workflows-btn", palette, false)
                .child(UiCopyKey::ProjectWorkflows.text(lang))
                .when(props.custom_workflow_count > 0, |btn| {
                    btn.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S1_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.s1))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(props.custom_workflow_count.to_string()),
                    )
                });
            if let Some(on_workflows) = actions.on_workflows {
                btn = btn.on_click(on_workflows);
            }
            d.child(btn)
        })
        .when(!props.is_general_project, |d| {
            d.child(
                div()
                    .id("project-new-task-btn")
                    .tab_index(0)
                    .flex()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .items_center()
                    .gap(px(space::S1U))
                    .min_h(px(nara_layout::FILTER_CAPSULE_HEIGHT_PX))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::MD))
                    .bg(action_bg)
                    .focus(|s| s.shadow(palette.lift_2()))
                    .text_color(action_fg)
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(actions.on_new_task)
                    .child(icon_svg(
                        IconName::Plus,
                        component_size::ICON_SM,
                        Hsla::from(action_fg),
                    ))
                    .child(UiCopyKey::ProjectNewTask.text(lang)),
            )
        })
        .when(props.has_project, |d| {
            let mut btn = nara_header_secondary_btn("project-header-delete-btn", palette, true)
                .child(icon_svg(
                    IconName::Trash,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg3)),
                ))
                .child(UiCopyKey::ProjectRemove.text(lang));
            if let Some(on_delete_project) = actions.on_delete_project {
                btn = btn.on_click(on_delete_project);
            }
            d.child(btn)
        });

    let mut bar = div()
        .w_full()
        .min_h(px(if compact_height {
            component_size::CONTROL_MD
        } else {
            nara_layout::HEADER_HEIGHT_PX
        }))
        .flex_shrink_0()
        .px(px(space::S4U))
        .py(px(if compact_height {
            space::S1U
        } else {
            space::S2U
        }))
        .bg(palette.workspace_header_bg(false))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(px(space::S2_5U))
        .gap_y(px(space::S1_5U));

    if let Some(probe) = probe {
        let left_probe = probe.clone();
        left_group = left_group.on_children_prepainted(move |children, _, _| {
            left_probe.borrow_mut().left_tabs = children;
        });
        let right_probe = probe.clone();
        right_group = right_group.on_children_prepainted(move |children, _, _| {
            right_probe.borrow_mut().right_items = children;
        });
        let bar_probe = probe;
        bar = bar.on_children_prepainted(move |children, _, _| {
            bar_probe.borrow_mut().groups = children;
        });
    }

    bar.child(left_group).child(right_group)
}
