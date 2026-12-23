use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use desk_protocol::ops_studios::GithubPrRecord;
use desk_protocol::types::ProviderRegistry;
use gpui::{
    Context, Div, ElementId, Entity, EventEmitter, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, prelude::*, px, rgb, rgba,
};

use crate::icons::{IconName, brand_logo, icon_svg, provider_mark};
use crate::theme::{ThemeMode, ThemePalette, border, component_size, radius, space, type_scale};
use crate::todo_section::{TodoSection, TodoView};
use crate::ui_components::{
    format_provider_display_name, render_fixed_wrap_row_tight, render_primary_button,
    render_secondary_button,
};
use crate::work_board::{WorkBoard, WorkGroup, WorkState, WorkTask};
use crate::workbench_git_pane::github_pr_badge;

const MARK_TILE: f32 = component_size::LEADING_ICON_TILE_SIZE;
const STATE_DOT: f32 = space::S2U;
const BRIEF_SEGMENT_WIDTH: f32 = space::S9U;
const BRIEF_SEGMENT_HEIGHT: f32 = space::S1_5U;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPr {
    pub number: i64,
    pub title: String,
    pub state_label: &'static str,
    pub mergeable: bool,
    pub branch: String,
    pub checks: String,
    pub session_id: Option<String>,
    pub lines: Option<(u64, u64)>,
}

