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
            "resolved",
            json!({ "kind": "approval", "decision": "deny" }),
            "거절됨",
        ),
        (
            "resolved",
            json!({ "approved": false, "decision": "changes_requested" }),
            "거절됨",
        ),
        (
            "resolved",
            json!({ "kind": "expired", "reason": "turn_cancelled" }),
            "시간 지남",
        ),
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
