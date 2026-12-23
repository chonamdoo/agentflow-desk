use std::collections::VecDeque;
use std::sync::Arc;

use gpui::{
    App, Div, FocusHandle, FontWeight, InteractiveElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, rgb, rgba,
};

use crate::theme::{ThemePalette, border, radius, space, type_scale, work_panel_layout};
use crate::ui_components::{
    render_fixed_wrap_row_tight, render_primary_button, render_secondary_button,
};
use crate::work_board::WorkTask;
use crate::work_panel::{lane_text, one_line_text, secondary_text, state_dot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnfinishedWork {
    Keep,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveStep {
    Unfinished,
    NotStopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveTarget {
    Conversation {
        project_id: String,
        session_id: String,
    },
    Project {
        project_id: String,
        is_af_managed: bool,
    },
}

impl ArchiveTarget {
    fn id(&self) -> &str {
        match self {
            Self::Conversation { session_id, .. } => session_id,
            Self::Project { project_id, .. } => project_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveQuestion {
    pub target: ArchiveTarget,
    pub step: ArchiveStep,
    pub count: usize,
    pub tasks: Vec<WorkTask>,
    pub all_read: bool,
    pub stopped: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeftWork {
    pub tasks: Vec<WorkTask>,
    pub all_read: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveCard {
    Ask(ArchiveQuestion),
    Done {
        title: &'static str,
        note: String,
        archive_of: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveAction {
    Choose(UnfinishedWork),
    Close,
    OpenArchive,
}

pub type ArchiveHandler = Arc<dyn Fn(ArchiveAction, &mut App) + Send + Sync>;

pub type AnsweredQuestion = (ArchiveQuestion, UnfinishedWork);

#[derive(Debug, Default)]
pub struct ArchiveFlow {
    cards: VecDeque<ArchiveCard>,
    reading: Vec<ArchiveTarget>,
    chosen: Vec<AnsweredQuestion>,
    archive_to_open: Option<String>,
}

impl ArchiveFlow {
    pub fn card(&self) -> Option<&ArchiveCard> {
        self.cards.front()
    }

    pub fn close(&mut self) -> Option<ArchiveCard> {
        self.cards.pop_front()
    }

    pub fn open_archive(&mut self) {
        if let Some(ArchiveCard::Done { archive_of, .. }) = self.cards.front_mut() {
            self.archive_to_open = archive_of.take();
            self.cards.pop_front();
        }
    }

    pub fn archive_to_open(&mut self) -> Option<String> {
        self.archive_to_open.take_if(|_| self.cards.is_empty())
    }

    pub fn is_reading(&self, target: &ArchiveTarget) -> bool {
        self.reading.contains(target)
    }

    pub fn start_reading(&mut self, target: &ArchiveTarget) -> bool {
        let under_way = self.is_reading(target)
            || self
                .chosen
                .iter()
                .any(|(question, _)| question.target == *target);
        if !under_way {
            self.reading.push(target.clone());
        }
        !under_way
    }

    pub fn stop_reading(&mut self, target: &ArchiveTarget) -> bool {
        let at = self.reading.iter().position(|reading| reading == target);
        at.map(|at| self.reading.remove(at)).is_some()
    }

    pub fn found(&mut self, target: ArchiveTarget, left: LeftWork) -> Option<ArchiveTarget> {
        let LeftWork { tasks, all_read } = left;
        if self.stop_reading(&target) {
            if tasks.is_empty() {
                return Some(target);
            }
            self.cards.push_back(ArchiveCard::Ask(ArchiveQuestion {
                target,
                step: ArchiveStep::Unfinished,
                count: tasks.len(),
                tasks,
                all_read,
                stopped: 0,
            }));
            return None;
        }
        let held = self.cards.iter_mut().find_map(|card| match card {
            ArchiveCard::Ask(question)
                if question.target == target && question.step == ArchiveStep::NotStopped =>
            {
                Some(question)
            }
            _ => None,
        });
        if let Some(question) = held.filter(|question| question.count == tasks.len()) {
            question.tasks = tasks;
        }
        None
    }

    pub fn not_stopped(&mut self, id: &str, count: usize) -> Option<ArchiveTarget> {
        let (question, _) = self.take_chosen(id)?;
        let target = question.target.clone();
        let stopped = if question.all_read {
            (question.stopped + question.count).saturating_sub(count)
        } else {
            0
        };
        self.cards.push_back(ArchiveCard::Ask(ArchiveQuestion {
            step: ArchiveStep::NotStopped,
            count,
            tasks: Vec::new(),
            stopped,
            ..question
        }));
        Some(target)
    }

    pub fn choose(&mut self, choice: UnfinishedWork) -> Option<ArchiveTarget> {
        if !matches!(self.card(), Some(ArchiveCard::Ask(_))) {
            return None;
        }
        let Some(ArchiveCard::Ask(question)) = self.cards.pop_front() else {
            return None;
        };
        let target = question.target.clone();
        self.chosen.push((question, choice));
        self.archive_to_open = None;
        Some(target)
    }

    pub fn archived(&mut self, id: &str) -> bool {
        let Some((question, choice)) = self.take_chosen(id) else {
            return false;
        };
        self.cards.push_back(question.finished(choice));
        true
    }

    pub fn refused(&mut self, id: &str) -> Option<AnsweredQuestion> {
        self.take_chosen(id)
    }

    pub fn answer_again(&mut self, answered: Option<AnsweredQuestion>) -> bool {
        let stop_work = matches!(answered, Some((_, UnfinishedWork::Stop)));
        self.chosen.extend(answered);
        stop_work
    }

    fn take_chosen(&mut self, id: &str) -> Option<AnsweredQuestion> {
        let at = self
            .chosen
            .iter()
            .position(|(question, _)| question.target.id() == id)?;
        Some(self.chosen.remove(at))
    }
}

impl ArchiveQuestion {
    fn is_project(&self) -> bool {
        matches!(self.target, ArchiveTarget::Project { .. })
    }

    pub fn title(&self) -> String {
        let count = self.count;
        let more = if self.all_read { "" } else { " 이상" };
        match (self.step, self.is_project()) {
            (ArchiveStep::Unfinished, false) => {
                format!("끝나지 않은 작업이 {count}개{more} 있어요")
            }
            (ArchiveStep::Unfinished, true) => {
                format!("이 프로젝트에 끝나지 않은 작업이 {count}개{more} 있어요")
            }
            (ArchiveStep::NotStopped, _) => format!("작업 {count}개를 멈추지 못했어요"),
        }
    }

    pub fn text(&self) -> String {
        match (self.step, self.is_project()) {
            (ArchiveStep::Unfinished, false) => "작업을 어떻게 할지 골라 주세요.".to_string(),
            (ArchiveStep::Unfinished, true) => {
                "작업을 어떻게 할지 골라 주세요. 계속하면 하던 작업은 이어지고, 아직 시작하지 않은 작업은 시작하지 않아요. 디스크의 파일은 그대로 남아요.".to_string()
            }
            (ArchiveStep::NotStopped, is_project) => {
                let stopped = match self.stopped {
                    0 => String::new(),
                    count => format!(" 나머지 작업 {count}개는 멈췄어요."),
                };
                let waits = if is_project {
                    "프로젝트를 아직 제거하지 않았어요."
                } else {
                    "대화를 아직 보관하지 않았어요."
                };
                format!("{}{stopped} 그래서 {waits}", self.unsure())
            }
        }
    }

    fn unsure(&self) -> &'static str {
        if !self.tasks.is_empty() && self.tasks.iter().all(WorkTask::start_is_unknown) {
            "시작됐는지 확인하지 못한 작업이에요."
        } else {
            "멈췄는지 확인하지 못한 작업이에요."
        }
    }

    pub fn keep_label(&self) -> &'static str {
        match (self.step, self.is_project(), self.count) {
            (ArchiveStep::Unfinished, false, _) => "작업은 계속하고 보관하기",
            (ArchiveStep::Unfinished, true, _) => "작업은 계속하고 프로젝트 제거하기",
            (ArchiveStep::NotStopped, false, 1) => "이 작업은 두고 보관하기",
            (ArchiveStep::NotStopped, false, _) => "이 작업들은 두고 보관하기",
            (ArchiveStep::NotStopped, true, 1) => "이 작업은 두고 프로젝트 제거하기",
            (ArchiveStep::NotStopped, true, _) => "이 작업들은 두고 프로젝트 제거하기",
        }
    }

    pub fn stop_label(&self) -> Option<&'static str> {
        match (self.step, self.is_project()) {
            (ArchiveStep::Unfinished, false) => Some("모두 멈추고 보관하기"),
            (ArchiveStep::Unfinished, true) => Some("모두 멈추고 프로젝트 제거하기"),
            (ArchiveStep::NotStopped, false) => None,
            (ArchiveStep::NotStopped, true) => Some("다시 시도"),
        }
    }

    fn finished(self, choice: UnfinishedWork) -> ArchiveCard {
        let count = self.count;
        let is_project = self.is_project();
        let kept = if self.all_read {
            format!("작업 {count}개는")
        } else {
            "작업은".to_string()
        };
        let work = match (self.step, choice) {
            (_, UnfinishedWork::Stop) if self.all_read => {
                format!("작업 {}개를 모두 멈췄어요.", self.stopped + count)
            }
            (_, UnfinishedWork::Stop) => "작업을 모두 멈췄어요.".to_string(),
            (ArchiveStep::Unfinished, UnfinishedWork::Keep) if is_project => {
                format!("{kept} 멈추지 않았어요.")
            }
            (ArchiveStep::Unfinished, UnfinishedWork::Keep) => {
                format!("{kept} 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요.")
            }
            (ArchiveStep::NotStopped, UnfinishedWork::Keep) => {
                format!("확인하지 못한 작업 {count}개는 그대로 뒀어요.")
            }
        };
        match self.target {
            ArchiveTarget::Project { .. } => ArchiveCard::Done {
                title: "프로젝트를 목록에서 뺐어요.",
                note: format!("{work} 디스크의 파일은 그대로 남아 있어요."),
                archive_of: None,
            },
            ArchiveTarget::Conversation { project_id, .. } => ArchiveCard::Done {
                title: "대화를 보관했어요.",
                note: match choice {
                    UnfinishedWork::Stop => format!("{work} 바뀐 파일은 남아 있어요."),
                    UnfinishedWork::Keep => work,
                },
                archive_of: Some(project_id),
            },
        }
    }
}

fn frame(focus: &FocusHandle, palette: &'static ThemePalette) -> Stateful<Div> {
    div()
        .id("work-archive-card")
        .track_focus(focus)
        .w_full()
        .max_w(px(work_panel_layout::ARCHIVE_CARD_WIDTH))
        .p(px(space::S5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
}

fn title_text(title: String, palette: &ThemePalette) -> Div {
    div()
        .text_size(px(type_scale::TITLE))
        .line_height(px(type_scale::LH_TITLE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg))
        .child(title)
}

fn task_row(task: &WorkTask, now_ms: i64, palette: &'static ThemePalette) -> Div {
    let detail = if task.parent_archived {
        "보관한 대화의 작업".to_string()
    } else {
        task.detail()
    };
    let detail = [Some(detail), task.elapsed_label(now_ms)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    div()
        .w_full()
        .p(px(space::S3U))
        .flex()
        .items_center()
        .gap(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .child(lane_text(
            task.title.clone(),
            secondary_text(palette)
                .w_full()
                .child(one_line_text(detail, type_scale::LH_UI)),
            false,
            palette,
        ))
        .child(
            secondary_text(palette)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .font_weight(FontWeight::SEMIBOLD)
                .child(state_dot(task.state, palette))
                .child(task.state.label_ko()),
        )
}

pub fn render_archive_card(
    card: &ArchiveCard,
    now_ms: i64,
    focus: &FocusHandle,
    palette: &'static ThemePalette,
    on_action: &ArchiveHandler,
) -> Stateful<Div> {
    let act = |action: ArchiveAction| {
        let on_action = Arc::clone(on_action);
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| on_action(action, cx)
    };
    let actions = render_fixed_wrap_row_tight();
    let frame = frame(focus, palette);
    match card {
        ArchiveCard::Ask(question) => frame
            .child(title_text(question.title(), palette))
            .child(secondary_text(palette).child(question.text()))
            .when(!question.tasks.is_empty(), |frame| {
                frame.child(
                    div()
                        .id("work-archive-tasks")
                        .w_full()
                        .max_h(px(work_panel_layout::ARCHIVE_LIST_HEIGHT))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(space::S2U))
                                .children(
                                    question
                                        .tasks
                                        .iter()
                                        .map(|task| task_row(task, now_ms, palette)),
                                ),
                        ),
                )
            })
            .child(
                actions
                    .child(
                        if question.step == ArchiveStep::Unfinished {
                            render_primary_button(
                                "work-archive-keep",
                                question.keep_label(),
                                palette,
                                true,
                            )
                        } else {
                            render_secondary_button(
                                "work-archive-keep",
                                question.keep_label(),
                                palette,
                            )
                        }
                        .tab_index(0)
                        .on_click(act(ArchiveAction::Choose(UnfinishedWork::Keep))),
                    )
                    .children(question.stop_label().map(|label| {
                        render_secondary_button("work-archive-stop", label, palette)
                            .when(question.step == ArchiveStep::Unfinished, |button| {
                                button.text_color(rgb(palette.failed))
                            })
                            .tab_index(0)
                            .on_click(act(ArchiveAction::Choose(UnfinishedWork::Stop)))
                    }))
                    .child(
                        render_secondary_button("work-archive-cancel", "취소", palette)
                            .tab_index(0)
                            .on_click(act(ArchiveAction::Close)),
                    ),
            ),
        ArchiveCard::Done {
            title,
            note,
            archive_of,
        } => frame
            .child(title_text(title.to_string(), palette))
            .child(secondary_text(palette).child(note.clone()))
            .child(
                actions
                    .children(archive_of.is_some().then(|| {
                        render_primary_button("work-archive-open", "보관함 열기", palette, true)
                            .tab_index(0)
                            .on_click(act(ArchiveAction::OpenArchive))
                    }))
                    .child(
                        render_secondary_button("work-archive-close", "닫기", palette)
                            .tab_index(0)
                            .on_click(act(ArchiveAction::Close)),
                    ),
            ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tasks(reasons: &[&str]) -> Vec<WorkTask> {
        let tasks: Vec<_> = reasons
            .iter()
            .map(|reason| {
                json!({"id": reason, "title": "모집 문구", "status": "needs_review", "reason": reason})
            })
            .collect();
        WorkTask::list_from_wire(&tasks)
    }

    fn left(reasons: &[&str]) -> LeftWork {
        LeftWork {
            tasks: tasks(reasons),
            all_read: true,
        }
    }

    fn conversation() -> ArchiveTarget {
        ArchiveTarget::Conversation {
            project_id: "project".into(),
            session_id: "pm".into(),
        }
    }

    fn project() -> ArchiveTarget {
        ArchiveTarget::Project {
            project_id: "project".into(),
            is_af_managed: false,
        }
    }

    fn asked(flow: &ArchiveFlow) -> &ArchiveQuestion {
        match flow.card() {
            Some(ArchiveCard::Ask(question)) => question,
            other => panic!("a question must be open: {other:?}"),
        }
    }

    fn told(flow: &ArchiveFlow) -> (&'static str, &str, Option<&str>) {
        match flow.card() {
            Some(ArchiveCard::Done {
                title,
                note,
                archive_of,
            }) => (title, note, archive_of.as_deref()),
            other => panic!("the result must be open: {other:?}"),
        }
    }

    fn read(flow: &mut ArchiveFlow, target: ArchiveTarget, reasons: &[&str]) {
        assert!(flow.start_reading(&target));
        assert_eq!(flow.found(target, left(reasons)), None);
    }

    #[test]
    fn nothing_is_asked_when_no_work_is_left() {
        let mut flow = ArchiveFlow::default();
        assert!(flow.start_reading(&conversation()));
        assert!(!flow.start_reading(&conversation()), "one read is enough");
        assert_eq!(flow.found(project(), left(&[])), None);
        assert_eq!(flow.found(conversation(), left(&[])), Some(conversation()));
        assert_eq!(flow.card(), None);
        assert_eq!(flow.found(conversation(), left(&[])), None);

        assert!(flow.start_reading(&conversation()));
        assert!(flow.stop_reading(&conversation()));
        assert_eq!(flow.found(conversation(), left(&["result"])), None);
        assert_eq!(flow.card(), None);
    }

    #[test]
    fn a_conversation_offers_both_choices_and_names_what_happened() {
        let mut flow = ArchiveFlow::default();
        read(&mut flow, conversation(), &["result", "question"]);
        let ask = asked(&flow);
        assert_eq!(ask.title(), "끝나지 않은 작업이 2개 있어요");
        assert_eq!(ask.keep_label(), "작업은 계속하고 보관하기");
        assert_eq!(ask.stop_label(), Some("모두 멈추고 보관하기"));
        assert_eq!(flow.choose(UnfinishedWork::Keep), Some(conversation()));
        assert!(flow.archived("pm"));
        assert_eq!(
            told(&flow),
            (
                "대화를 보관했어요.",
                "작업 2개는 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요.",
                Some("project")
            )
        );
        read(&mut flow, conversation(), &["result", "question"]);
        flow.choose(UnfinishedWork::Stop);
        flow.archived("pm");
        assert_eq!(
            told(&flow).1,
            "작업 2개를 모두 멈췄어요. 바뀐 파일은 남아 있어요."
        );
    }

    #[test]
    fn a_project_offers_the_same_choices_as_a_conversation() {
        let mut flow = ArchiveFlow::default();
        read(&mut flow, project(), &["result", "question"]);
        let ask = asked(&flow);
        assert_eq!(ask.title(), "이 프로젝트에 끝나지 않은 작업이 2개 있어요");
        assert_eq!(ask.keep_label(), "작업은 계속하고 프로젝트 제거하기");
        assert_eq!(ask.stop_label(), Some("모두 멈추고 프로젝트 제거하기"));
        assert_eq!(flow.choose(UnfinishedWork::Keep), Some(project()));
        assert!(flow.archived("project"));
        assert_eq!(
            told(&flow),
            (
                "프로젝트를 목록에서 뺐어요.",
                "작업 2개는 멈추지 않았어요. 디스크의 파일은 그대로 남아 있어요.",
                None
            )
        );
    }

    #[test]
    fn work_that_could_not_stop_says_only_what_the_server_knows() {
        for (target, id, waits, keep, again) in [
            (
                conversation(),
                "pm",
                "그래서 대화를 아직 보관하지 않았어요.",
                "이 작업은 두고 보관하기",
                None,
            ),
            (
                project(),
                "project",
                "그래서 프로젝트를 아직 제거하지 않았어요.",
                "이 작업은 두고 프로젝트 제거하기",
                Some("다시 시도"),
            ),
        ] {
            let mut flow = ArchiveFlow::default();
            read(
                &mut flow,
                target.clone(),
                &["start_unknown", "result", "question"],
            );
            flow.choose(UnfinishedWork::Stop);
            assert_eq!(flow.not_stopped(id, 1), Some(target.clone()));
            assert_eq!(asked(&flow).title(), "작업 1개를 멈추지 못했어요");
            assert_eq!(
                asked(&flow).text(),
                format!("멈췄는지 확인하지 못한 작업이에요. 나머지 작업 2개는 멈췄어요. {waits}")
            );
            assert_eq!(
                flow.found(target.clone(), left(&["result", "question"])),
                None
            );
            assert!(asked(&flow).tasks.is_empty(), "rows must match the count");
            flow.found(target.clone(), left(&["start_unknown"]));
            let held = asked(&flow);
            assert_eq!(held.tasks.len(), 1);
            assert!(
                held.text()
                    .starts_with("시작됐는지 확인하지 못한 작업이에요.")
            );
            assert_eq!(held.keep_label(), keep);
            assert_eq!(held.stop_label(), again);

            flow.choose(UnfinishedWork::Stop);
            flow.not_stopped(id, 1);
            assert_eq!(asked(&flow).stopped, 2);
            flow.choose(UnfinishedWork::Stop);
            assert!(flow.archived(id));
            assert!(told(&flow).1.starts_with("작업 3개를 모두 멈췄어요."));
        }
    }

    #[test]
    fn work_left_on_purpose_is_told_as_left() {
        let mut flow = ArchiveFlow::default();
        read(&mut flow, conversation(), &["start_unknown", "result"]);
        flow.choose(UnfinishedWork::Stop);
        flow.not_stopped("pm", 2);
        assert_eq!(asked(&flow).keep_label(), "이 작업들은 두고 보관하기");
        flow.choose(UnfinishedWork::Keep);
        flow.archived("pm");
        assert_eq!(told(&flow).1, "확인하지 못한 작업 2개는 그대로 뒀어요.");
    }

    #[test]
    fn a_list_that_was_not_read_to_the_end_is_not_told_as_the_total() {
        let partly = |target: ArchiveTarget| {
            let mut flow = ArchiveFlow::default();
            assert!(flow.start_reading(&target));
            let left = LeftWork {
                tasks: tasks(&["result", "question"]),
                all_read: false,
            };
            assert_eq!(flow.found(target, left), None);
            flow
        };
        let mut flow = partly(project());
        assert_eq!(
            asked(&flow).title(),
            "이 프로젝트에 끝나지 않은 작업이 2개 이상 있어요"
        );
        flow.choose(UnfinishedWork::Stop);
        flow.not_stopped("project", 1);
        assert_eq!(asked(&flow).title(), "작업 1개를 멈추지 못했어요");
        assert!(!asked(&flow).text().contains("나머지"));
        flow.choose(UnfinishedWork::Stop);
        flow.archived("project");
        assert_eq!(
            told(&flow).1,
            "작업을 모두 멈췄어요. 디스크의 파일은 그대로 남아 있어요."
        );
        let mut flow = partly(project());
        flow.choose(UnfinishedWork::Keep);
        flow.archived("project");
        assert!(told(&flow).1.starts_with("작업은 멈추지 않았어요."));
        let mut flow = partly(conversation());
        assert_eq!(asked(&flow).title(), "끝나지 않은 작업이 2개 이상 있어요");
        flow.choose(UnfinishedWork::Keep);
        flow.archived("pm");
        assert!(told(&flow).1.starts_with("작업은 계속하고 있어요."));
    }

    #[test]
    fn the_archive_opens_after_the_last_card() {
        let mut flow = ArchiveFlow::default();
        read(&mut flow, conversation(), &["result"]);
        flow.open_archive();
        assert!(matches!(flow.card(), Some(ArchiveCard::Ask(_))));
        flow.choose(UnfinishedWork::Keep);
        flow.archived("pm");
        read(&mut flow, project(), &["result"]);
        flow.open_archive();
        assert_eq!(flow.archive_to_open(), None, "a question is still open");
        flow.close();
        assert_eq!(flow.archive_to_open().as_deref(), Some("project"));
        assert_eq!(flow.archive_to_open(), None);

        read(&mut flow, conversation(), &["result"]);
        flow.choose(UnfinishedWork::Keep);
        flow.archived("pm");
        read(&mut flow, project(), &["result"]);
        flow.open_archive();
        flow.choose(UnfinishedWork::Keep);
        assert_eq!(flow.archive_to_open(), None, "a new answer replaces it");
    }

    #[test]
    fn only_a_chosen_target_reports_what_happened_to_its_work() {
        let mut flow = ArchiveFlow::default();
        assert!(!flow.archived("pm"));
        assert_eq!(flow.not_stopped("pm", 1), None);
        read(&mut flow, conversation(), &["result"]);
        assert!(!flow.archived("pm"));
        assert!(flow.choose(UnfinishedWork::Stop).is_some());
        assert!(!flow.start_reading(&conversation()));
        assert_eq!(flow.card(), None);
        assert!(flow.choose(UnfinishedWork::Stop).is_none());
        assert!(!flow.archived("project"));
        flow.refused("pm");
        assert!(!flow.archived("pm"));
        assert!(flow.start_reading(&conversation()));
    }

    #[test]
    fn a_forced_removal_keeps_what_was_chosen() {
        for (choice, stop_work) in [(UnfinishedWork::Keep, false), (UnfinishedWork::Stop, true)] {
            let mut flow = ArchiveFlow::default();
            read(&mut flow, project(), &["result"]);
            flow.choose(choice);
            let answered = flow.refused("project");
            assert!(!flow.archived("project"));
            assert_eq!(flow.answer_again(answered.clone()), stop_work);
            assert_eq!(flow.not_stopped("project", 1), Some(project()));
            assert_eq!(asked(&flow).title(), "작업 1개를 멈추지 못했어요");
            flow.close();
            assert_eq!(flow.answer_again(answered), stop_work);
            assert!(flow.archived("project"));
            assert_eq!(told(&flow).0, "프로젝트를 목록에서 뺐어요.");
        }
        let mut unasked = ArchiveFlow::default();
        assert!(!unasked.answer_again(None));
        assert!(!unasked.archived("project"));
    }

    #[test]
    fn a_second_question_waits_for_the_first() {
        let mut flow = ArchiveFlow::default();
        read(&mut flow, conversation(), &["result"]);
        read(&mut flow, project(), &["result", "question"]);
        assert_eq!(asked(&flow).target, conversation());
        assert_eq!(flow.choose(UnfinishedWork::Stop), Some(conversation()));
        assert_eq!(asked(&flow).target, project());
        assert!(flow.archived("pm"));
        assert_eq!(
            asked(&flow).target,
            project(),
            "news must not hide a question"
        );
        flow.close();
        assert_eq!(told(&flow).0, "대화를 보관했어요.");
        flow.close();
        assert_eq!(flow.card(), None);
        assert!(flow.choose(UnfinishedWork::Keep).is_none());
    }
}