fn checks_text(checks: Option<&serde_json::Value>) -> String {
    let count = |key: &str| {
        checks
            .and_then(|checks| checks.get(key))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let (total, failed, pending) = (count("total"), count("failed"), count("pending"));
    if total == 0 {
        return "검사 없음".to_string();
    }
    if failed > 0 {
        return format!("검사 {total}개 중 {failed}개 실패");
    }
    if pending > 0 {
        return format!("검사 {total}개 중 {pending}개 진행 중");
    }
    format!("검사 {}개 통과", count("passed"))
}

impl WorkPr {
    fn from_record(
        record: &GithubPrRecord,
        session_id: Option<String>,
        lines: Option<(u64, u64)>,
    ) -> Self {
        Self {
            number: record.number,
            title: record.title.clone(),
            state_label: github_pr_badge(&record.state, &record.review_decision).0,
            mergeable: record.state.eq_ignore_ascii_case("open"),
            branch: record.head_branch.clone(),
            checks: checks_text(record.checks.as_ref()),
            session_id,
            lines,
        }
    }
}

fn linked_prs(view: &WorkPanelView, feed: &WorkPrFeed) -> Vec<WorkPr> {
    let mut sessions = HashSet::from([view.viewing.as_str()]);
    let mut runs = HashSet::new();
    if let Some(board) = view.board.as_deref() {
        let whole_conversation = board.session_id == view.viewing;
        for task in &board.tasks {
            if whole_conversation || task.session_id.as_deref() == Some(view.viewing.as_str()) {
                sessions.extend(task.session_id.as_deref());
                runs.extend(task.run_id.as_deref());
            }
        }
    }
    let numbers = view
        .run_prs
        .iter()
        .filter(|(run, _)| runs.contains(run.as_str()))
        .map(|(_, number)| *number)
        .collect::<HashSet<_>>();
    let by_branch = view
        .worktree_branches
        .iter()
        .filter(|(session, _)| sessions.contains(session.as_str()))
        .map(|(session, branch)| (branch.as_str(), session.as_str()))
        .collect::<HashMap<_, _>>();
    feed.records
        .iter()
        .filter_map(|record| {
            let session = record
                .session_id
                .as_deref()
                .filter(|session| sessions.contains(session))
                .or_else(|| by_branch.get(record.head_branch.as_str()).copied());
            (session.is_some() || numbers.contains(&record.number)).then(|| {
                WorkPr::from_record(
                    record,
                    session.map(str::to_string),
                    feed.lines.get(&record.number).copied(),
                )
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkPanelEvent {
    OpenList,
    OpenSession(String),
    ResumeTask(String),
    ShowChanges(String),
    MergePr(i64),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkPanelView {
    pub board: Option<Arc<WorkBoard>>,
    pub viewing: String,
    pub unread: u64,
    pub todo: TodoView,
    pub error: Option<String>,
    pub resuming: Option<String>,
    pub resume_error: Option<(String, String)>,
    pub now_ms: i64,
    pub registry: Arc<ProviderRegistry>,
    pub run_prs: Vec<(String, i64)>,
    pub worktree_branches: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkPrFeed {
    pub records: Vec<GithubPrRecord>,
    pub lines: HashMap<i64, (u64, u64)>,
    pub merging: Option<i64>,
    pub error: Option<String>,
}

pub struct WorkPanel {
    theme_mode: ThemeMode,
    view: WorkPanelView,
    prs: WorkPrFeed,
    linked: Vec<WorkPr>,
    finished_open: bool,
    expanded_pr: Option<i64>,
    scroll: ScrollHandle,
    pub todo: Entity<TodoSection>,
}

impl EventEmitter<WorkPanelEvent> for WorkPanel {}

impl WorkPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            theme_mode: ThemeMode::Dark,
            view: WorkPanelView::default(),
            prs: WorkPrFeed::default(),
            linked: Vec::new(),
            finished_open: false,
            expanded_pr: None,
            scroll: ScrollHandle::new(),
            todo: cx.new(TodoSection::new),
        }
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            self.todo.update(cx, |todo, cx| todo.set_theme(mode, cx));
            cx.notify();
        }
    }

    pub fn set_view(&mut self, view: WorkPanelView, cx: &mut Context<Self>) {
        self.todo
            .update(cx, |todo, cx| todo.set_view(view.todo.clone(), cx));
        if self.view != view {
            self.view = view;
            self.linked = linked_prs(&self.view, &self.prs);
            cx.notify();
        }
    }

    pub fn set_prs(&mut self, prs: WorkPrFeed, cx: &mut Context<Self>) {
        if self.prs != prs {
            self.prs = prs;
            self.linked = linked_prs(&self.view, &self.prs);
            cx.notify();
        }
    }

    pub fn linked_numbers(&self) -> Vec<i64> {
        self.linked.iter().map(|pr| pr.number).collect()
    }

    pub fn open_pm_conversation(&mut self, cx: &mut Context<Self>) {
        if let Some(board) = &self.view.board {
            cx.emit(WorkPanelEvent::OpenSession(board.session_id.clone()));
        }
    }

    pub fn toggle_finished(&mut self, cx: &mut Context<Self>) {
        self.finished_open = !self.finished_open;
        cx.notify();
    }

    pub fn toggle_pr(&mut self, number: i64, cx: &mut Context<Self>) {
        self.expanded_pr = (self.expanded_pr != Some(number)).then_some(number);
        cx.notify();
    }

    fn render_heading(&self, board: &WorkBoard, palette: &'static ThemePalette) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .px(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::TITLE))
                    .line_height(px(type_scale::LH_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("동시에 하는 작업"),
            )
            .child(secondary_text(palette).child(board.live_summary()))
    }

    fn render_pm_row(
        &self,
        board: &WorkBoard,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let unread = self.view.unread;
        let selected = self.view.viewing == board.session_id;
        let detail = if unread > 0 {
            "새 답이 있어요"
        } else {
            "일을 나누고 결과를 모아요"
        };
        let mut row = lane_row("work-row-pm", selected, true, palette)
            .child(
                mark_tile().child(
                    div()
                        .rounded(px(radius::SM))
                        .overflow_hidden()
                        .child(brand_logo(component_size::AVATAR_SM)),
                ),
            )
            .child(lane_text(
                "PM 대화".to_string(),
                detail_line(None, detail.to_string(), palette),
                selected,
                palette,
            ));
        if unread > 0 {
            row = row.child(count_badge(unread, palette));
        }
        row.on_click(cx.listener(|this, _, _, cx| this.open_pm_conversation(cx)))
    }

    fn render_task_row(
        &self,
        task: &WorkTask,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let target = task.session_id.clone();
        let selected = target.as_deref() == Some(self.view.viewing.as_str());
        let name = format_provider_display_name(&self.view.registry, &task.provider);
        let mut row = lane_row(
            SharedString::from(format!("work-row-{}", task.id)),
            selected,
            target.is_some(),
            palette,
        )
        .child(
            mark_tile()
                .relative()
                .child(provider_mark(&task.provider, component_size::ICON_LG))
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .child(state_dot(task.state, palette)),
                ),
        )
        .child(lane_text(
            task.title.clone(),
            detail_line(
                status_prefix(task.state),
                [name.as_str(), task.detail().as_str()]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                palette,
            ),
            selected,
            palette,
        ))
        .child(progress_text(task, self.view.now_ms, palette));
        if let Some(target) = target {
            row = row.on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(WorkPanelEvent::OpenSession(target.clone()));
            }));
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(row)
            .children(self.render_resume(task, palette, cx))
    }

    fn render_resume(
        &self,
        task: &WorkTask,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !task.can_resume || task.session_id.is_some() {
            return None;
        }
        let busy = self.view.resuming.as_deref() == Some(task.id.as_str());
        let failed = self
            .view
            .resume_error
            .as_ref()
            .filter(|(failed, _)| *failed == task.id)
            .map(|(_, reason)| {
                secondary_text(palette)
                    .text_color(rgb(palette.failed))
                    .child(reason.clone())
            });
        let task_id = task.id.clone();
        let button = render_fixed_wrap_row_tight().child(
            render_secondary_button(
                SharedString::from(format!("work-row-resume-{task_id}")),
                "이어서 하기",
                palette,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(WorkPanelEvent::ResumeTask(task_id.clone()));
            })),
        );
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .pl(px(MARK_TILE + space::S4U + space::S0_5U))
                .pr(px(space::S2U))
                .pb(px(space::S2U))
                .children(failed)
                .when(!busy, |place| place.child(button)),
        )
    }

    fn render_group(
        &self,
        board: &WorkBoard,
        group: WorkGroup,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = lane_list();
        for task in board.in_group(group) {
            list = list.child(self.render_task_row(task, palette, cx));
        }
        list
    }

    fn render_finished(
        &self,
        board: &WorkBoard,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let count = board.in_group(WorkGroup::Finished).count();
        if count == 0 {
            return None;
        }
        let open = self.finished_open;
        let fold = fold_row("work-finished-toggle", palette)
            .child(icon_svg(
                IconName::Check,
                component_size::ICON_SM,
                Hsla::from(rgb(palette.done)),
            ))
            .child(
                section_label(palette)
                    .flex_1()
                    .child(format!("끝난 작업 {count}")),
            )
            .child(fold_icon(open, palette))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_finished(cx)));
        let mut section = lane_list().child(fold);
        if open {
            section = section.child(self.render_group(board, WorkGroup::Finished, palette, cx));
        }
        Some(section)
    }

    fn render_pr(
        &self,
        pr: &WorkPr,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let number = pr.number;
        let open = self.expanded_pr == Some(number);
        let head = lane_row(("work-pr", number as usize), false, true, palette)
            .child(
                mark_tile()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .child(icon_svg(
                        IconName::Link,
                        component_size::ICON_SM,
                        Hsla::from(rgb(palette.fg2)),
                    )),
            )
            .child(lane_text(
                pr.title.clone(),
                detail_line(None, format!("PR #{number} · {}", pr.state_label), palette),
                false,
                palette,
            ))
            .children(pr.lines.map(|lines| line_counts(lines, palette)))
            .child(fold_icon(open, palette))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_pr(number, cx)));
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(head)
            .when(open, |row| {
                row.child(self.render_pr_details(pr, palette, cx))
            })
    }

    fn render_pr_details(
        &self,
        pr: &WorkPr,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let number = pr.number;
        let mut actions = render_fixed_wrap_row_tight();
        if let Some(session) = pr.session_id.clone() {
            actions = actions.child(
                render_secondary_button(("work-pr-diff", number as usize), "변경 보기", palette)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(WorkPanelEvent::ShowChanges(session.clone()));
                    })),
            );
        }
        if pr.mergeable {
            let idle = self.prs.merging.is_none();
            let label = if self.prs.merging == Some(number) {
                "병합하는 중…"
            } else {
                "병합하기"
            };
            let button =
                render_primary_button(("work-pr-merge", number as usize), label, palette, idle);
            actions = actions.child(if idle {
                button.on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(WorkPanelEvent::MergePr(number));
                }))
            } else {
                button
            });
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .pl(px(MARK_TILE + space::S4U + space::S0_5U))
            .pr(px(space::S2U))
            .pb(px(space::S2U))
            .child(fact("브랜치", pr.branch.clone(), palette))
            .child(fact("검사", pr.checks.clone(), palette))
            .child(actions)
    }

    fn render_prs(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Option<Div> {
        if self.linked.is_empty() {
            return None;
        }
        let mut section = divided_section(palette)
            .child(section_label(palette).child(format!("연결된 PR {}", self.linked.len())));
        if let Some(error) = &self.prs.error {
            section = section.child(problem_text(error.clone(), palette));
        }
        let mut list = lane_list();
        for pr in &self.linked {
            list = list.child(self.render_pr(pr, palette, cx));
        }
        Some(section.child(list))
    }
}

