use std::sync::Arc;

use desk_protocol::QueuedMessage;
use gpui::{
    Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, rgb, rgba,
};

use super::{ThreadPane, waiting_messages};
use crate::theme::{
    StatusTone, ThemePalette, component_size, radius, recovery_layout, space, type_scale,
};

pub const HINT_BUSY: &str = "지금 답변이 끝나면 하나씩 보냅니다";
pub const HINT_IDLE: &str = "하나씩 보내거나 지울 수 있습니다";
pub const DELETE_WARNING: &str = "지운 메시지는 되돌릴 수 없어요.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueAction {
    Load,
    Delete(String),
    SendNow(String),
}

pub type QueueHandler = Arc<dyn Fn(String, QueueAction) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueReply {
    pub action: QueueAction,
    pub outcome: Result<(), String>,
    pub messages: Option<Vec<QueuedMessage>>,
}

#[derive(Default)]
pub(super) struct KeptMessages {
    session: Option<String>,
    waiting: Vec<(String, String)>,
    messages: Vec<QueuedMessage>,
    confirming: Option<String>,
    working: Option<String>,
    promoted: Option<usize>,
    error: Option<String>,
}

impl KeptMessages {
    fn observe(&mut self, session_id: &str, waiting: Vec<(String, String)>) -> bool {
        if self.session.as_deref() != Some(session_id) {
            *self = Self {
                session: Some(session_id.to_string()),
                waiting,
                ..Self::default()
            };
            true
        } else if self.waiting != waiting {
            self.waiting = waiting;
            true
        } else {
            false
        }
    }

    fn begin(&mut self, message_id: &str) -> bool {
        if self.working.is_some() {
            return false;
        }
        self.working = Some(message_id.to_string());
        self.confirming = None;
        self.error = None;
        true
    }

    fn accept(&mut self, session_id: &str, reply: QueueReply) -> bool {
        if self.session.as_deref() != Some(session_id) {
            return false;
        }
        if reply.action != QueueAction::Load {
            self.working = None;
            self.error = reply.outcome.err();
        }
        if let Some(messages) = reply.messages {
            let gone = |id: &String| !messages.iter().any(|message| &message.id == id);
            if self.confirming.as_ref().is_some_and(gone) {
                self.confirming = None;
            }
            self.messages = messages;
        }
        true
    }

    fn text_of(&self, message_id: &str) -> Option<String> {
        self.messages
            .iter()
            .find(|message| message.id == message_id)
            .map(|message| message.text().to_string())
    }
}

impl ThreadPane {
    pub fn set_on_queue(&mut self, handler: QueueHandler) {
        self.on_queue = Some(handler);
    }

    pub(super) fn refresh_kept_messages(&mut self) {
        let Some(session_id) = self.displayed_session_id.clone() else {
            return;
        };
        let waiting = self
            .items
            .iter()
            .filter(|item| waiting_messages::is_waiting_prompt(item))
            .map(|item| (item.id.clone(), item.body.clone()))
            .collect();
        if self.kept.observe(&session_id, waiting)
            && let Some(run) = &self.on_queue
        {
            run(session_id, QueueAction::Load);
        }
    }

    pub fn apply_queue_reply(
        &mut self,
        session_id: &str,
        reply: QueueReply,
        cx: &mut Context<Self>,
    ) {
        if self.kept.session.as_deref() != Some(session_id) {
            return;
        }
        if reply.action != QueueAction::Load
            && let Some(place) = self.kept.promoted.take()
            && reply.outcome.is_err()
        {
            self.waiting_sends.put_back(place);
        }
        if self.kept.accept(session_id, reply) {
            cx.notify();
        }
    }

    pub fn press_send_kept(&mut self, message_id: &str, cx: &mut Context<Self>) {
        if !self.can_send() || !self.kept.begin(message_id) {
            return;
        }
        if let Some(text) = self.kept.text_of(message_id) {
            self.kept.promoted = self.waiting_sends.send_first(&text);
        }
        self.run_queue_action(QueueAction::SendNow(message_id.to_string()), cx);
    }

