use desk_protocol::ProviderDescriptorDto;
use serde_json::json;

use super::*;

fn row(id: &str, turn: &str, status: &str, reason: Option<&str>) -> ToolApproval {
    serde_json::from_value(json!({
        "approvalId": id,
        "sessionId": "sess-1",
        "executionCwd": "/work/desk",
        "turnId": turn,
        "provider": "someone-new",
        "requestId": format!("req-{id}"),
        "toolName": "Bash",
        "toolInput": { "command": "ls" },
        "riskLevel": "high",
        "mobileApprovable": false,
        "actionHash": "a".repeat(64),
        "status": status,
        "decisionReason": reason,
        "createdAt": format!("2026-12-23T00:00:0{}+00:00", id.len()),
        "expiresAt": format!("2026-12-23T00:02:0{}+00:00", id.len()),
    }))
    .expect("approval")
}

fn no_providers() -> ProviderRegistry {
    ProviderRegistry(Vec::<ProviderDescriptorDto>::new())
}

fn open(rows: Vec<ToolApproval>) -> ToolApprovals {
    let mut state = ToolApprovals::default();
    assert!(state.follow(Some("sess-1"), 1));
    list(&mut state, rows);
    state
}

fn list(state: &mut ToolApprovals, rows: Vec<ToolApproval>) {
    let (session, ticket) = state.next_read().expect("open session");
    assert!(state.accept(&session, ticket, Ok(rows)));
}

fn result_texts(state: &ToolApprovals) -> Vec<String> {
    state.results().into_iter().map(|line| line.text).collect()
}

#[test]
fn a_provider_the_app_does_not_know_is_shown_by_its_id_and_can_be_answered() {
    let state = open(vec![row("a", "turn-1", "pending", None)]);
    let dock = state.dock(None, &no_providers());
    let card = &dock.cards[0];
    assert_eq!(card.provider, "someone-new");
    assert_eq!(card.risk, "위험도 높음");
    assert_eq!(card.folder.as_deref(), Some("/work/desk"));
    assert_eq!(card.input[0].label, "명령");
    assert!(
        card.timing
            .as_deref()
            .is_some_and(|text| text.contains("2분 안에"))
    );
    assert!(card.can_approve && card.can_deny && card.notice.is_none());
}

#[test]
fn each_hold_blocks_what_the_server_would_refuse_and_says_why() {
    let state = open(vec![row("a", "turn-1", "pending", None)]);
    for (hold, deny) in [
        (Hold::Offline, false),
        (Hold::ViewOnly, false),
        (Hold::Host, true),
    ] {
        let card = state.dock(Some(hold), &no_providers()).cards.remove(0);
        assert_eq!((card.can_approve, card.can_deny), (false, deny), "{hold:?}");
        assert_eq!(card.notice.as_deref(), Some(hold.notice()));
    }
}

#[test]
fn an_answer_that_is_late_for_another_session_or_an_older_read_is_dropped() {
    let mut state = open(vec![row("a", "turn-1", "pending", None)]);
    let (session, old) = state.next_read().expect("read");
    let (_, new) = state.next_read().expect("read");
    assert!(!state.accept(&session, old, Ok(Vec::new())));
    assert!(!state.accept("sess-2", new, Ok(Vec::new())));
    assert_eq!(state.rows.len(), 1);

    assert!(state.follow(Some("sess-2"), 1));
    assert!(state.rows.is_empty());
    assert!(!state.accept(&session, new, Ok(vec![row("a", "turn-1", "pending", None)])));
    assert!(state.rows.is_empty());
}

#[test]
fn a_failed_read_keeps_the_waiting_request_and_shows_the_reason() {
    let mut state = open(vec![row("a", "turn-1", "pending", None)]);
    let (session, ticket) = state.next_read().expect("read");
    assert!(state.accept(&session, ticket, Err(READ_FAILURE.to_string())));
    let dock = state.dock(None, &no_providers());
    assert_eq!(dock.cards.len(), 1);
    assert_eq!(dock.read_error.as_deref(), Some(READ_FAILURE));
    list(&mut state, Vec::new());
    assert_eq!(
        state.dock(None, &no_providers()),
        ToolApprovalDock::default()
    );
}

