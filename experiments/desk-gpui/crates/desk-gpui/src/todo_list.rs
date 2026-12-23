use gpui::{
    Div, FontWeight, Hsla, ParentElement, SharedString, Stateful, Styled, div, prelude::*, px, rgb,
    rgba,
};
use serde_json::Value;

use crate::bots_pane::LayoutProbe;
use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, border, component_size, radius, space, type_scale};

pub const STEP_MARK_SIZE: f32 = component_size::ICON_MD + border::THICK;
pub const STEP_CHECK_SIZE: f32 = space::S3U;
pub const STEP_MARK_PROBE: &str = "todo-step-mark";
pub const STEP_CHECK_PROBE: &str = "todo-step-check";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoState {
    Pending,
    Running,
    Stopped,
    Done,
}

impl TodoState {
    fn from_wire(status: Option<&str>, list_open: bool) -> Self {
        match status.map(str::trim) {
            Some("completed") => Self::Done,
            Some("in_progress") if list_open => Self::Running,
            Some("in_progress") => Self::Stopped,
            _ => Self::Pending,
        }
    }

    pub(crate) fn label_ko(self) -> Option<&'static str> {
        match self {
            Self::Pending => None,
            Self::Running => Some("진행 중"),
            Self::Stopped => Some("멈춤"),
            Self::Done => Some("완료"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoEntry {
    pub text: String,
    pub state: TodoState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoList {
    pub entries: Vec<TodoEntry>,
}

impl TodoList {
    pub fn from_item(item: &Value, turn_ended: bool) -> Option<Self> {
        let list_open =
            !turn_ended && item.get("status").and_then(Value::as_str) == Some("in_progress");
        let entries: Vec<TodoEntry> = item
            .get("todos")?
            .as_array()?
            .iter()
            .filter_map(|entry| {
                let text = entry.get("text")?.as_str()?.trim();
                (!text.is_empty()).then(|| TodoEntry {
                    text: text.to_string(),
                    state: TodoState::from_wire(
                        entry.get("status").and_then(Value::as_str),
                        list_open,
                    ),
                })
            })
            .collect();
        (!entries.is_empty()).then_some(Self { entries })
    }

    pub fn done_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.state == TodoState::Done)
            .count()
    }

    pub fn progress(&self) -> String {
        format!("{}/{}", self.done_count(), self.entries.len())
    }

    pub fn title(&self) -> String {
        format!("할 일 {}", self.progress())
    }

    pub fn plain_text(&self) -> String {
        self.entries
            .iter()
            .map(|entry| match entry.state.label_ko() {
                Some(label) => format!("- {} ({label})", entry.text),
                None => format!("- {}", entry.text),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn observe_child(el: Div, probe: Option<&LayoutProbe>, key: &'static str) -> Div {
    el.when_some(probe.cloned(), |el, probe| {
        el.on_children_prepainted(move |children, _, _| {
            if let (Some(bounds), Ok(mut map)) = (children.first(), probe.lock()) {
                map.insert(key, *bounds);
            }
        })
    })
}

pub(crate) fn step_mark(
    state: TodoState,
    palette: &ThemePalette,
    probe: Option<&LayoutProbe>,
) -> Div {
    let ring = div()
        .size(px(STEP_MARK_SIZE))
        .flex_shrink_0()
        .rounded(px(radius::PILL))
        .flex()
        .items_center()
        .justify_center();
    match state {
        TodoState::Pending => ring.border_1().border_color(rgba(palette.line2)),
        TodoState::Running => ring.bg(rgb(palette.running)).child(
            div()
                .size(px(space::S2U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s1)),
        ),
        TodoState::Stopped => ring
            .border(px(border::THICK))
            .border_color(rgb(palette.fg2)),
        TodoState::Done => observe_child(ring, probe, STEP_CHECK_PROBE)
            .bg(rgb(palette.done))
            .child(icon_svg(
                IconName::Check,
                STEP_CHECK_SIZE,
                Hsla::from(rgb(palette.s1)),
            )),
    }
}

fn step_row(entry: &TodoEntry, palette: &ThemePalette, probe: Option<&LayoutProbe>) -> Div {
    let mark_probe = probe.filter(|_| entry.state == TodoState::Done);
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(space::S2_5U))
        .line_height(px(type_scale::LH_BODY))
        .child(
            observe_child(div(), mark_probe, STEP_MARK_PROBE)
                .h(px(type_scale::LH_BODY))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(step_mark(entry.state, palette, probe)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::BODY))
                .text_color(rgb(if entry.state == TodoState::Pending {
                    palette.fg2
                } else {
                    palette.fg
                }))
                .child(entry.text.clone()),
        )
        .when_some(entry.state.label_ko(), |row, label| {
            row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg2))
                    .child(label),
            )
        })
}

pub fn render_steps(list: &TodoList, palette: &ThemePalette, probe: Option<&LayoutProbe>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .children(
            list.entries
                .iter()
                .map(|entry| step_row(entry, palette, probe)),
        )
}

pub fn open_button(index: usize, palette: &'static ThemePalette) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("thread-todo-open-{index}")))
        .tab_index(0)
        .flex_shrink_0()
        .whitespace_nowrap()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .cursor_pointer()
        .hover(|style| style.bg(palette.sidebar_hover_bg()))
        .focus(|style| style.shadow(palette.settings_outline(rgb(palette.ring).into())))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg2))
        .child("목록")
        .child(icon_svg(
            IconName::ChevronRight,
            component_size::ICON_SM,
            Hsla::from(rgb(palette.fg3)),
        ))
}