impl Render for WorkPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let mut content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .p(px(space::S4U));
        if let Some(error) = &self.view.error {
            content = content.child(problem_text(error.clone(), palette));
        }
        let board = self
            .view
            .board
            .clone()
            .filter(|board| !board.tasks.is_empty());
        let todo = (!self.view.todo.session.is_empty()).then(|| self.todo.clone());
        content = match board {
            Some(board) => {
                let mut lanes = lane_list().child(self.render_pm_row(&board, palette, cx));
                for task in board.in_group(WorkGroup::Live) {
                    lanes = lanes.child(self.render_task_row(task, palette, cx));
                }
                let waiting = board.in_group(WorkGroup::Waiting).count();
                content
                    .child(self.render_heading(&board, palette))
                    .child(lanes)
                    .when(waiting > 0, |content| {
                        content.child(
                            section()
                                .child(
                                    section_label(palette)
                                        .child(format!("기다리는 작업 {waiting}")),
                                )
                                .child(self.render_group(&board, WorkGroup::Waiting, palette, cx)),
                        )
                    })
                    .children(self.render_finished(&board, palette, cx))
                    .children(todo.map(|todo| divided_section(palette).child(todo)))
            }
            None => {
                let first = todo.is_none();
                content.children(todo).child(render_empty(first, palette))
            }
        };
        content = content.children(self.render_prs(palette, cx));
        div()
            .id("work-panel")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .bg(rgb(palette.sunk))
            .child(content)
    }
}