    pub fn press_delete_kept(&mut self, message_id: &str, cx: &mut Context<Self>) {
        self.kept.confirming = Some(message_id.to_string());
        cx.notify();
    }

    pub fn confirm_delete_kept(&mut self, message_id: &str, cx: &mut Context<Self>) {
        if !self.can_change_kept() || !self.kept.begin(message_id) {
            return;
        }
        self.run_queue_action(QueueAction::Delete(message_id.to_string()), cx);
    }

    fn cancel_delete_kept(&mut self, cx: &mut Context<Self>) {
        self.kept.confirming = None;
        cx.notify();
    }

    fn run_queue_action(&mut self, action: QueueAction, cx: &mut Context<Self>) {
        if let Some(session_id) = self.kept.session.clone()
            && let Some(run) = &self.on_queue
        {
            run(session_id, action);
        }
        cx.notify();
    }

    fn can_change_kept(&self) -> bool {
        self.send_connection().is_some() && self.controls_ready()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn current_kept_messages(&self) -> Vec<(String, String)> {
        self.kept
            .messages
            .iter()
            .map(|message| (message.id.clone(), message.text().to_string()))
            .collect()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn current_kept_error(&self) -> Option<String> {
        self.kept.error.clone()
    }

    pub(super) fn render_kept_messages(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.kept.messages.is_empty() || self.kept.session != self.displayed_session_id {
            return None;
        }
        let hint = if self.answer_underway() {
            HINT_BUSY
        } else {
            HINT_IDLE
        };
        let rows = self
            .kept
            .messages
            .iter()
            .enumerate()
            .map(|(ix, message)| self.render_kept_row(ix, message, palette, cx))
            .collect::<Vec<_>>();
        Some(
            div()
                .mx(px(space::S3_5U))
                .mt(px(space::S2U))
                .p(px(space::S2_5U))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line2))
                .child(
                    kept_line(
                        format!("대기 중 {}개 · {hint}", self.kept.messages.len()).into(),
                        rgb(palette.fg2),
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    div()
                        .id("kept-messages-list")
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .max_h(px(recovery_layout::LIST_MAX_HEIGHT_PX))
                        .overflow_y_scroll()
                        .children(rows),
                )
                .when_some(self.kept.error.clone(), |card, error| {
                    let (tone, _, _) = palette.badge_colors(StatusTone::Failed);
                    card.child(kept_line(error.into(), tone))
                }),
        )
    }

    fn render_kept_row(
        &self,
        ix: usize,
        message: &QueuedMessage,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let idle = self.kept.working.is_none();
        let can_send = idle && self.can_send();
        let can_change = idle && self.can_change_kept();
        let confirming = self.kept.confirming.as_deref() == Some(message.id.as_str());
        let row = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .line_clamp(2)
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg))
                    .child(message.text().to_string()),
            )
            .when(message.attachment_count() > 0, |row| {
                let count = message.attachment_count();
                row.child(kept_line(
                    format!("첨부 {count}개").into(),
                    rgb(palette.fg3),
                ))
            });
        let buttons = div().flex().flex_wrap().gap(px(space::S1_5U));
        if confirming {
            let (warn, _, _) = palette.badge_colors(StatusTone::Failed);
            let id = message.id.clone();
            let delete = kept_button(
                ("kept-message-delete-yes", ix),
                "지우기",
                can_change,
                palette,
            )
            .when(can_change, |button| {
                button.on_click(cx.listener(move |pane, _, _, cx| {
                    pane.confirm_delete_kept(&id, cx);
                }))
            });
            let keep = kept_button(("kept-message-delete-no", ix), "취소", true, palette)
                .on_click(cx.listener(|pane, _, _, cx| pane.cancel_delete_kept(cx)));
            row.child(kept_line(DELETE_WARNING.into(), warn))
                .child(buttons.child(delete).child(keep))
        } else {
            let id = message.id.clone();
            let send_label = if self.answer_underway() {
                "지금 보내기"
            } else {
                "보내기"
            };
            let send = kept_button(("kept-message-send", ix), send_label, can_send, palette).when(
                can_send,
                |button| {
                    button.on_click(cx.listener(move |pane, _, _, cx| {
                        pane.press_send_kept(&id, cx);
                    }))
                },
            );
            let id = message.id.clone();
            let delete = kept_button(("kept-message-delete", ix), "지우기", can_change, palette)
                .when(can_change, |button| {
                    button.on_click(cx.listener(move |pane, _, _, cx| {
                        pane.press_delete_kept(&id, cx);
                    }))
                });
            row.child(buttons.child(send).child(delete))
        }
    }
}

