use crate::migrate::DeskDb;
use crate::session_tool_approvals::*;
use af_desk_db_core::DbError;
use rusqlite::params;
use serde_json::json;

fn test_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open memory db")
}

#[test]
fn action_hash_is_canonical_across_json_key_order_and_sensitive_to_tampering() {
    let a = compute_tool_action_hash(
        "s1",
        "t1",
        "claude",
        "req-1",
        "Edit",
        &json!({"path": "a.rs", "content": "hi", "nested": {"b": 2, "a": 1}}),
    );
    let b = compute_tool_action_hash(
        "s1",
        "t1",
        "claude",
        "req-1",
        "Edit",
        &json!({"nested": {"a": 1, "b": 2}, "content": "hi", "path": "a.rs"}),
    );
    let tampered = compute_tool_action_hash(
        "s1",
        "t1",
        "claude",
        "req-1",
        "Edit",
        &json!({"path": "b.rs", "content": "hi", "nested": {"a": 1, "b": 2}}),
    );
    assert_eq!(a.len(), 64);
    assert_eq!(a, b);
    assert_ne!(a, tampered);
}

#[test]
fn single_use_cas_blocks_tamper_replay_and_expiry() {
    let db = test_db();
    let input = json!({"file_path": "/ws/src/main.rs"});
    let hash = compute_tool_action_hash("s1", "t1", "claude", "req-1", "Edit", &input);
    let created = db
        .create_session_tool_approval(&CreateSessionToolApprovalInput {
            approval_id: "appr-1",
            session_id: "s1",
            turn_id: "t1",
            provider: "claude",
            request_id: "req-1",
            tool_name: "Edit",
            tool_input: &input,
            risk_level: ToolApprovalRiskLevel::Medium,
            security_warning: None,
            action_hash: &hash,
            created_at: "2026-12-07T10:00:00Z",
            expires_at: "2026-12-07T10:02:00Z",
        })
        .expect("create");
    assert_eq!(created.status, TOOL_APPROVAL_STATUS_PENDING);
    assert!(created.mobile_approvable);

    let wrong_hash = "0".repeat(64);
    assert!(matches!(
        db.decide_session_tool_approval(&DecideSessionToolApprovalInput {
            approval_id: "appr-1",
            expected_session_id: Some("s1"),
            action_hash: &wrong_hash,
            decision: TOOL_APPROVAL_DECISION_APPROVE,
            decision_reason: None,
            decided_by: "desktop_owner:local-human",
            now_rfc3339: "2026-12-07T10:00:30Z",
        }),
        Err(DbError::Conflict {
            code: "approval_action_hash_mismatch",
            ..
        })
    ));

    let approved = db
        .decide_session_tool_approval(&DecideSessionToolApprovalInput {
            approval_id: "appr-1",
            expected_session_id: Some("s1"),
            action_hash: &hash,
            decision: TOOL_APPROVAL_DECISION_APPROVE,
            decision_reason: Some("looks safe"),
            decided_by: "mobile:standard",
            now_rfc3339: "2026-12-07T10:00:31Z",
        })
        .expect("approve");
    assert_eq!(approved.status, TOOL_APPROVAL_STATUS_APPROVED);

    assert!(matches!(
        db.decide_session_tool_approval(&DecideSessionToolApprovalInput {
            approval_id: "appr-1",
            expected_session_id: Some("s1"),
            action_hash: &hash,
            decision: TOOL_APPROVAL_DECISION_DENY,
            decision_reason: None,
            decided_by: "desktop_owner:local-human",
            now_rfc3339: "2026-12-07T10:00:32Z",
        }),
        Err(DbError::Conflict {
            code: "approval_already_decided",
            ..
        })
    ));

    let mismatched_consume = db
        .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
            approval_id: "appr-1",
            session_id: "s1",
            turn_id: "t1",
            provider: "claude",
            request_id: "req-2",
            action_hash: &hash,
            now_rfc3339: "2026-12-07T10:00:33Z",
        })
        .expect("consume mismatch");
    assert!(!mismatched_consume);

    let first_consume = db
        .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
            approval_id: "appr-1",
            session_id: "s1",
            turn_id: "t1",
            provider: "claude",
            request_id: "req-1",
            action_hash: &hash,
            now_rfc3339: "2026-12-07T10:00:34Z",
        })
        .expect("first consume");
    assert!(first_consume);

    let replay_consume = db
        .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
            approval_id: "appr-1",
            session_id: "s1",
            turn_id: "t1",
            provider: "claude",
            request_id: "req-1",
            action_hash: &hash,
            now_rfc3339: "2026-12-07T10:00:35Z",
        })
        .expect("replay consume");
    assert!(!replay_consume);

    let hash2 = compute_tool_action_hash("s1", "t1", "agy", "req-2", "Bash", &json!({}));
    db.create_session_tool_approval(&CreateSessionToolApprovalInput {
        approval_id: "appr-2",
        session_id: "s1",
        turn_id: "t1",
        provider: "agy",
        request_id: "req-2",
        tool_name: "Bash",
        tool_input: &json!({}),
        risk_level: ToolApprovalRiskLevel::High,
        security_warning: None,
        action_hash: &hash2,
        created_at: "2026-12-07T10:00:00Z",
        expires_at: "2026-12-07T10:01:00Z",
    })
    .expect("create 2");
    assert!(matches!(
        db.decide_session_tool_approval(&DecideSessionToolApprovalInput {
            approval_id: "appr-2",
            expected_session_id: Some("s1"),
            action_hash: &hash2,
            decision: TOOL_APPROVAL_DECISION_APPROVE,
            decision_reason: None,
            decided_by: "desktop_owner:local-human",
            now_rfc3339: "2026-12-07T10:01:05Z",
        }),
        Err(DbError::Conflict {
            code: "approval_expired",
            ..
        })
    ));
}

