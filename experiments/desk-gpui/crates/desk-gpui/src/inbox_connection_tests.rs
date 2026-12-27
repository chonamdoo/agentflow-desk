use serde_json::json;

use super::*;

fn record(id: &str, status: &str, resolution: Value) -> InboxItem {
    serde_json::from_value(json!({
        "id": id,
        "kind": "approval",
        "status": status,
        "title": "요청",
        "itemId": format!("card-{id}"),
        "resolution": resolution,
        "createdAt": "2026-12-23T10:00:00+00:00",
        "updatedAt": "2026-12-23T10:00:00+00:00"
    }))
    .expect("server record")
}

fn lost() -> InboxConnection {
    let mut connection = InboxConnection::default();
    assert_eq!(connection.sync(true, 1), None);
    assert!(connection.is_live());
    assert_eq!(connection.sync(false, 1), None);
    connection
}

#[test]
fn starting_without_a_server_is_not_a_lost_connection() {
    let mut connection = InboxConnection::default();
    assert_eq!(connection.sync(false, 0), None);
    assert!(connection.is_live());
    assert_eq!(connection.notice(), None);
}

#[test]
fn reconnecting_stays_blocked_until_the_list_is_read_again() {
    let mut connection = lost();
    assert_eq!(connection.notice(), Some(LOST));
    assert!(connection.can_recheck());
    let round = connection.sync(true, 1);
    assert_eq!(round, Some(1));
    assert!(!connection.is_live());
    assert_eq!(connection.notice(), Some(CHECKING));
    assert!(!connection.can_recheck());
    assert_eq!(connection.sync(true, 1), None);
}

#[test]
fn losing_the_connection_again_drops_the_running_check() {
    let mut connection = lost();
    assert_eq!(connection.sync(true, 1), Some(1));
    assert_eq!(connection.sync(false, 1), None);
    assert_eq!(connection.notice(), Some(LOST));
    assert_eq!(connection.sync(true, 1), Some(2));
}

#[test]
fn a_new_server_restarts_a_check_that_was_running() {
    let mut connection = lost();
    assert_eq!(connection.sync(true, 1), Some(1));
    assert_eq!(connection.sync(true, 2), Some(2));
    connection.phase = Phase::CheckFailed;
    assert!(connection.can_recheck());
    assert_eq!(connection.sync(true, 2), None);
    assert_eq!(connection.sync(true, 3), Some(3));
}

#[test]
fn how_a_request_ended_is_told_apart() {
    let cases = [
        ("resolved", json!({ "approved": true }), "승인됨"),
        ("resolved", json!({ "approved": false }), "거절됨"),
        (
            "resolved",
            json!({ "kind": "approval", "decision": "allow_once" }),
            "승인됨",
        ),
        (
            "dismissed",
            json!({ "kind": "approval", "decision": "deny", "decidedBy": "owner" }),
            "거절됨",
        ),
        ("dismissed", json!({ "decision": "decline" }), "거절됨"),
        ("dismissed", json!({ "kind": "cancel" }), "취소됨"),
        (
            "resolved",
            json!({ "approved": false, "decision": "changes_requested" }),
            "거절됨",
        ),
        (
            "dismissed",
            json!({ "kind": "expired", "reason": "turn_cancelled" }),
            "실행이 멈춰 닫힘",
        ),
        ("dismissed", json!({ "kind": "expired" }), "시간 지남"),
        (
            "resolved",
            json!({ "kind": "answer", "answers": {} }),
            "답변함",
        ),
        ("resolved", Value::Null, "처리됨"),
        ("dismissed", Value::Null, "숨김"),
    ];
    for (status, resolution, wanted) in cases {
        let records = [record("one", status, resolution)];
        assert_eq!(outcome("one", &records), wanted);
        assert_eq!(outcome("card-one", &records), wanted);
        assert_eq!(outcome("two", &records), "목록에서 사라짐");
    }
}

