use super::*;
use crate::backend::sanitize_user_prompt;
use crate::ui_components::render_secondary_button;
use desk_protocol::{Item, ItemRecord, ItemStatus, SessionSnapshot, SessionStatus, TurnStatus};

pub type CancelQueuedHandler = Arc<dyn Fn(String, String) + Send + Sync>;

pub(crate) const SEND_OFFLINE_KO: &str =
    "서버에 연결되지 않아 보내지 못했어요. 쓴 글은 그대로 있어요.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsentState {
    AfterAnswer,
    LeftOver,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsentMessage {
    pub(crate) state: UnsentState,
    pub(crate) queue_id: Option<String>,
    text: String,
    has_files: bool,
    read_only: bool,
}

impl UnsentMessage {
    pub(crate) fn read(snap: &SessionSnapshot, record: &ItemRecord) -> Option<Self> {
        let Item::UserMessage(message) = &record.item else {
            return None;
        };
        let queued = snap
            .turns
            .iter()
            .any(|turn| turn.id == record.turn_id && turn.status == TurnStatus::Queued);
        let answering = matches!(
            snap.session.status,
            SessionStatus::Starting | SessionStatus::Running | SessionStatus::Waiting
        );
        let state = match (message.status, queued) {
            (ItemStatus::Cancelled, _) => UnsentState::Cancelled,
            (_, true) if answering => UnsentState::AfterAnswer,
            (_, true) => UnsentState::LeftOver,
            (_, false) => return None,
        };
        let queue_id = snap
            .queued_messages
            .iter()
            .find(|waiting| queued && waiting.id.ends_with(&record.turn_id))
            .map(|waiting| waiting.id.clone());
        Some(Self {
            state,
            queue_id,
            text: sanitize_user_prompt(&message.input.text),
            has_files: !message.input.attachments.is_empty(),
            read_only: false,
        })
    }

    pub(crate) fn notice(&self) -> &'static str {
        match self.state {
            UnsentState::AfterAnswer => "답변이 끝나면 이어서 볼게요",
            UnsentState::LeftOver => "아직 보내지 않았어요",
            UnsentState::Cancelled if self.has_files => {
                "보내지 않은 말이에요. 첨부는 다시 골라 주세요."
            }
            UnsentState::Cancelled => "보내지 않은 말이에요.",
        }
    }

    pub(crate) fn can_cancel(&self) -> bool {
        !self.read_only && self.queue_id.is_some()
    }

    pub(crate) fn returnable_text(&self) -> Option<&str> {
        (self.state == UnsentState::Cancelled && !self.read_only && !self.text.is_empty())
            .then_some(self.text.as_str())
    }
}

pub(crate) fn mark_unsent(snap: &SessionSnapshot, items: &mut [ThreadItemView]) {
    for record in &snap.items {
        let Some(unsent) = UnsentMessage::read(snap, record) else {
            continue;
        };
        if let Some(item) = items
            .iter_mut()
            .find(|item| record.item.id() == Some(item.id.as_str()))
        {
            item.meta = None;
            item.role_kind = ThreadRoleKind::Unsent(Arc::new(unsent));
        }
    }
}

pub(super) fn has_started(previous: &[ThreadItemView], next: &[ThreadItemView]) -> bool {
    previous
        .iter()
        .filter(|item| matches!(item.role_kind, ThreadRoleKind::Unsent(_)))
        .any(|waiting| {
            next.iter()
                .any(|item| item.id == waiting.id && item.role_kind == ThreadRoleKind::User)
        })
}

pub(super) fn render_unsent_row(
    ix: usize,
    item_id: &str,
    unsent: &UnsentMessage,
    palette: &'static ThemePalette,
    pane: &Entity<ThreadPane>,
) -> Div {
    let row = crate::ui_components::render_wrap_chip_row()
        .justify_end()
        .items_center()
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(unsent.notice()),
        );
    let (pane, id) = (pane.clone(), item_id.to_string());
    if unsent.can_cancel() {
        return row.child(
            render_secondary_button(("thread-unsent-cancel", ix), "보내기 취소", palette).on_click(
                move |_, _, cx| {
                    cx.stop_propagation();
                    pane.update(cx, |pane, cx| pane.cancel_unsent(&id, cx));
                },
            ),
        );
    }
    row.when(unsent.returnable_text().is_some(), |row| {
        row.child(
            render_secondary_button(("thread-unsent-return", ix), "입력창에 넣기", palette).on_click(
                move |_, window, cx| {
                    cx.stop_propagation();
                    pane.update(cx, |pane, cx| {
                        pane.return_unsent(&id, cx);
                        pane.focus_composer(window, cx);
                    });
                },
            ),
        )
    })
}

impl ThreadPane {
    pub fn set_on_cancel_queued(&mut self, handler: CancelQueuedHandler) {
        self.on_cancel_queued = Some(handler);
    }

    pub(super) fn settle_unsent(&self, items: &mut Vec<ThreadItemView>) {
        let read_only = self.is_session_archived();
        items.retain_mut(|item| {
            if item.body.is_empty()
                && let Some(kept) = self.cancelled_messages.get(&item.id)
            {
                *item = kept.clone();
            }
            let ThreadRoleKind::Unsent(unsent) = &mut item.role_kind else {
                return true;
            };
            if read_only {
                Arc::make_mut(unsent).read_only = true;
            }
            !item.body.is_empty()
        });
    }

    pub(crate) fn cancel_unsent(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let (Some(session), Some(handler)) =
            (self.session_id.clone(), self.on_cancel_queued.clone())
        else {
            return;
        };
        let Some(at) = self.items.iter().position(|item| item.id == item_id) else {
            return;
        };
        let ThreadRoleKind::Unsent(unsent) = &mut self.items[at].role_kind else {
            return;
        };
        let Some(queue_id) = Arc::make_mut(unsent).queue_id.take() else {
            return;
        };
        let mut cancelled = unsent.as_ref().clone();
        cancelled.state = UnsentState::Cancelled;
        let mut kept = self.items[at].clone();
        kept.role_kind = ThreadRoleKind::Unsent(Arc::new(cancelled));
        self.cancelled_messages.insert(item_id.to_string(), kept);
        let row = visible_thread_item_count(&self.items[..at]);
        self.list_state.splice(row..row + 1, 1);
        handler(session, queue_id);
        cx.notify();
    }

    pub(crate) fn return_unsent(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let text = self
            .items
            .iter()
            .find(|item| item.id == item_id)
            .and_then(|item| match &item.role_kind {
                ThreadRoleKind::Unsent(unsent) => unsent.returnable_text(),
                _ => None,
            })
            .map(str::to_string);
        if let Some(text) = text {
            self.merge_composer_prefill(&text, cx);
        }
    }

    pub(super) fn explain_offline_send(&mut self, cx: &mut Context<Self>) {
        let has_draft =
            !self.composer.text().trim().is_empty() || !self.pending_attachments.is_empty();
        if has_draft && self.send_connection().is_none() {
            self.error_message = Some(SEND_OFFLINE_KO.to_string());
            cx.notify();
        }
    }
}
