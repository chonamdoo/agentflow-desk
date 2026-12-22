use std::sync::Arc;

use desk_protocol::work_tasks::UnfinishedWork;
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
    pub tasks: Vec<WorkTask>,
    pub stopped: usize,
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

#[derive(Debug, Default)]
pub struct ArchiveFlow {
    card: Option<ArchiveCard>,
    chosen: Option<(ArchiveQuestion, UnfinishedWork)>,
}

impl ArchiveFlow {
    pub fn card(&self) -> Option<&ArchiveCard> {
        self.card.as_ref()
    }

    pub fn close(&mut self) -> Option<ArchiveCard> {
        self.card.take()
    }

    pub fn ask(&mut self, target: ArchiveTarget, tasks: Vec<WorkTask>) {
        let earlier = self
            .chosen
            .take_if(|(question, _)| question.target == target);
        let (step, stopped) = match earlier {
            Some((question, UnfinishedWork::Stop)) => (
                ArchiveStep::NotStopped,
                (question.stopped + question.tasks.len()).saturating_sub(tasks.len()),
            ),
            Some((question, UnfinishedWork::Keep)) => (question.step, question.stopped),
            None => (ArchiveStep::Unfinished, 0),
        };
        self.card = Some(ArchiveCard::Ask(ArchiveQuestion {
            target,
            step,
            tasks,
            stopped,
        }));
    }

    pub fn choose(&mut self, choice: UnfinishedWork) -> Option<ArchiveTarget> {
        let Some(ArchiveCard::Ask(question)) = self.card.take() else {
            return None;
        };
        let target = question.target.clone();
        self.chosen = Some((question, choice));
        Some(target)
    }

    pub fn archived(&mut self, id: &str) -> bool {
        let Some((question, choice)) = self
            .chosen
            .take_if(|(question, _)| question.target.id() == id)
        else {
            return false;
        };
        self.card = Some(question.finished(choice));
        true
    }

    pub fn refused(&mut self, id: &str) {
        self.chosen
            .take_if(|(question, _)| question.target.id() == id);
    }
}

impl ArchiveQuestion {
    fn is_project(&self) -> bool {
        matches!(self.target, ArchiveTarget::Project { .. })
    }

    pub fn title(&self) -> String {
        let count = self.tasks.len();
        match (self.step, self.is_project()) {
            (ArchiveStep::Unfinished, false) => format!("끝나지 않은 작업이 {count}개 있어요"),
            (ArchiveStep::Unfinished, true) => {
                format!("이 프로젝트에 끝나지 않은 작업이 {count}개 있어요")
            }
            (ArchiveStep::NotStopped, false) => format!("작업 {count}개를 멈추지 못했어요"),
            (ArchiveStep::NotStopped, true) => {
                format!("작업 {count}개를 멈추지 못해서 프로젝트를 제거하지 못했어요")
            }
        }
    }

    pub fn text(&self) -> String {
        match (self.step, self.is_project()) {
            (ArchiveStep::Unfinished, false) => "작업을 어떻게 할지 골라 주세요.".to_string(),
            (ArchiveStep::Unfinished, true) => {
                "프로젝트를 제거하려면 작업을 모두 멈춰야 해요. 보관한 대화에서 계속하던 작업도 함께 멈춰요. 디스크의 파일은 그대로 남아요.".to_string()
            }
            (ArchiveStep::NotStopped, false) => {
                format!("{} 그래서 대화를 아직 보관하지 않았어요.", self.unsure())
            }
            (ArchiveStep::NotStopped, true) => {
                let stopped = match self.stopped {
                    0 => String::new(),
                    count => format!(" 나머지 작업 {count}개는 멈췄어요."),
                };
                let left = if self.tasks.len() == 1 {
                    "이 작업을"
                } else {
                    "이 작업들을"
                };
                format!(
                    "{}{stopped} {left} 확인한 뒤 다시 제거해 주세요.",
                    self.unsure()
                )
            }
        }
    }

