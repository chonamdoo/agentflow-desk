use serde_json::json;

use super::*;

const SID: &str = "session-1";

fn online() -> ToolApprovalGate {
    ToolApprovalGate {
        connected: true,
        ..ToolApprovalGate::default()
    }
}

fn record(id: &str, status: &str) -> SessionToolApproval {
    let row = json!({
        "approvalId": id,
        "sessionId": SID,
        "turnId": "turn-1",
        "provider": "never-seen-local",
        "requestId": format!("req-{id}"),
        "toolName": "local_tool",
        "toolInput": { "command": "make check", "timeout": 5 },
        "riskLevel": "medium",
        "mobileApprovable": true,
        "actionHash": "a".repeat(64),
        "status": status,
        "createdAt": "2026-12-23T10:00:00+00:00",
        "expiresAt": "2026-12-23T10:02:00+00:00",
        "executionCwd": "/work"
    });
    serde_json::from_value(row).expect("server record")
}

fn item(id: &str) -> String {
    item_id_of(id)
}

fn opened(records: Vec<SessionToolApproval>) -> ToolApprovals {
    let mut approvals = ToolApprovals::default();
    let load = approvals.sync(Some(SID), 1, online()).expect("first load");
    assert!(approvals.loaded(&load, Ok(records)).is_empty());
    approvals
}

fn only_card(approvals: &ToolApprovals) -> ToolApprovalCard {
    let mut cards = approvals.cards();
    assert_eq!(cards.len(), 1);
    cards.remove(0)
}

#[test]
fn a_pending_request_is_a_card_that_can_be_answered_once() {
    let mut approvals = opened(vec![record("b", "denied"), record("a", "pending")]);
    let card = only_card(&approvals);
    assert!(card.enabled);
    assert_eq!(card.item.title, "local_tool · 위험도 보통");
    assert_eq!(card.item.body, "$ make check\ntimeout: 5\n실행 폴더: /work");
    assert!(approvals.begin(&item("a")).is_some());
    assert!(approvals.begin(&item("a")).is_none());
    assert!(!only_card(&approvals).enabled);
    let (told, load) = approvals.decided(&record("a", "pending"), Ok(record("a", "approved")));
    assert_eq!(
        told.expect("told").decision,
        FoldedApprovalDecision::Approved
    );
    assert!(load.is_some());
    assert!(approvals.cards().is_empty());
}

#[test]
fn every_block_keeps_the_answer_from_leaving() {
    let blocks = [
        (ToolApprovalGate::default(), OFFLINE),
        (
            ToolApprovalGate {
                signed_out: true,
                ..online()
            },
            SIGNED_OUT,
        ),
        (
            ToolApprovalGate {
                read_only: true,
                ..online()
            },
            READ_ONLY,
        ),
        (
            ToolApprovalGate {
                archived: true,
                ..online()
            },
            READ_ONLY,
        ),
        (
            ToolApprovalGate {
                full_stop: true,
                ..online()
            },
            FULL_STOP,
        ),
        (
            ToolApprovalGate {
                host_hold: true,
                ..online()
            },
            HOST_HOLD,
        ),
    ];
    for (gate, reason) in blocks {
        let mut approvals = opened(vec![record("a", "pending")]);
        assert!(approvals.sync(Some(SID), 1, gate).is_none());
        let card = only_card(&approvals);
        assert!(!card.enabled, "{reason}");
        assert_eq!(card.notice, Some(reason));
        assert!(approvals.begin(&item("a")).is_none(), "{reason}");
    }
}

#[test]
fn reconnecting_reads_again_before_the_buttons_come_back() {
    let mut approvals = opened(vec![record("a", "pending")]);
    approvals.sync(Some(SID), 1, ToolApprovalGate::default());
    let load = approvals.sync(Some(SID), 1, online()).expect("read again");
    assert_eq!(only_card(&approvals).notice, Some(CHECKING));
    assert!(approvals.begin(&item("a")).is_none());
    approvals.loaded(&load, Ok(vec![record("a", "pending")]));
    assert!(only_card(&approvals).enabled);
}

#[test]
fn a_list_read_before_the_connection_dropped_is_ignored() {
    let mut approvals = ToolApprovals::default();
    let early = approvals.sync(Some(SID), 1, online()).expect("first load");
    approvals.sync(Some(SID), 1, ToolApprovalGate::default());
    let late = approvals.sync(Some(SID), 1, online()).expect("read again");
    approvals.loaded(&early, Ok(vec![record("old", "pending")]));
    assert!(approvals.cards().is_empty());
    approvals.loaded(&late, Ok(vec![record("new", "pending")]));
    assert_eq!(only_card(&approvals).item.id, item("new"));
}

#[test]
fn another_conversation_never_shows_these_requests() {
    let mut approvals = opened(vec![record("a", "pending")]);
    assert!(approvals.shows(Some(SID)));
    assert!(!approvals.shows(Some("session-2")));
    assert!(approvals.sync(Some("session-2"), 1, online()).is_some());
    assert!(approvals.cards().is_empty());
    assert!(approvals.reload_for(SID).is_none());
}