pub(crate) fn section() -> Div {
    div().w_full().flex().flex_col().gap(px(space::S2U))
}

fn divided_section(palette: &ThemePalette) -> Div {
    section()
        .pt(px(space::S4U))
        .border_t_1()
        .border_color(rgba(palette.line))
}

pub(crate) fn lane_list() -> Div {
    div().w_full().flex().flex_col().gap(px(space::S0_5U))
}

pub(crate) fn secondary_text(palette: &ThemePalette) -> Div {
    div()
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg2))
}

pub(crate) fn problem_text(message: String, palette: &ThemePalette) -> Div {
    secondary_text(palette)
        .px(px(space::S2U))
        .text_color(rgb(palette.failed))
        .child(message)
}

pub(crate) fn section_label(palette: &ThemePalette) -> Div {
    secondary_text(palette)
        .px(px(space::S2U))
        .font_weight(FontWeight::SEMIBOLD)
}

pub(crate) fn lane_row(
    id: impl Into<ElementId>,
    selected: bool,
    enabled: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .p(px(space::S2U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .gap(px(space::S2_5U))
        .when(selected, |row| row.bg(palette.sidebar_active_bg()))
        .when(enabled, |row| {
            row.tab_index(0)
                .cursor_pointer()
                .focus(|style| style.shadow(palette.settings_outline(rgb(palette.ring).into())))
        })
        .when(enabled && !selected, |row| {
            row.hover(|style| style.bg(palette.sidebar_hover_bg()))
        })
}

fn fold_row(id: &'static str, palette: &'static ThemePalette) -> Stateful<Div> {
    lane_row(id, false, true, palette)
}

pub(crate) fn fold_icon(open: bool, palette: &ThemePalette) -> impl IntoElement {
    icon_svg(
        if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        },
        component_size::ICON_SM,
        Hsla::from(rgb(palette.fg3)),
    )
}

fn mark_tile() -> Div {
    div()
        .size(px(MARK_TILE))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
}

pub(crate) fn state_dot(state: WorkState, palette: &ThemePalette) -> Div {
    div()
        .size(px(STATE_DOT))
        .flex_shrink_0()
        .rounded(px(radius::PILL))
        .bg(rgb(state.color(palette)))
}

pub(crate) fn one_line_text(text: String, line_height: f32) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let mut line = div().w_full().truncate().child(text).into_any_element();
            line.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            line
        },
        |_, mut line, window, cx| line.paint(window, cx),
    )
    .w_full()
    .h(px(line_height))
}

