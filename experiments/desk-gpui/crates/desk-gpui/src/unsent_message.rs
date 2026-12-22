use super::*;
use crate::backend::sanitize_user_prompt;
use crate::ui_components::render_secondary_button;
use desk_protocol::{
    DeskClient, Item, ItemRecord, ItemStatus, QueuedMessage, SessionSnapshot, SessionStatus,
    TurnStatus,
};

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
    turn_id: String,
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
        Some(Self {
            state,
            queue_id: None,
            turn_id: record.turn_id.clone(),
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

pub(crate) async fn offer_cancel(
    client: &DeskClient,
    session_id: &str,
    items: &mut [ThreadItemView],
) {
    if waiting_messages(items).next().is_none() {
        return;
    }
    if let Ok(queue) = client.list_queued_messages(session_id).await {
        join_queue(items, &queue);
    }
}

pub(crate) fn join_queue(items: &mut [ThreadItemView], queue: &[QueuedMessage]) {
    for unsent in waiting_messages(items) {
        unsent.queue_id = queue
            .iter()
            .find(|waiting| waiting.id.ends_with(&unsent.turn_id))
            .map(|waiting| waiting.id.clone());
    }
}

fn waiting_messages(items: &mut [ThreadItemView]) -> impl Iterator<Item = &mut UnsentMessage> {
    items
        .iter_mut()
        .filter_map(|item| match &mut item.role_kind {
            ThreadRoleKind::Unsent(unsent) if unsent.state != UnsentState::Cancelled => {
                Some(Arc::make_mut(unsent))
            }
            _ => None,
        })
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
            render_secondary_button(("thread-unsent-return", ix), "입력창에 넣기", palette)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    pane.update(cx, |pane, cx| {
                        pane.return_unsent(&id, cx);
                        pane.focus_composer(window, cx);
                    });
                }),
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

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn failed_sends(&self) -> Vec<(String, String)> {
        self.outbox
            .entries
            .values()
            .filter_map(|entry| {
                let reason = entry.failure.as_ref()?.reason().to_string();
                Some((entry.intent.content.text.to_string(), reason))
            })
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn said(turn: &str, status: &str, text: &str, files: usize) -> serde_json::Value {
        let file = json!({"kind": "text", "name": "메모.txt", "text": "메모"});
        json!({
            "sessionId": "sess-1", "threadId": "thread-1", "turnId": turn, "position": 1,
            "createdAt": "2026-12-23T00:00:00Z", "updatedAt": "2026-12-23T00:00:00Z",
            "item": {
                "id": format!("item-{turn}"), "kind": "user_message", "status": status,
                "input": {"text": text, "attachments": vec![file; files]}
            }
        })
    }

    fn turn(id: &str, status: &str) -> serde_json::Value {
        json!({
            "id": id, "threadId": "thread-1", "sessionId": "sess-1", "status": status,
            "startedAt": "2026-12-23T00:00:00Z"
        })
    }

    fn snapshot(provider: &str, session: &str) -> SessionSnapshot {
        serde_json::from_value(json!({
            "seq": 1,
            "session": {
                "id": "sess-1", "projectId": "proj-1", "role": "pm", "purpose": "",
                "provider": provider, "status": session, "cwd": "/tmp/work",
                "createdAt": "2026-12-23T00:00:00Z", "updatedAt": "2026-12-23T00:00:00Z"
            },
            "turns": [turn("t1", "completed"), turn("t2", "queued"), turn("t3", "cancelled")],
            "items": [
                said("t1", "completed", "보낸 말", 0),
                said("t2", "completed", "기다리는 말", 0),
                said("t3", "cancelled", "취소한 말", 1)
            ]
        }))
        .expect("snapshot")
    }

    fn shown(snap: &SessionSnapshot, queue: &[&str]) -> Vec<Option<UnsentMessage>> {
        let mut items = crate::backend::build_thread_items(snap);
        let queue: Vec<QueuedMessage> = queue
            .iter()
            .map(|id| QueuedMessage { id: id.to_string() })
            .collect();
        join_queue(&mut items, &queue);
        items
            .into_iter()
            .map(|item| match item.role_kind {
                ThreadRoleKind::Unsent(unsent) => Some(unsent.as_ref().clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_only_the_words_that_were_not_sent() {
        for provider in ["claude", "a-provider-we-have-never-seen"] {
            for (session, state, notice) in [
                (
                    "running",
                    UnsentState::AfterAnswer,
                    "답변이 끝나면 이어서 볼게요",
                ),
                ("idle", UnsentState::LeftOver, "아직 보내지 않았어요"),
            ] {
                let rows = shown(&snapshot(provider, session), &["turn-t9", "turn-t2"]);
                let [None, Some(waiting), Some(cancelled)] = rows.as_slice() else {
                    panic!("unexpected rows: {rows:?}");
                };
                assert_eq!((waiting.state, waiting.notice()), (state, notice));
                assert_eq!(waiting.queue_id.as_deref(), Some("turn-t2"));
                assert!(waiting.can_cancel() && waiting.returnable_text().is_none());
                assert_eq!(cancelled.state, UnsentState::Cancelled);
                assert_eq!(
                    cancelled.notice(),
                    "보내지 않은 말이에요. 첨부는 다시 골라 주세요."
                );
                assert_eq!(cancelled.returnable_text(), Some("취소한 말"));
                assert!(!cancelled.can_cancel());
            }
        }
    }

    #[test]
    fn offers_no_button_without_a_queue_entry_or_in_an_archived_conversation() {
        let snap = snapshot("claude", "idle");
        for queue in [&[][..], &["turn-t1", "turn-t3"][..]] {
            let rows = shown(&snap, queue);
            assert!(!rows.iter().flatten().any(UnsentMessage::can_cancel));
        }
        for mut unsent in shown(&snap, &["turn-t2"]).into_iter().flatten() {
            unsent.read_only = true;
            assert!(!unsent.can_cancel() && unsent.returnable_text().is_none());
        }
    }

    #[test]
    fn a_waiting_message_that_becomes_a_normal_one_starts_a_new_answer() {
        let waiting = crate::backend::build_thread_items(&snapshot("claude", "running"));
        let kinds: Vec<bool> = waiting
            .iter()
            .map(|item| matches!(item.role_kind, ThreadRoleKind::Unsent(_)))
            .collect();
        assert_eq!(kinds, [false, true, true]);
        let mut started = waiting.clone();
        started[1].role_kind = ThreadRoleKind::User;
        assert!(has_started(&waiting, &started));
        assert!(!has_started(&waiting, &waiting));
        assert!(!has_started(&waiting, &waiting[..1]));
        assert!(!has_started(&started, &started));
    }
}