#[test]
fn a_request_that_ended_without_us_says_why() {
    let cases = [
        ("approved", None, "다른 기기에서 처리"),
        ("denied", None, "다른 기기에서 처리"),
        ("expired", Some("expired"), "승인 시간 지남"),
        ("expired", Some("turn_cancelled"), "대화 멈춤"),
        ("expired", Some("estop_active"), "전체 정지"),
    ];
    for (status, reason, wanted) in cases {
        let mut approvals = opened(vec![record("a", "pending")]);
        let load = approvals.reload_for(SID).expect("reload");
        let mut ended = record("a", status);
        ended.decision_reason = reason.map(str::to_string);
        let told = approvals.loaded(&load, Ok(vec![ended]));
        assert_eq!(told.len(), 1);
        let line = format!("{} {}", told[0].title, told[0].person_outcome_text());
        assert!(line.contains(wanted), "{line}");
    }
}

#[test]
fn an_answer_with_no_reply_is_checked_and_never_repeated() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a")).expect("sent");
    let (told, load) = approvals.decided(&sent, Err(ToolApprovalFailure::Unreachable));
    assert!(told.is_none());
    assert!(approvals.begin(&item("a")).is_none());
    let told = approvals.loaded(&load.expect("check"), Ok(vec![record("a", "approved")]));
    assert_eq!(told[0].decision, FoldedApprovalDecision::Approved);
    assert!(!told[0].title.contains("다른 기기"));
}

#[test]
fn the_list_arriving_before_our_reply_does_not_blame_another_device() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a")).expect("sent");
    let load = approvals.reload_for(SID).expect("event");
    assert!(
        approvals
            .loaded(&load, Ok(vec![record("a", "approved")]))
            .is_empty()
    );
    assert_eq!(only_card(&approvals).notice, Some(SENDING));
    let (told, _) = approvals.decided(&sent, Ok(record("a", "approved")));
    assert!(!told.expect("told").title.contains("다른 기기"));
}

#[test]
fn a_refused_device_is_locked_until_it_connects_again() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a")).expect("sent");
    let (_, load) = approvals.decided(&sent, Err(ToolApprovalFailure::ReadOnly));
    approvals.loaded(&load.expect("reload"), Ok(vec![record("a", "pending")]));
    assert_eq!(only_card(&approvals).notice, Some(READ_ONLY));
    assert!(approvals.begin(&item("a")).is_none());
    let load = approvals.sync(Some(SID), 2, online()).expect("new server");
    approvals.loaded(&load, Ok(vec![record("a", "pending")]));
    assert!(only_card(&approvals).enabled);
}

#[test]
fn a_failed_read_is_told_and_tried_again() {
    let mut approvals = ToolApprovals::default();
    let load = approvals.sync(Some(SID), 1, online()).expect("load");
    approvals.loaded(&load, Err(ToolApprovalFailure::Unreachable));
    assert_eq!(approvals.load_notice(), Some(LOAD_FAILED));
    assert!(approvals.shows(Some(SID)));
    let load = approvals.retry_failed_load().expect("retry");
    approvals.loaded(&load, Ok(Vec::new()));
    assert_eq!(approvals.load_notice(), None);
    assert!(approvals.retry_failed_load().is_none());
}

#[test]
fn server_refusals_are_told_apart() {
    let refusal = |status: u16, code: &str, message: &str| {
        ToolApprovalFailure::from(&DeskError::HttpStatus {
            status,
            message: json!({ "error": { "code": code, "message": message } }).to_string(),
        })
    };
    let device = "This endpoint is not permitted for this mobile session.";
    assert_eq!(
        refusal(403, "forbidden", device),
        ToolApprovalFailure::ReadOnly
    );
    assert_eq!(
        refusal(403, "tool_approval_actor_forbidden", ""),
        ToolApprovalFailure::ReadOnly
    );
    assert_eq!(
        refusal(403, "mobile_tool_risk_blocked", ""),
        ToolApprovalFailure::MobileRisk
    );
    assert_eq!(
        refusal(403, "estop_active", ""),
        ToolApprovalFailure::FullStop
    );
    assert_eq!(
        refusal(409, "approval_expired", ""),
        ToolApprovalFailure::Settled
    );
    assert_eq!(
        refusal(404, "tool_approval_not_found", ""),
        ToolApprovalFailure::Settled
    );
    assert_eq!(
        refusal(404, "not_found", ""),
        ToolApprovalFailure::Unsupported
    );
    assert_eq!(
        refusal(401, "unauthorized", ""),
        ToolApprovalFailure::SignedOut
    );
    assert_eq!(refusal(503, "busy", ""), ToolApprovalFailure::Unreachable);
}

#[test]
fn a_long_request_says_how_much_is_hidden() {
    let mut long = record("a", "pending");
    long.tool_input = json!({ "content": "가".repeat(BODY_CHAR_LIMIT), "command": "make" });
    let body = body_of(&long);
    assert!(body.starts_with("$ make\n"));
    assert!(body.contains("… 가려진 "));
}