pub fn render_card(
    list: &TodoList,
    open_list: Option<Stateful<Div>>,
    palette: &ThemePalette,
    probe: Option<&LayoutProbe>,
) -> Div {
    div()
        .w_full()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(type_scale::TITLE))
                        .line_height(px(type_scale::LH_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(list.title()),
                )
                .children(open_list),
        )
        .child(render_steps(list, palette, probe))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn states(list: &TodoList) -> Vec<TodoState> {
        list.entries.iter().map(|entry| entry.state).collect()
    }

    fn server_item(status: &str) -> Value {
        json!({
            "id": "turn-1:todo",
            "kind": "todo_list",
            "status": status,
            "todos": [
                { "id": "1", "text": "저장 위치 찾기", "status": "completed" },
                { "text": "남은 자리 표시", "status": "completed" },
                { "text": "신청 마감 처리", "status": "in_progress" },
                { "text": "검사 4개 실행", "status": "pending" }
            ]
        })
    }

    #[test]
    fn open_list_counts_done_entries_and_keeps_the_running_one() {
        let list = TodoList::from_item(&server_item("in_progress"), false).expect("list");
        assert_eq!(list.title(), "할 일 2/4");
        assert_eq!(
            states(&list),
            [
                TodoState::Done,
                TodoState::Done,
                TodoState::Running,
                TodoState::Pending
            ]
        );
        assert_eq!(
            list.plain_text(),
            "- 저장 위치 찾기 (완료)\n- 남은 자리 표시 (완료)\n- 신청 마감 처리 (진행 중)\n- 검사 4개 실행"
        );
    }

    #[test]
    fn nothing_is_running_after_the_list_or_the_turn_has_ended() {
        for (status, turn_ended) in [("completed", false), ("in_progress", true)] {
            let list = TodoList::from_item(&server_item(status), turn_ended).expect("list");
            assert_eq!(list.title(), "할 일 2/4");
            assert_eq!(
                states(&list)[2],
                TodoState::Stopped,
                "{status} {turn_ended}"
            );
        }
    }

    #[test]
    fn lists_without_readable_entries_are_not_shown() {
        for item in [
            json!({ "status": "in_progress", "todos": [] }),
            json!({ "status": "in_progress", "todos": [{ "text": "  ", "status": "pending" }] }),
            json!({ "status": "in_progress", "items": [{ "text": "x", "completed": true }] }),
            json!({ "status": "in_progress" }),
        ] {
            assert_eq!(TodoList::from_item(&item, false), None, "{item}");
        }
    }
}