pub(crate) fn lane_text(title: String, detail: Div, selected: bool, palette: &ThemePalette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if selected {
                    palette.selected_ink()
                } else {
                    rgb(palette.fg)
                })
                .child(one_line_text(title, type_scale::LH_BODY)),
        )
        .child(detail)
}

fn status_prefix(state: WorkState) -> Option<WorkState> {
    matches!(
        state,
        WorkState::NeedsReview | WorkState::Paused | WorkState::Failed
    )
    .then_some(state)
}

fn detail_line(status: Option<WorkState>, detail: String, palette: &ThemePalette) -> Div {
    let line = secondary_text(palette).w_full().flex().gap(px(space::S1U));
    let line = match status {
        Some(state) => line
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(state.color(palette)))
                    .child(state.label_ko()),
            )
            .child("·"),
        None => line,
    };
    line.child(
        div()
            .flex_1()
            .min_w_0()
            .child(one_line_text(detail, type_scale::LH_UI)),
    )
}

fn progress_text(task: &WorkTask, now_ms: i64, palette: &ThemePalette) -> Div {
    let steps = task.todo.map(|(done, total)| format!("{done}/{total}"));
    secondary_text(palette)
        .flex_shrink_0()
        .whitespace_nowrap()
        .flex()
        .gap(px(space::S1U))
        .when_some(steps, |row, steps| {
            row.child(div().font_weight(FontWeight::SEMIBOLD).child(steps))
        })
        .when_some(task.elapsed_label(now_ms), |row, elapsed| {
            row.child(elapsed)
        })
}

fn line_counts((added, removed): (u64, u64), palette: &ThemePalette) -> Div {
    secondary_text(palette)
        .flex_shrink_0()
        .whitespace_nowrap()
        .flex()
        .gap(px(space::S1U))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .text_color(rgb(palette.diff_add))
                .child(format!("+{added}")),
        )
        .child(
            div()
                .text_color(rgb(palette.diff_del))
                .child(format!("−{removed}")),
        )
}

