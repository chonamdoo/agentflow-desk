use std::time::{Duration, Instant};

use desk_protocol::SessionSnapshot;
use serde_json::{Value, json};

use super::*;
use crate::backend::build_thread_items;
use crate::thread_pane::build_thread_working_card_data;

const PROVIDERS: [&str; 4] = ["claude", "codex", "agy", "never-seen-local"];

fn turn(id: &str, status: &str) -> Value {
    json!({
        "id": id,
        "threadId": "thread-1",
        "sessionId": "session-1",
        "status": status,
        "startedAt": "2026-12-23T10:00:00Z",
        "kind": "messages",
    })
}

fn message(turn: &str, position: u64, status: &str) -> Value {
    json!({
        "sessionId": "session-1",
        "threadId": "thread-1",
        "turnId": turn,
        "position": position,
        "createdAt": "2026-12-23T10:00:00Z",
        "item": {
            "id": format!("user-{turn}"),
            "kind": "user_message",
            "status": status,
            "input": { "text": format!("{turn} 요청"), "origin": "owner", "attachments": [] },
        },
    })
}

fn snapshot(provider: &str, second: (&str, &str)) -> SessionSnapshot {
    let failure = json!({
        "sessionId": "session-1",
        "threadId": "thread-1",
        "turnId": "first",
        "position": 2,
        "createdAt": "2026-12-23T10:00:01Z",
        "item": { "id": "error-1", "kind": "error", "status": "failed", "error": { "message": "빌드 실패" } },
    });
    serde_json::from_value(json!({
        "seq": 1,
        "session": { "id": "session-1", "provider": provider, "status": "active" },
        "turns": [turn("first", "running"), turn("second", second.0)],
        "items": [message("first", 1, "completed"), failure, message("second", 3, second.1)],
    }))
    .expect("server snapshot")
}

fn second_prompt(items: &[ThreadItemView]) -> &ThreadItemView {
    items
        .iter()
        .find(|item| item.id == "user-second")
        .expect("the second message stays in the conversation")
}

#[test]
fn a_message_says_whether_it_is_waiting_for_every_provider() {
    for provider in PROVIDERS {
        for (state, label) in [
            (("queued", "completed"), Some("대기 중 · ")),
            (("interrupted", "cancelled"), Some("보내지 않음 · ")),
            (("running", "completed"), None),
        ] {
            let items = build_thread_items(&snapshot(provider, state));
            let prompt = second_prompt(&items);
            let meta = prompt.meta.as_deref().expect("time");
            assert_eq!(prompt.body, "second 요청", "{provider}");
            match label {
                Some(label) => assert!(meta.starts_with(label), "{provider}: {meta}"),
                None => assert!(!meta.contains('·'), "{provider}: {meta}"),
            }
            assert_eq!(is_delivered_prompt(prompt), label.is_none(), "{provider}");
        }
    }
}

#[test]
fn a_message_the_server_ran_and_then_stopped_is_not_called_unsent() {
    let items = build_thread_items(&snapshot("claude", ("interrupted", "completed")));
    assert!(is_delivered_prompt(second_prompt(&items)));
}

#[test]
fn a_waiting_message_does_not_hide_what_the_current_run_did() {
    let now = Instant::now();
    let snap = snapshot("never-seen-local", ("queued", "completed"));
    assert!(was_delivered(&snap.items[0], &snap.turns));
    assert!(!was_delivered(&snap.items[2], &snap.turns));
    let items = build_thread_items(&snap);
    let card = |items: &[ThreadItemView]| {
        build_thread_working_card_data(
            "session-1",
            "failed",
            false,
            items,
            None,
            Some(now),
            Some(now),
            Some(1200),
            false,
            false,
            now + Duration::from_secs(2),
        )
    };
    let without_queue = card(&items[..items.len() - 1]).expect("card");
    let with_queue = card(&items).expect("card");
    assert_eq!(with_queue.visual_state, without_queue.visual_state);
    assert_eq!(
        with_queue.note.map(|note| note.body),
        without_queue.note.map(|note| note.body)
    );
}

#[test]
fn the_next_answer_is_timed_from_when_its_message_was_picked_up() {
    let waiting = build_thread_items(&snapshot("claude", ("queued", "completed")));
    let picked_up = build_thread_items(&snapshot("claude", ("running", "completed")));
    let cancelled = build_thread_items(&snapshot("claude", ("interrupted", "cancelled")));
    for echo_due in [false, true] {
        assert!(next_prompt_began(&waiting, &picked_up, echo_due));
        assert!(!next_prompt_began(&waiting, &waiting, echo_due));
        assert!(!next_prompt_began(&waiting, &cancelled, echo_due));
        assert!(!next_prompt_began(&picked_up, &picked_up, echo_due));
        assert!(!next_prompt_began(&[], &picked_up, echo_due));
    }
}

#[test]
fn the_next_answer_is_timed_even_if_its_message_was_never_seen_waiting() {
    let picked_up = build_thread_items(&snapshot("codex", ("running", "completed")));
    let before = picked_up[..picked_up.len() - 1].to_vec();
    assert!(next_prompt_began(&before, &picked_up, false));
    assert!(!next_prompt_began(&before, &picked_up, true));
    assert!(!next_prompt_began(&picked_up[1..], &picked_up, false));
}

#[test]
fn sending_one_ahead_keeps_the_others_and_a_refusal_restores_the_order() {
    let mut outbox = crate::thread_pane::chat_send::SendOutbox::default();
    let mut sends = WaitingSends::default();
    for (session, text) in [("a", "첫째"), ("b", "둘째"), ("c", "셋째")] {
        let intent = outbox
            .capture_retry(
                std::sync::Arc::from("server"),
                session,
                text.to_string(),
                Vec::new(),
                None,
            )
            .expect("intent");
        sends.add(&intent);
    }
    let order = |sends: &WaitingSends| {
        sends
            .0
            .iter()
            .map(|intent| intent.content.text.to_string())
            .collect::<Vec<_>>()
    };
    let place = sends.send_first("셋째").expect("waiting");
    assert_eq!(order(&sends), ["셋째", "첫째", "둘째"]);
    sends.put_back(place);
    assert_eq!(order(&sends), ["첫째", "둘째", "셋째"]);
    assert_eq!(sends.send_first("없는 말"), None);
}