#[test]
fn create_unless_estopped_blocks_non_af_and_allows_af_bound_atomically() {
    let db = test_db();
    let (non_af_sess, _) = db
        .create_session(
            &json!({
                "role": "agent",
                "provider": "claude",
                "title": "Desk Session",
                "cwd": "/tmp"
            }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create non-af session");
    let (af_sess, _) = db
        .create_session(
            &json!({
                "role": "worker",
                "provider": "claude",
                "title": "AF Session",
                "cwd": "/tmp"
            }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create af session");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET af_run = 'run-af-1' WHERE id = ?1",
            params![af_sess.id],
        )?;
        Ok(())
    })
    .expect("mark af session");

    db.set_estop_with_expired_approvals(true)
        .expect("enable estop");
    let epoch = db.get_estop_epoch().expect("estop epoch");

    let non_af_hash = compute_tool_action_hash(
        &non_af_sess.id,
        "t1",
        "claude",
        "req-e1",
        "Bash",
        &json!({}),
    );
    let blocked =
        db.create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
            approval_id: "appr-blocked",
            session_id: &non_af_sess.id,
            turn_id: "t1",
            provider: "claude",
            request_id: "req-e1",
            tool_name: "Bash",
            tool_input: &json!({}),
            risk_level: ToolApprovalRiskLevel::High,
            security_warning: None,
            action_hash: &non_af_hash,
            created_at: "2026-12-07T10:00:00Z",
            expires_at: "2026-12-07T10:05:00Z",
        });
    assert!(matches!(
        blocked,
        Err(DbError::Forbidden {
            code: "estop_active",
            ..
        })
    ));
    assert!(
        db.list_session_tool_approvals(
            Some(&non_af_sess.id),
            Some("pending"),
            "2026-12-07T10:00:01Z"
        )
        .expect("list non-af")
        .is_empty()
    );

    let af_hash =
        compute_tool_action_hash(&af_sess.id, "t1", "claude", "req-e2", "Bash", &json!({}));
    let (rec, rec_epoch) = db
        .create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
            approval_id: "appr-af-ok",
            session_id: &af_sess.id,
            turn_id: "t1",
            provider: "claude",
            request_id: "req-e2",
            tool_name: "Bash",
            tool_input: &json!({}),
            risk_level: ToolApprovalRiskLevel::High,
            security_warning: None,
            action_hash: &af_hash,
            created_at: "2026-12-07T10:00:00Z",
            expires_at: "2026-12-07T10:05:00Z",
        })
        .expect("af-bound session allowed under estop");
    assert_eq!(rec.approval_id, "appr-af-ok");
    assert_eq!(rec.status, TOOL_APPROVAL_STATUS_PENDING);
    assert_eq!(rec_epoch, epoch);
}
