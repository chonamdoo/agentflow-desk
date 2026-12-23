use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use desk_protocol::{Item, ItemRecord, ItemStatus, Turn, TurnStatus};

use super::chat_send::SendIntent;
use super::{ThreadItemView, ThreadRoleKind};
use crate::backend::sanitize_user_prompt;
use crate::composer::ComposerAttachment;

pub const SENT_BADGE: &str = "나";
const WAITING_BADGE: &str = "대기 중";
const NOT_SENT_BADGE: &str = "보내지 않음";

pub const QUEUE_HINT: &str = "지금 보내면 이 응답이 끝난 뒤 차례로 전달돼요.";

pub fn prompt_badge(record: &ItemRecord, turn: Option<&Turn>) -> &'static str {
    let Item::UserMessage(message) = &record.item else {
        return SENT_BADGE;
    };
    if message.status == ItemStatus::Cancelled {
        NOT_SENT_BADGE
    } else if turn.is_some_and(|turn| turn.status == TurnStatus::Queued) {
        WAITING_BADGE
    } else {
        SENT_BADGE
    }
}

pub fn prompt_meta(badge: &str, time: Option<String>) -> Option<String> {
    if badge == SENT_BADGE {
        return time;
    }
    Some(match time {
        Some(time) => format!("{badge} · {time}"),
        None => badge.to_string(),
    })
}

pub fn was_delivered(record: &ItemRecord, turns: &[Turn]) -> bool {
    let turn = turns.iter().find(|turn| turn.id == record.turn_id);
    prompt_badge(record, turn) == SENT_BADGE
}

pub fn is_delivered_prompt(item: &ThreadItemView) -> bool {
    item.role_kind == ThreadRoleKind::User
        && item.badge != WAITING_BADGE
        && item.badge != NOT_SENT_BADGE
}

pub fn is_waiting_prompt(item: &ThreadItemView) -> bool {
    item.role_kind == ThreadRoleKind::User && item.badge == WAITING_BADGE
}

pub fn next_prompt_began(
    before: &[ThreadItemView],
    after: &[ThreadItemView],
    echo_due: bool,
) -> bool {
    let Some(latest) = after.iter().rfind(|item| is_delivered_prompt(item)) else {
        return false;
    };
    match before.iter().find(|item| item.id == latest.id) {
        Some(old) => old.badge == WAITING_BADGE,
        None => !echo_due && before.iter().any(is_delivered_prompt),
    }
}

pub fn same_prompt(typed: &str, shown: &str) -> bool {
    sanitize_user_prompt(typed) == shown.trim()
}

fn shows(item: &ThreadItemView, intent: &SendIntent) -> bool {
    let text = sanitize_user_prompt(&intent.content.text);
    item.body
        .strip_prefix(text.as_str())
        .is_some_and(|files| files.is_empty() == intent.content.files.is_empty())
}

#[derive(Default)]
pub struct WaitingSends(VecDeque<Arc<SendIntent>>);

impl WaitingSends {
    pub fn add(&mut self, intent: &Arc<SendIntent>) {
        self.0.push_back(Arc::clone(intent));
    }

    pub fn send_first(&mut self, prompt: &str) -> Option<usize> {
        let place = self
            .0
            .iter()
            .position(|intent| same_prompt(&intent.content.text, prompt))?;
        let intent = self.0.remove(place)?;
        self.0.push_front(intent);
        Some(place)
    }

    pub fn put_back(&mut self, place: usize) {
        if let Some(intent) = self.0.pop_front() {
            self.0.insert(place.min(self.0.len()), intent);
        }
    }

    pub fn forget(&mut self, id: u64) {
        self.0.retain(|intent| intent.id != id);
    }

    pub fn holds(&self, path: &Path) -> bool {
        self.0
            .iter()
            .flat_map(|intent| &intent.content.files)
            .any(|file| file.path == path)
    }

    pub fn skip_to(&mut self, prompt: &str) -> Vec<ComposerAttachment> {
        let place = self
            .0
            .iter()
            .position(|intent| same_prompt(&intent.content.text, prompt));
        files(self.0.drain(..place.unwrap_or(0)))
    }

    pub fn start(&mut self, prompt: &str) -> Vec<ComposerAttachment> {
        let started = self
            .0
            .pop_front_if(|intent| same_prompt(&intent.content.text, prompt));
        files(started.into_iter())
    }

    pub fn drop_cancelled(
        &mut self,
        before: &[ThreadItemView],
        after: &[ThreadItemView],
    ) -> Vec<ComposerAttachment> {
        let cancelled = |item: &&ThreadItemView| item.badge == NOT_SENT_BADGE;
        let known: Vec<&str> = before
            .iter()
            .filter(cancelled)
            .map(|item| item.id.as_str())
            .collect();
        let mut dropped = Vec::new();
        for item in after.iter().filter(cancelled) {
            if known.contains(&item.id.as_str()) {
                continue;
            }
            if let Some(place) = self.0.iter().position(|intent| shows(item, intent)) {
                dropped.extend(self.0.remove(place));
            }
        }
        files(dropped.into_iter())
    }

    pub fn clear(&mut self) -> Vec<ComposerAttachment> {
        files(self.0.drain(..))
    }
}

fn files(sends: impl Iterator<Item = Arc<SendIntent>>) -> Vec<ComposerAttachment> {
    sends
        .flat_map(|intent| intent.content.files.clone())
        .collect()
}

#[cfg(any(test, feature = "test-support"))]
impl super::ThreadPane {
    pub(crate) fn refused_sends(&self) -> Vec<(String, String)> {
        self.outbox
            .visible()
            .filter_map(|entry| {
                let failure = entry.failure.as_ref()?;
                Some((
                    entry.intent.content.text.to_string(),
                    failure.reason().to_string(),
                ))
            })
            .collect()
    }

    pub(crate) fn press_stop(&mut self, cx: &mut gpui::Context<Self>) {
        self.stop_active_working_turn(cx);
    }

    pub(crate) fn press_retry(&mut self, cx: &mut gpui::Context<Self>) {
        self.retry_last_working_prompt(cx);
    }
}

#[cfg(test)]
#[path = "waiting_messages_tests.rs"]
mod tests;