#[test]
fn how_a_bot_request_ended_is_told_apart() {
    let states: Vec<BotApprovalState> = serde_json::from_value(json!([
        { "approvalId": "yes", "status": "approved" },
        { "approvalId": "sent", "status": "consumed" },
        { "approvalId": "no", "status": "denied" },
        { "approvalId": "void", "status": "void" },
        { "approvalId": "late", "status": "pending" }
    ]))
    .expect("server states");
    for (key, wanted) in [
        ("yes", "승인됨"),
        ("sent", "승인됨"),
        ("no", "거절됨"),
        ("void", "취소됨"),
        ("late", "시간 지남"),
        ("needs_you:run-1", "목록에서 사라짐"),
    ] {
        assert_eq!(bot_outcome(key, &states), wanted, "{key}");
    }
}

fn before(key: &str, bot: bool) -> Waiting {
    Waiting {
        key: key.to_string(),
        title: key.to_string(),
        bot,
    }
}

#[test]
fn an_unread_bot_list_only_holds_back_the_bot_requests() {
    let mut connection = lost();
    connection.waiting = vec![before("request", false), before("bot", true)];
    let round = connection.sync(true, 1).expect("check");
    assert!(connection.awaits(round));
    assert_eq!(connection.take_checked(false), [before("request", false)]);
    assert!(connection.is_live());
    assert!(connection.bots_need_check());
    assert!(!connection.awaits(round + 1));
    let again = connection.check_again().expect("only the bot list");
    assert!(connection.is_live() && connection.awaits(again));
    assert_eq!(connection.take_checked(true), [before("bot", true)]);
    assert!(!connection.bots_need_check());
    assert_eq!(connection.check_again(), None);
}

#[test]
fn another_server_does_not_end_the_requests_of_the_first() {
    let mut connection = InboxConnection::default();
    connection.see_server(Some(Arc::from("first")));
    connection.waiting = vec![before("request", false)];
    connection.see_server(None);
    connection.see_server(Some(Arc::from("first")));
    assert_eq!(connection.waiting.len(), 1);
    connection.see_server(Some(Arc::from("second")));
    assert!(connection.waiting.is_empty());
}

#[test]
fn a_long_list_of_ended_requests_is_cut_short() {
    let ended: Vec<String> = (1..=5).map(|n| format!("‘{n}’ 승인됨")).collect();
    assert_eq!(tell(&[]), None);
    assert_eq!(
        tell(&ended[..1]).as_deref(),
        Some("연결이 끊긴 동안 끝난 요청: ‘1’ 승인됨")
    );
    assert_eq!(
        tell(&ended).as_deref(),
        Some("연결이 끊긴 동안 끝난 요청: ‘1’ 승인됨, ‘2’ 승인됨, ‘3’ 승인됨 외 2건")
    );
}

fn tool_approval(id: &str) -> SessionToolApprovalRecord {
    serde_json::from_value(json!({
        "approvalId": id,
        "sessionId": "session-1",
        "turnId": "turn-1",
        "provider": "never-seen-local",
        "requestId": format!("req-{id}"),
        "toolName": "local_tool",
        "toolInput": {},
        "riskLevel": "medium",
        "mobileApprovable": true,
        "actionHash": "a".repeat(64),
        "status": "pending",
        "createdAt": "2026-12-23T10:00:00+00:00",
        "expiresAt": "2026-12-23T10:02:00+00:00"
    }))
    .expect("tool approval record")
}

#[test]
fn stale_recheck_does_not_overwrite_newer_tool_approvals() {
    let mut connection = InboxConnection::default();
    assert!(!connection.tools_need_check());

    assert!(connection.accept_recheck_tools(None, false).is_none());
    assert!(!connection.tools_need_check());

    assert!(
        connection
            .accept_recheck_tools(Some(vec![tool_approval("stale-id")]), false)
            .is_none()
    );
    assert!(!connection.tools_need_check());

    assert!(connection.accept_recheck_tools(None, true).is_none());
    assert!(connection.tools_need_check());

    let accepted = connection
        .accept_recheck_tools(Some(vec![tool_approval("latest-id")]), true)
        .expect("latest tools accepted");
    assert!(!connection.tools_need_check());
    assert_eq!(accepted[0].approval_id, "latest-id");
}
