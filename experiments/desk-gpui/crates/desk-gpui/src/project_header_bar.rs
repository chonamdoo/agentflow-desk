use crate::theme::dim;
use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, ClickEvent, Div, FontWeight, Hsla, InteractiveElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, StyledText, Window, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, primary_action_style, radius, space, type_scale};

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
    pub active_tab: ProjectHeaderTab,
    pub task_count: usize,
    pub branch: Option<&'a str>,
    pub custom_workflow_count: usize,
    pub has_project: bool,
    pub can_start_work: bool,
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

pub fn render_project_header_tab_bar(
    props: ProjectHeaderBarProps<'_>,
    actions: ProjectHeaderBarActions,
    probe: Option<Rc<RefCell<ProjectHeaderLayoutProbe>>>,
) -> Div {
    let palette = props.palette;
    let chat_active = props.active_tab == ProjectHeaderTab::Chat;
    let tasks_active = props.active_tab == ProjectHeaderTab::TasksPr;
    let qa_active = props.active_tab == ProjectHeaderTab::Qa;
    let (action_bg, action_fg) = primary_action_style(palette, props.can_start_work);
    let danger_bg = palette.danger_bg();

    let mut left_group = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(space::S1_5U))
        .gap_y(px(space::S1_5U))
        .child(
            div()
                .id("project-tab-chat")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX4_5))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .bg(if chat_active {
                    rgb(palette.surface_popover)
                } else {
                    rgb(palette.surface_elevated)
                })
                .hover(|s| s.bg(rgb(palette.surface_popover)))
                .border_1()
                .border_color(if chat_active {
                    palette.active_border()
                } else {
                    rgba(palette.border_subtle)
                })
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(if chat_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if chat_active {
                    rgb(palette.text_primary)
                } else {
                    rgb(palette.text_secondary)
                })
                .on_click(actions.on_chat)
                .child("대화"),
        )
        .child(
            div()
                .id("project-tab-tasks-pr")
                .flex()
                .flex_shrink_0()
                .whitespace_nowrap()
                .items_center()
                .gap(px(space::legacy::PX5))
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX4_5))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .bg(if tasks_active {
                    rgb(palette.surface_popover)
                } else {
                    rgb(palette.surface_elevated)
                })
                .hover(|s| s.bg(rgb(palette.surface_popover)))
                .border_1()
                .border_color(if tasks_active {
                    palette.active_border()
                } else {
                    rgba(palette.border_subtle)
                })
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(if tasks_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if tasks_active {
                    rgb(palette.text_primary)
                } else {
                    rgb(palette.text_secondary)
                })
                .on_click(actions.on_tasks_pr)
                .child("작업 · PR")
                .when(props.task_count > 0, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::legacy::PX5))
                            .py(px(space::legacy::PX0_5))
                            .rounded_full()
                            .bg(rgb(palette.surface_sunk))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T9_5))
                            .text_color(rgb(palette.text_secondary))
                            .child(props.task_count.to_string()),
                    )
                }),
        )
        .child(
            div()
                .id("project-tab-qa")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX4_5))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .bg(if qa_active {
                    rgb(palette.surface_popover)
                } else {
                    rgb(palette.surface_elevated)
                })
                .hover(|s| s.bg(rgb(palette.surface_popover)))
                .border_1()
                .border_color(if qa_active {
                    palette.active_border()
                } else {
                    rgba(palette.border_subtle)
                })
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(if qa_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if qa_active {
                    rgb(palette.text_primary)
                } else {
                    rgb(palette.text_secondary)
                })
                .on_click(actions.on_qa)
                .child("QA"),
        )
        .child(
            div()
                .id("project-tab-factory-incidents")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX4_5))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .bg(rgb(palette.surface_elevated))
                .hover(|s| s.bg(rgb(palette.surface_popover)))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.text_secondary))
                .on_click(actions.on_factory)
                .child("팩토리 · 장애"),
        );

    let mut right_group = div()
        .flex()
        .flex_wrap()
        .max_w_full()
        .items_center()
        .gap_x(px(space::S2U))
        .gap_y(px(space::S1_5U))
        .when_some(props.branch, |d, branch| {
            let branch_text = StyledText::new(branch.to_string());
            let branch_probe = probe.clone();
            d.child(
                div()
                    .max_w(px(dim::legacy::D140))
                    .overflow_hidden()
                    .line_clamp(1)
                    .text_ellipsis()
                    .px(px(space::legacy::PX7))
                    .py(px(space::legacy::PX2_5))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.surface_sunk))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_tertiary))
                    .when_some(branch_probe, |badge, probe| {
                        let branch_layout = branch_text.layout().clone();
                        badge.on_children_prepainted(move |_, _, _| {
                            let shaped_width = branch_layout
                                .line_layout_for_index(0)
                                .map_or(Pixels::ZERO, |line| line.unwrapped_layout.width);
                            let wrapped_lines = branch_layout.wrapped_text().split('\n').count();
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
        .when(props.has_project, |d| {
            let mut btn = div()
                .id("project-workflows-btn")
                .flex()
                .flex_shrink_0()
                .whitespace_nowrap()
                .items_center()
                .gap(px(space::legacy::PX5))
                .px(px(space::legacy::PX9))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.surface_elevated))
                .hover(|s| s.bg(rgb(palette.surface_popover)))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .text_color(rgb(palette.text_primary))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .child("작업 흐름")
                .when(props.custom_workflow_count > 0, |btn| {
                    btn.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::legacy::PX5))
                            .py(px(space::legacy::PX0_5))
                            .rounded_full()
                            .bg(rgb(palette.surface_sunk))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T9_5))
                            .text_color(rgb(palette.text_secondary))
                            .child(props.custom_workflow_count.to_string()),
                    )
                });
            if let Some(on_workflows) = actions.on_workflows {
                btn = btn.on_click(on_workflows);
            }
            d.child(btn)
        })
        .child(
            div()
                .id("project-new-task-btn")
                .flex()
                .flex_shrink_0()
                .whitespace_nowrap()
                .items_center()
                .gap(px(space::S1U))
                .px(px(space::legacy::PX9))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(action_bg)
                .text_color(action_fg)
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .on_click(actions.on_new_task)
                .child(icon_svg(IconName::Plus, 11.0, Hsla::from(action_fg)))
                .child("새 작업"),
        )
        .when(props.has_project, |d| {
            let mut btn = div()
                .id("project-header-delete-btn")
                .flex()
                .flex_shrink_0()
                .whitespace_nowrap()
                .items_center()
                .gap(px(space::S1U))
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.surface_elevated))
                .hover(|s| s.bg(danger_bg))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .text_color(rgb(palette.text_secondary))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .child(icon_svg(
                    IconName::Trash,
                    11.5,
                    Hsla::from(rgb(palette.text_secondary)),
                ))
                .child("프로젝트 제거");
            if let Some(on_delete_project) = actions.on_delete_project {
                btn = btn.on_click(on_delete_project);
            }
            d.child(btn)
        });

    let mut bar = div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3_5U))
        .py(px(space::S2U))
        .bg(rgb(palette.surface_card))
        .border_b_1()
        .border_color(rgba(palette.border_subtle))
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