fn kept_line(text: SharedString, color: impl Into<gpui::Hsla>) -> Div {
    div()
        .w_full()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(color.into())
        .child(text)
}

fn kept_button(
    id: (&'static str, usize),
    label: &'static str,
    enabled: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .min_h(px(component_size::CONTROL_SM))
        .px(px(space::S2_5U))
        .flex()
        .items_center()
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label);
    if enabled {
        button
            .text_color(rgb(palette.fg))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(palette.s3)))
    } else {
        button.text_color(rgb(palette.fg3))
    }
}

#[cfg(test)]
mod tests {
    use desk_protocol::QueuedMessage;

    use super::{KeptMessages, QueueAction, QueueReply};

    fn message(id: &str, text: &str) -> QueuedMessage {
        QueuedMessage {
            id: id.to_string(),
            input: serde_json::json!({ "text": text, "attachments": [{}] }),
        }
    }

    fn reply(action: QueueAction, messages: &[QueuedMessage]) -> QueueReply {
        QueueReply {
            action,
            outcome: Ok(()),
            messages: Some(messages.to_vec()),
        }
    }

    #[test]
    fn the_list_is_read_again_only_when_the_conversation_or_its_waiting_messages_change() {
        let waiting = vec![("item-1".to_string(), "기다리는 말".to_string())];
        let mut kept = KeptMessages::default();
        assert!(kept.observe("s1", Vec::new()));
        assert!(!kept.observe("s1", Vec::new()));
        assert!(kept.observe("s1", waiting.clone()));
        assert!(!kept.observe("s1", waiting.clone()));
        assert!(kept.observe("s2", waiting));
    }

    #[test]
    fn an_answer_for_another_conversation_changes_nothing() {
        let mut kept = KeptMessages::default();
        kept.observe("s2", Vec::new());
        assert!(!kept.accept("s1", reply(QueueAction::Load, &[message("turn-1", "가")])));
        assert!(kept.messages.is_empty());
        assert!(kept.accept("s2", reply(QueueAction::Load, &[message("turn-2", "나")])));
        assert_eq!(kept.text_of("turn-2").as_deref(), Some("나"));
        assert_eq!(kept.messages[0].attachment_count(), 1);
    }

    #[test]
    fn one_message_is_handled_at_a_time_and_a_refusal_keeps_it() {
        let mut kept = KeptMessages::default();
        kept.observe("s1", Vec::new());
        let held = [message("turn-1", "가"), message("turn-2", "나")];
        kept.accept("s1", reply(QueueAction::Load, &held));
        assert!(kept.begin("turn-1"));
        assert!(!kept.begin("turn-2"));
        kept.accept("s1", reply(QueueAction::Load, &held));
        assert!(!kept.begin("turn-2"), "a reload does not finish the send");
        let mut refused = reply(QueueAction::SendNow("turn-1".to_string()), &held);
        refused.outcome = Err("거절".to_string());
        kept.accept("s1", refused);
        assert_eq!(kept.messages.len(), 2);
        assert_eq!(kept.error.as_deref(), Some("거절"));
        assert!(kept.begin("turn-2"));
        assert_eq!(kept.error, None);
    }
}