fn count_badge(count: u64, palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .min_w(px(space::S5U))
        .h(px(space::S5U))
        .px(px(space::S1_5U))
        .rounded(px(radius::PILL))
        .bg(rgb(palette.action_bg))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.action_fg))
        .child(count.to_string())
}

pub(crate) fn fact(label: &'static str, value: String, palette: &ThemePalette) -> Div {
    secondary_text(palette)
        .w_full()
        .flex()
        .gap(px(space::S2U))
        .child(
            div()
                .w(px(space::both_sides(space::S6U)))
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(rgb(palette.fg))
                .child(value),
        )
}

fn render_empty(first: bool, palette: &ThemePalette) -> Div {
    let place = if first {
        section()
    } else {
        divided_section(palette)
    };
    place
        .gap(px(space::S1_5U))
        .px(px(space::S2U))
        .child(
            div()
                .text_size(px(type_scale::TITLE))
                .line_height(px(type_scale::LH_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child("나눈 작업이 없어요"),
        )
        .child(secondary_text(palette).child(
            "지금은 대화에서 바로 하고 있어요. 나눠서 하라고 말하거나 PM이 나누자고 제안하면 여기에 모여요.",
        ))
}

pub fn render_brief_bar(
    board: &WorkBoard,
    fold: Option<bool>,
    palette: &'static ThemePalette,
    on_open: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let segments = board.tasks.iter().map(|task| {
        div()
            .flex_1()
            .max_w(px(BRIEF_SEGMENT_WIDTH))
            .h(px(BRIEF_SEGMENT_HEIGHT))
            .rounded(px(radius::PILL))
            .bg(rgb(task.state.color(palette)))
    });
    div()
        .id("work-brief-bar")
        .tab_index(0)
        .w_full()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .focus(|style| style.border_color(rgb(palette.ring)))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(palette.s2)))
        .flex()
        .items_center()
        .gap(px(space::S4U))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(type_scale::BODY))
                        .line_height(px(type_scale::LH_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!("작업 {}개", board.tasks.len())),
                )
                .child(secondary_text(palette).child(board.brief_summary())),
        )
        .child(
            div()
                .w(gpui::relative(0.3))
                .flex()
                .justify_end()
                .gap(px(space::S1U))
                .children(segments),
        )
        .children(fold.map(|open| fold_icon(open, palette)))
        .on_click(move |_, window, cx| on_open(window, cx))
}

pub type WorkAction = Box<dyn Fn(&mut Window, &mut gpui::App) + 'static>;

pub struct WorkHeaderActions {
    pub on_back: Option<WorkAction>,
    pub on_resume: WorkAction,
}

