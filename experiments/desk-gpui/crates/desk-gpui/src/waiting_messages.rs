use desk_protocol::{Item, ItemRecord, ItemStatus, Turn, TurnStatus};

use super::{ThreadItemView, ThreadRoleKind};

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

pub fn next_prompt_began(before: &[ThreadItemView], after: &[ThreadItemView]) -> bool {
    before
        .iter()
        .filter(|old| old.badge == WAITING_BADGE)
        .any(|old| {
            after
                .iter()
                .any(|new| new.id == old.id && is_delivered_prompt(new))
        })
}

#[cfg(test)]
#[path = "waiting_messages_tests.rs"]
mod tests;