    fn unsure(&self) -> &'static str {
        if self.tasks.iter().all(WorkTask::start_is_unknown) {
            "시작됐는지 확인하지 못한 작업이에요."
        } else {
            "멈췄는지 확인하지 못한 작업이에요."
        }
    }

    pub fn keep_label(&self) -> Option<&'static str> {
        match (self.step, self.is_project()) {
            (_, true) => None,
            (ArchiveStep::Unfinished, false) => Some("작업은 계속하고 보관하기"),
            (ArchiveStep::NotStopped, false) if self.tasks.len() == 1 => {
                Some("이 작업은 두고 보관하기")
            }
            (ArchiveStep::NotStopped, false) => Some("이 작업들은 두고 보관하기"),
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
        let count = self.tasks.len();
        match (self.target, self.step, choice) {
            (ArchiveTarget::Project { .. }, ..) => ArchiveCard::Done {
                title: "프로젝트를 목록에서 뺐어요.",
                note: format!(
                    "작업 {}개를 모두 멈췄어요. 디스크의 파일은 그대로 남아 있어요.",
                    self.stopped + count
                ),
                archive_of: None,
            },
            (ArchiveTarget::Conversation { project_id, .. }, step, choice) => ArchiveCard::Done {
                title: "대화를 보관했어요.",
                note: match (step, choice) {
                    (_, UnfinishedWork::Stop) => {
                        format!("작업 {count}개를 모두 멈췄어요. 바뀐 파일은 남아 있어요.")
                    }
                    (ArchiveStep::Unfinished, UnfinishedWork::Keep) => format!(
                        "작업 {count}개는 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요."
                    ),
                    (ArchiveStep::NotStopped, UnfinishedWork::Keep) => {
                        format!("확인하지 못한 작업 {count}개는 그대로 뒀어요.")
                    }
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
            .child(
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
            .child(
                actions
                    .children(question.keep_label().map(|label| {
                        if question.step == ArchiveStep::Unfinished {
                            render_primary_button("work-archive-keep", label, palette, true)
                        } else {
                            render_secondary_button("work-archive-keep", label, palette)
                        }
                        .tab_index(0)
                        .on_click(act(ArchiveAction::Choose(UnfinishedWork::Keep)))
                    }))
                    .children(question.stop_label().map(|label| {
                        let stops_now = question.step == ArchiveStep::Unfinished;
                        render_secondary_button("work-archive-stop", label, palette)
                            .when(stops_now, |button| button.text_color(rgb(palette.failed)))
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

    #[test]
    fn a_conversation_offers_both_choices_and_names_what_happened() {
        let mut flow = ArchiveFlow::default();
        flow.ask(conversation(), tasks(&["result", "question"]));
        let ask = asked(&flow);
        assert_eq!(ask.title(), "끝나지 않은 작업이 2개 있어요");
        assert_eq!(ask.keep_label(), Some("작업은 계속하고 보관하기"));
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
        flow.ask(conversation(), tasks(&["result", "question"]));
        flow.choose(UnfinishedWork::Stop);
        flow.archived("pm");
        assert_eq!(
            told(&flow).1,
            "작업 2개를 모두 멈췄어요. 바뀐 파일은 남아 있어요."
        );
    }

    #[test]
    fn work_that_could_not_stop_says_only_what_the_server_knows() {
        let mut flow = ArchiveFlow::default();
        flow.ask(
            conversation(),
            tasks(&["start_unknown", "result", "question"]),
        );
        flow.choose(UnfinishedWork::Stop);
        flow.ask(conversation(), tasks(&["start_unknown"]));
        let one = asked(&flow);
        assert_eq!(one.title(), "작업 1개를 멈추지 못했어요");
        assert_eq!(
            one.text(),
            "시작됐는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
        );
        assert_eq!(one.keep_label(), Some("이 작업은 두고 보관하기"));
        assert_eq!(one.stop_label(), None);

        flow.choose(UnfinishedWork::Stop);
        flow.ask(conversation(), tasks(&["start_unknown", "result"]));
        let mixed = asked(&flow);
        assert!(mixed.text().starts_with("멈췄는지 확인하지 못한"));
        assert_eq!(mixed.keep_label(), Some("이 작업들은 두고 보관하기"));
        flow.choose(UnfinishedWork::Keep);
        flow.archived("pm");
        assert_eq!(told(&flow).1, "확인하지 못한 작업 2개는 그대로 뒀어요.");
    }

    #[test]
    fn a_project_is_removed_only_after_every_task_stops() {
        let mut flow = ArchiveFlow::default();
        flow.ask(project(), tasks(&["result", "question", "start_unknown"]));
        let ask = asked(&flow);
        assert_eq!(ask.title(), "이 프로젝트에 끝나지 않은 작업이 3개 있어요");
        assert_eq!(ask.keep_label(), None);
        assert_eq!(ask.stop_label(), Some("모두 멈추고 프로젝트 제거하기"));
        flow.choose(UnfinishedWork::Stop);
        flow.ask(project(), tasks(&["start_unknown"]));
        for _ in 0..2 {
            let held = asked(&flow);
            assert_eq!(
                held.title(),
                "작업 1개를 멈추지 못해서 프로젝트를 제거하지 못했어요"
            );
            assert_eq!(
                held.text(),
                "시작됐는지 확인하지 못한 작업이에요. 나머지 작업 2개는 멈췄어요. 이 작업을 확인한 뒤 다시 제거해 주세요."
            );
            assert_eq!(held.keep_label(), None);
            assert_eq!(held.stop_label(), Some("다시 시도"));
            flow.choose(UnfinishedWork::Stop);
            flow.ask(project(), tasks(&["start_unknown"]));
        }
        flow.choose(UnfinishedWork::Stop);
        assert!(flow.archived("project"));
        assert_eq!(
            told(&flow),
            (
                "프로젝트를 목록에서 뺐어요.",
                "작업 3개를 모두 멈췄어요. 디스크의 파일은 그대로 남아 있어요.",
                None
            )
        );
    }

    #[test]
    fn only_a_chosen_target_reports_what_happened_to_its_work() {
        let mut flow = ArchiveFlow::default();
        assert!(!flow.archived("pm"));
        flow.ask(conversation(), tasks(&["result"]));
        assert!(!flow.archived("pm"));
        assert!(flow.choose(UnfinishedWork::Stop).is_some());
        assert_eq!(flow.card(), None);
        assert!(flow.choose(UnfinishedWork::Stop).is_none());
        assert!(!flow.archived("project"));
        flow.refused("pm");
        assert!(!flow.archived("pm"));
        flow.ask(conversation(), tasks(&["result"]));
        assert_eq!(asked(&flow).step, ArchiveStep::Unfinished);
    }
}