pub fn render_work_header(
    task: &WorkTask,
    registry: &ProviderRegistry,
    unread: u64,
    busy: bool,
    error: Option<&str>,
    palette: &'static ThemePalette,
    actions: WorkHeaderActions,
) -> Div {
    let name = format_provider_display_name(registry, &task.provider);
    let mut buttons = render_fixed_wrap_row_tight();
    let mut has_buttons = false;
    if let Some(on_back) = actions.on_back {
        has_buttons = true;
        let label = if unread > 0 {
            format!("PM 대화로 돌아가기 · 새 답 {unread}")
        } else {
            "PM 대화로 돌아가기".to_string()
        };
        buttons = buttons.child(
            div().id("work-back-to-pm").flex_shrink_0().child(
                render_secondary_button("work-back-to-pm-action", label, palette)
                    .on_click(move |_, window, cx| on_back(window, cx)),
            ),
        );
    }
    if task.can_resume && !busy {
        has_buttons = true;
        buttons = buttons.child(
            div().id("work-resume").flex_shrink_0().child(
                render_primary_button("work-resume-action", "이어서 하기", palette, true)
                    .on_click(move |_, window, cx| (actions.on_resume)(window, cx)),
            ),
        );
    }
    div()
        .w_full()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(space::S3U))
                .child(mark_tile().child(provider_mark(&task.provider, component_size::AVATAR_SM)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(type_scale::BODY))
                                .line_height(px(type_scale::LH_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(task.title.clone()),
                        )
                        .child(secondary_text(palette).child(task.assigned_line(&name)))
                        .child(secondary_text(palette).child(task.completion_text())),
                )
                .child(
                    secondary_text(palette)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(state_dot(task.state, palette))
                        .child(task.state.label_ko()),
                ),
        )
        .when_some(error, |card, error| {
            card.child(problem_text(error.to_string(), palette))
        })
        .when(has_buttons, |card| card.child(buttons))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn board() -> Arc<WorkBoard> {
        let task = |id: &str, session: Option<&str>, run: Option<&str>| json!({"id": id, "title": id, "status": "running", "sessionId": session, "runId": run});
        Arc::new(
            WorkBoard::from_wire(&json!({
                "schema": "desk-work-tasks/1", "sessionId": "pm-1", "revision": "r",
                "tasks": [task("poster", Some("s-poster"), None), task("dev", None, Some("run-1"))]
            }))
            .expect("board"),
        )
    }

    fn feed() -> WorkPrFeed {
        let record = |number: i64, branch: &str, session: Option<&str>| -> GithubPrRecord {
            serde_json::from_value(json!({
                "number": number, "title": format!("PR {number}"), "state": "open",
                "headBranch": branch, "sessionId": session,
                "checks": {"total": 4, "passed": 4, "failed": 0, "pending": 0}
            }))
            .expect("pr")
        };
        WorkPrFeed {
            records: vec![
                record(1, "poster-branch", None),
                record(2, "run-branch", None),
                record(3, "other", Some("s-elsewhere")),
                record(4, "direct", Some("pm-1")),
            ],
            lines: HashMap::from([(1, (38, 12))]),
            ..Default::default()
        }
    }

    fn view(viewing: &str) -> WorkPanelView {
        WorkPanelView {
            board: Some(board()),
            viewing: viewing.to_string(),
            run_prs: vec![("run-1".into(), 2), ("run-9".into(), 3)],
            worktree_branches: vec![("s-poster".into(), "poster-branch".into())],
            ..Default::default()
        }
    }

    #[test]
    fn the_conversation_shows_every_linked_pr_and_a_task_shows_its_own() {
        let numbers = |viewing: &str| {
            linked_prs(&view(viewing), &feed())
                .into_iter()
                .map(|pr| pr.number)
                .collect::<Vec<_>>()
        };
        assert_eq!(numbers("pm-1"), [1, 2, 4]);
        assert_eq!(numbers("s-poster"), [1]);
        assert!(numbers("s-unrelated").is_empty());
    }

    #[test]
    fn a_pr_found_by_run_has_no_session_to_open() {
        let linked = linked_prs(&view("pm-1"), &feed());
        assert_eq!(linked[0].session_id.as_deref(), Some("s-poster"));
        assert_eq!(linked[0].lines, Some((38, 12)));
        assert_eq!(linked[1].session_id, None);
    }

    #[test]
    fn check_results_read_as_plain_words() {
        for (checks, expected) in [
            (json!(null), "검사 없음"),
            (json!({"total": 4, "passed": 4}), "검사 4개 통과"),
            (
                json!({"total": 4, "passed": 3, "failed": 1}),
                "검사 4개 중 1개 실패",
            ),
            (json!({"total": 4, "pending": 2}), "검사 4개 중 2개 진행 중"),
        ] {
            assert_eq!(checks_text(Some(&checks)), expected);
        }
    }

    #[test]
    fn a_draft_pr_cannot_be_merged_from_the_panel() {
        let draft: GithubPrRecord =
            serde_json::from_value(json!({"number": 7, "state": "draft"})).expect("pr");
        let pr = WorkPr::from_record(&draft, None, None);
        assert_eq!(pr.state_label, "초안");
        assert!(!pr.mergeable);
    }
}