#[test]
fn how_a_request_ended_is_told_apart() {
    for (status, reason, text) in [
        ("consumed", None, "다른 곳에서 먼저 승인했어요"),
        ("approved", None, "다른 곳에서 먼저 승인했어요"),
        ("denied", None, "다른 곳에서 먼저 거절했어요"),
        ("expired", Some("expired"), "답이 없어 자동으로 거절됐어요"),
        ("expired", Some("estop_active"), "긴급 정지로 거절됐어요"),
        ("expired", Some("turn_cancelled"), "작업이 멈춰 거절됐어요"),
        (
            "expired",
            Some("server_restarted"),
            "서버가 다시 시작돼 거절됐어요",
        ),
        (
            "expired",
            Some("something_new"),
            "자동으로 거절됐어요 (something_new)",
        ),
        ("parked", None, "처리 상태를 확인하지 못했어요"),
    ] {
        let mut state = open(vec![row("a", "turn-1", "pending", None)]);
        list(&mut state, vec![row("a", "turn-1", status, reason)]);
        assert_eq!(result_texts(&state), [text], "{status} {reason:?}");
        assert!(state.dock(None, &no_providers()).cards.is_empty());
    }
}

#[test]
fn an_answer_given_here_stays_mine_after_the_conversation_is_reopened() {
    let mut state = open(vec![row("a", "turn-1", "pending", None)]);
    state
        .sending
        .insert("a".to_string(), ToolApprovalDecision::Approve);
    let card = state.dock(None, &no_providers()).cards.remove(0);
    assert!(!card.can_approve && !card.can_deny);
    list(&mut state, vec![row("a", "turn-1", "consumed", None)]);
    assert_eq!(result_texts(&state), ["승인했어요"]);
    state.settle("a", Ok(row("a", "turn-1", "approved", None)));
    assert!(state.follow(Some("sess-2"), 1));
    assert!(state.follow(Some("sess-1"), 1));
    list(&mut state, vec![row("a", "turn-1", "consumed", None)]);
    assert_eq!(result_texts(&state), ["승인했어요"]);
}

#[test]
fn results_leave_when_a_newer_turn_starts() {
    let mut state = open(vec![row("a", "turn-1", "pending", None)]);
    list(&mut state, vec![row("a", "turn-1", "denied", None)]);
    state.turn_moved("sess-2", "turn-9");
    assert_eq!(result_texts(&state).len(), 1);
    state.turn_moved("sess-1", "turn-1");
    assert_eq!(result_texts(&state).len(), 1);
    state.turn_moved("sess-1", "turn-2");
    assert!(result_texts(&state).is_empty());
    list(
        &mut state,
        vec![
            row("a", "turn-1", "denied", None),
            row("bb", "turn-2", "pending", None),
        ],
    );
    let dock = state.dock(None, &no_providers());
    assert_eq!(dock.cards.len(), 1);
    assert!(dock.results.is_empty());
}

#[test]
fn a_refused_answer_says_why_and_a_view_only_device_stops_asking() {
    let refused = |status: u16, code: &str| {
        AnswerFailure::from_error(&DeskError::HttpStatus {
            status,
            message: json!({ "error": { "code": code, "message": "server text" } }).to_string(),
        })
    };
    assert_eq!(
        refused(403, "tool_approval_actor_forbidden"),
        AnswerFailure::ViewOnly
    );
    let AnswerFailure::NotSaved(risk) = refused(403, "mobile_tool_risk_blocked") else {
        panic!("a risk limit is not a view-only device");
    };
    assert!(risk.contains("위험도가 높은 요청"));
    let AnswerFailure::NotSaved(other) = refused(500, "db_locked") else {
        panic!("a server failure is not a view-only device");
    };
    assert!(other.contains("db_locked") && !other.contains("server text"));

    let mut state = open(vec![row("a", "turn-1", "pending", None)]);
    state.settle("a", Err(AnswerFailure::NotSaved(other.clone())));
    let card = state.dock(None, &no_providers()).cards.remove(0);
    assert_eq!(card.notice, Some(other));
    assert!(card.can_approve);
    state.settle("a", Err(AnswerFailure::ViewOnly));
    assert!(state.view_only);
    assert!(state.follow(Some("sess-2"), 1) && state.view_only);
    assert!(state.follow(Some("sess-2"), 2) && !state.view_only);
}

#[test]
fn long_input_says_how_much_is_hidden() {
    let mut long = row("a", "turn-1", "pending", None);
    long.tool_input = json!({ "content": "가".repeat(INPUT_TEXT_LIMIT + 5) });
    let texts = input_texts(&long);
    assert_eq!(texts[0].text.chars().count(), INPUT_TEXT_LIMIT);
    assert!(
        texts[0]
            .cut
            .as_deref()
            .is_some_and(|cut| cut.contains("20005"))
    );
    assert_eq!(span_label(120), "2분");
    assert_eq!(span_label(95), "1분 35초");
    assert_eq!(span_label(2), "2초");
}
