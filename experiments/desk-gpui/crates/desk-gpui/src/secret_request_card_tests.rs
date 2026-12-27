use desk_protocol::DeskError;
use serde_json::{Value, json};

use super::*;
use crate::composer::ComposerDragState;

const PLAINTEXT: &str = "typed-plaintext-must-not-leak";

type StopCase = (&'static str, fn(&mut SecretRequests));

fn request(id: &str, status: &str) -> SecretRequest {
    let row: Value = json!({
        "requestId": id,
        "sessionId": "s-1",
        "turnId": format!("turn-{id}"),
        "label": "배포 키",
        "reason": "배포에 필요해요.",
        "fields": [
            { "name": "key", "label": "API 키", "secret": true, "optional": false },
            { "name": "mail", "label": "이메일", "secret": false, "optional": true }
        ],
        "status": status,
        "templateId": "af.secret.request"
    });
    serde_json::from_value(row).expect("secret request row")
}

fn online() -> SecretRequestGate {
    SecretRequestGate {
        connected: true,
        visible: true,
        ..SecretRequestGate::default()
    }
}

fn opened(rows: Vec<SecretRequest>) -> SecretRequests {
    let mut state = SecretRequests::default();
    let load = state
        .sync(Some("s-1"), 1, online(), None)
        .expect("first load");
    state.loaded(&load, Ok(rows));
    state
}

fn typed() -> SecretRequests {
    let mut state = opened(vec![request("a", "pending")]);
    state.drafts[0].insert(None, PLAINTEXT);
    assert!(state.can_save());
    state
}

fn holds_plaintext(state: &SecretRequests) -> bool {
    state
        .drafts()
        .iter()
        .any(|draft| !draft.buffer.text().is_empty())
}

fn http(status: u16, code: &str) -> SecretRequestFailure {
    SecretRequestFailure::from(&DeskError::HttpStatus {
        status,
        message: json!({ "error": { "code": code } }).to_string(),
    })
}

#[test]
fn save_needs_every_required_value_and_sends_only_filled_fields() {
    let mut state = opened(vec![request("a", "pending")]);
    assert!(!state.can_save());
    state.drafts[1].insert(None, "me@example.com");
    assert!(!state.can_save());
    state.drafts[1].wipe();
    state.drafts[0].insert(None, "   ");
    assert!(!state.can_save());
    state.drafts[0].insert(None, PLAINTEXT);
    assert!(state.can_save());

    let (ticket, answer) = state.begin_save().expect("save");
    assert_eq!(ticket.request_id, "a");
    let SecretRequestAnswer::Save(values) = &answer else {
        panic!("save must carry values");
    };
    assert_eq!(values.len(), 1);
    assert!(!holds_plaintext(&state));
    assert!(!state.accepts_input());
    assert_eq!(state.answering(), Some(true));
    assert!(state.begin_save().is_none());
    assert!(state.begin_decline().is_none());

    assert!(
        state
            .answered(&ticket, Ok(SecretRequestStatus::Saved))
            .is_some()
    );
    assert!(state.current().is_none());
    assert_eq!(state.settled(), Some(SecretRequestStatus::Saved));
}

#[test]
fn a_late_list_does_not_reopen_an_answered_request() {
    let mut state = typed();
    let (ticket, _) = state.begin_decline().expect("decline");
    assert!(!holds_plaintext(&state));
    let load = state
        .answered(&ticket, Ok(SecretRequestStatus::Declined))
        .expect("reload");
    state.loaded(&load, Ok(vec![request("a", "pending")]));
    assert!(state.current().is_none());
    assert_eq!(state.settled(), Some(SecretRequestStatus::Declined));
}

#[test]
fn server_refusals_end_lock_or_reopen_the_card() {
    for (failure, expected) in [
        (http(409, "already_answered"), None),
        (
            http(409, "agent_stopped"),
            Some(SecretRequestStatus::Cancelled),
        ),
        (http(409, "expired"), Some(SecretRequestStatus::TimedOut)),
        (http(404, "not_found"), None),
    ] {
        let mut state = typed();
        let (ticket, _) = state.begin_save().expect("save");
        state.answered(&ticket, Err(failure));
        assert!(state.current().is_none(), "{failure:?}");
        assert_eq!(state.settled(), expected, "{failure:?}");
        assert!(state.notice().is_some(), "{failure:?}");
    }

    for (failure, reason) in [
        (http(403, "owner_required"), OWNER_ONLY),
        (http(403, "forbidden"), READ_ONLY),
    ] {
        let mut state = typed();
        let (ticket, _) = state.begin_save().expect("save");
        let load = state.answered(&ticket, Err(failure)).expect("reload");
        state.loaded(&load, Ok(vec![request("a", "pending")]));
        assert_eq!(state.lock_reason(), Some(reason));
        assert!(!state.accepts_input());
    }

    for (failure, notice) in [
        (http(400, "invalid_value"), INVALID_VALUES),
        (http(500, "store_failed"), NOT_SAVED),
        (
            SecretRequestFailure::from(&DeskError::Transport("lost".into())),
            UNCONFIRMED,
        ),
    ] {
        let mut state = typed();
        let (ticket, _) = state.begin_save().expect("save");
        state.answered(&ticket, Err(failure));
        assert!(state.accepts_input());
        assert!(!holds_plaintext(&state));
        assert!(!state.can_save());
        assert_eq!(state.notice(), Some(notice));
    }
}

#[test]
fn typed_values_are_wiped_when_the_card_stops_taking_input() {
    let cases: [StopCase; 9] = [
        ("disconnect", SecretRequests::clear_for_disconnect),
        ("heartbeat", |state| {
            let gate = SecretRequestGate {
                connected: false,
                ..online()
            };
            state.sync(Some("s-1"), 1, gate, None);
        }),
        ("other session", |state| {
            state.sync(Some("s-2"), 1, online(), None);
        }),
        ("no session", |state| {
            state.sync(None, 1, online(), None);
        }),
        ("other host", |state| {
            state.sync(Some("s-1"), 2, online(), None);
        }),
        ("archived", |state| {
            let gate = SecretRequestGate {
                archived: true,
                ..online()
            };
            state.sync(Some("s-1"), 1, gate, None);
        }),
        ("full stop", |state| {
            let gate = SecretRequestGate {
                full_stop: true,
                ..online()
            };
            state.sync(Some("s-1"), 1, gate, None);
        }),
        ("view closed", |state| {
            let gate = SecretRequestGate {
                visible: false,
                ..online()
            };
            state.sync(Some("s-1"), 1, gate, None);
        }),
        ("answered elsewhere", |state| {
            let load = state.reload_for("s-1").expect("reload");
            state.loaded(&load, Ok(vec![request("a", "saved")]));
        }),
    ];
    for (name, stop) in cases {
        let mut state = typed();
        stop(&mut state);
        assert!(!state.accepts_input(), "{name}");
        assert!(!holds_plaintext(&state), "{name}");
        state.sync(Some("s-1"), 1, online(), None);
        assert!(!holds_plaintext(&state), "{name} came back");
    }
}

#[test]
fn a_refresh_keeps_what_the_owner_is_typing() {
    let mut state = typed();
    let load = state.reload_for("s-1").expect("reload");
    state.loaded(
        &load,
        Ok(vec![request("a", "pending"), request("b", "pending")]),
    );
    assert_eq!(state.drafts()[0].buffer.text(), PLAINTEXT);
    assert_eq!(state.pending_count(), 2);

    let stale = load.clone();
    let newer = state.reload_for("s-1").expect("reload");
    state.loaded(&stale, Ok(Vec::new()));
    assert!(state.current().is_some());
    state.loaded(&newer, Ok(vec![request("b", "pending")]));
    assert_eq!(state.current().map(|r| r.request_id.as_str()), Some("b"));
    assert!(!holds_plaintext(&state));
}

#[test]
fn an_old_answer_does_not_touch_the_new_session() {
    let mut state = typed();
    let (ticket, _) = state.begin_save().expect("save");
    let load = state
        .sync(Some("s-2"), 1, online(), None)
        .expect("other session");
    state.loaded(&load, Ok(Vec::new()));
    assert!(
        state
            .answered(&ticket, Err(SecretRequestFailure::NotSaved))
            .is_none()
    );
    assert_eq!(state.notice(), None);
}

#[test]
fn an_older_server_shows_nothing_and_a_failed_read_is_retried() {
    let mut state = SecretRequests::default();
    let load = state
        .sync(Some("s-1"), 1, online(), None)
        .expect("first load");
    state.loaded(&load, Err(http(404, "unknown_route")));
    assert!(!state.shows_anything());
    assert!(state.retry_failed_load().is_none());

    let load = state.reload_for("s-1").expect("reload");
    state.loaded(&load, Err(SecretRequestFailure::Unconfirmed));
    assert_eq!(state.notice(), Some(LOAD_FAILED));
    let load = state.retry_failed_load().expect("retry");
    state.loaded(&load, Ok(vec![request("old", "saved")]));
    assert!(!state.shows_anything());
    state.sync(Some("s-1"), 1, online(), Some("turn-old"));
    assert_eq!(state.settled(), Some(SecretRequestStatus::Saved));
}

#[test]
fn debug_output_and_masked_text_never_hold_the_typed_value() {
    let mut state = typed();
    let printed = format!("{state:#?}");
    assert!(!printed.contains(PLAINTEXT));
    assert!(printed.contains("[redacted]"));

    assert!(state.is_masked(0));
    assert!(!state.is_masked(1));
    let shown = ShownText::new(&state.drafts()[0].buffer, state.is_masked(0));
    assert_eq!(shown.text, MASK.repeat(PLAINTEXT.len()));
    assert_eq!(shown.cursor, shown.text.len());

    state.toggle_reveal(0);
    assert!(!state.is_masked(0));
    assert!(state.conceal());
    assert!(state.is_masked(0));

    let (ticket, answer) = state.begin_save().expect("save");
    assert!(!format!("{ticket:?} {answer:?} {state:?}").contains(PLAINTEXT));
}

#[test]
fn masked_positions_map_back_to_whole_characters() {
    let mut draft = SecretDraft::new();
    draft.insert(None, "가a나");
    draft.buffer.move_left();
    let shown = ShownText::new(&draft.buffer, true);
    assert_eq!(shown.cursor, 2 * MASK.len());
    let value = draft.buffer.text();
    for (index, byte) in [(0, 0), (1, 3), (2, 4), (3, 7), (9, 7)] {
        assert_eq!(shown.byte_in(value, index * MASK.len()), byte);
    }

    let mut long = SecretDraft::new();
    long.insert(None, &"가".repeat(2_000));
    let shown = ShownText::new(&long.buffer, true);
    assert_eq!(shown.text.chars().count(), SHOWN_CHARS_BESIDE_CURSOR);
    assert_eq!(
        shown.byte_in(long.buffer.text(), shown.cursor),
        long.buffer.text().len()
    );
}

#[test]
fn pasted_keys_keep_their_lines_and_long_values_are_refused() {
    let mut state = opened(vec![request("a", "pending")]);
    state.drafts[0].insert(None, "-----BEGIN-----\r\nline\0\r\n-----END-----\r\n");
    assert_eq!(
        state.drafts()[0].buffer.text(),
        "-----BEGIN-----\nline\n-----END-----"
    );
    state.drafts[0].insert(None, "\n");
    assert!(!state.drafts()[0].buffer.text().ends_with('\n'));

    state.drafts[0].insert(None, &"x".repeat(SECRET_VALUE_MAX_BYTES));
    assert!(!state.can_save());
    assert_eq!(state.notice(), Some(TOO_LONG));
}

#[test]
fn a_request_with_only_optional_fields_can_be_saved_empty() {
    let mut row = request("a", "pending");
    for field in &mut row.fields {
        field.optional = true;
    }
    let mut state = opened(vec![row]);
    assert!(state.can_save());
    assert!(!state.can_save_with_enter());
    let (_, answer) = state.begin_save().expect("save");
    let SecretRequestAnswer::Save(values) = &answer else {
        panic!("save must carry values");
    };
    assert_eq!(values.len(), 0);
}

#[test]
fn a_failed_answer_is_explained_only_beside_its_own_request() {
    let mut state = typed();
    let (ticket, _) = state.begin_save().expect("save");
    let load = state
        .answered(&ticket, Err(SecretRequestFailure::Unconfirmed))
        .expect("reload");
    assert_eq!(state.notice(), Some(UNCONFIRMED));
    state.loaded(&load, Ok(vec![request("a", "saved")]));
    assert_eq!(state.settled(), Some(SecretRequestStatus::Saved));
    assert_eq!(state.notice(), None);

    let mut state = opened(vec![request("a", "pending"), request("b", "pending")]);
    state.drafts[0].insert(None, PLAINTEXT);
    let (ticket, _) = state.begin_save().expect("save");
    let load = state
        .answered(&ticket, Err(http(409, "already_answered")))
        .expect("reload");
    assert_eq!(state.current().map(|r| r.request_id.as_str()), Some("b"));
    assert_eq!(state.notice(), None);
    state.loaded(&load, Ok(vec![request("b", "pending")]));
    let load = state.reload_for("s-1").expect("reload");
    state.loaded(&load, Ok(vec![request("b", "saved")]));
    assert!(state.current().is_none());
    assert_eq!(state.notice(), None);
}

#[test]
fn a_failure_notice_stays_until_the_text_really_changes() {
    let failed = || {
        let mut state = typed();
        let (ticket, _) = state.begin_save().expect("save");
        state.answered(&ticket, Err(SecretRequestFailure::NotSaved));
        assert_eq!(state.notice(), Some(NOT_SAVED));
        state
    };
    let mut state = failed();
    state.select(0, |buffer| {
        ComposerDragState::default().begin_click(buffer, 0, 1, false);
    });
    state.select(0, ComposerBuffer::unmark_text);
    state.select(0, ComposerBuffer::select_all);
    state.select(0, |buffer| buffer.move_left_with_select(true));
    state.edit(0, |draft| draft.buffer.backspace());
    state.edit(0, |draft| draft.insert(None, "\n"));
    state.edit(0, |draft| draft.compose(None, "", None));
    assert_eq!(state.notice(), Some(NOT_SAVED));

    state.edit(0, |draft| draft.insert(None, "k"));
    assert_eq!(state.notice(), None);

    let mut state = failed();
    state.edit(0, |draft| draft.compose(None, "ㅎ", None));
    assert_eq!(state.notice(), None);

    let mut state = failed();
    state.sync(Some("s-2"), 1, online(), None);
    assert_eq!(state.notice(), None);
}

#[test]
fn a_failed_decline_does_not_talk_about_saving() {
    for (failure, expected) in [
        (http(409, "already_answered"), DECLINE_ALREADY_ANSWERED),
        (http(409, "agent_stopped"), DECLINE_AGENT_STOPPED),
        (http(409, "expired"), DECLINE_EXPIRED),
        (http(500, "store_failed"), NOT_DECLINED),
        (SecretRequestFailure::Unconfirmed, DECLINE_UNCONFIRMED),
    ] {
        let mut state = typed();
        let (ticket, _) = state.begin_decline().expect("decline");
        state.answered(&ticket, Err(failure));
        assert_eq!(state.notice(), Some(expected), "{failure:?}");
        assert!(!expected.contains("저장"));
    }
}

#[test]
fn an_archived_session_hides_the_settled_line() {
    let mut state = opened(vec![request("a", "saved")]);
    state.sync(Some("s-1"), 1, online(), Some("turn-a"));
    assert_eq!(state.settled(), Some(SecretRequestStatus::Saved));
    let gate = SecretRequestGate {
        archived: true,
        ..online()
    };
    state.sync(Some("s-1"), 1, gate, Some("turn-a"));
    assert_eq!(state.settled(), None);
    assert!(!state.shows_anything());
}
