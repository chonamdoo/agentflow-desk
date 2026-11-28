#![forbid(unsafe_code)]

use std::path::PathBuf;

use af_desk_db::write_bots::ConsumeBotApprovalInput;
use af_desk_db::{DbError, DeskDb};
use serde_json::json;

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

#[test]
fn writes_sessions_inbox_conflicts_factory_and_enforces_bot_security_guards() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");

    let (session, seq1) = db
        .create_session(&json!({
            "role": "orchestrator",
            "title": "Main Orchestrator",
            "cwd": "/tmp/ws"
        }))
        .expect("create session");
    assert!(seq1 >= 1);

    let (updated, _) = db
        .update_session(
            &session.id,
            &json!({ "title": "Renamed", "planMode": true }),
        )
        .expect("update session");
    assert_eq!(updated.title.as_deref(), Some("Renamed"));
    assert!(updated.plan_mode);

    let (_, queue) = db
        .enqueue_session_message(&session.id, &json!({ "text": "hello" }), Some("human"))
        .expect("enqueue");
    assert_eq!(queue.len(), 1);
    let qid = queue[0].id.clone();
    let queue_after_edit = db
        .update_queued_message(&session.id, &qid, &json!({ "text": "edited" }))
        .expect("edit queue");
    assert_eq!(queue_after_edit[0].input["text"], "edited");
    let (popped, remaining) = db
        .delete_or_send_queued_message(&session.id, &qid, true)
        .expect("send now");
    assert!(popped.is_some());
    assert!(remaining.is_empty());

    let (_, _) = db.set_session_archived(&session.id, true).expect("archive");
    let archived_err = db
        .append_session_turn_message(&session.id, "steer", &json!({ "text": "late" }))
        .expect_err("archived role session must fail");
    assert!(matches!(
        archived_err,
        DbError::Conflict {
            code: "role_session_archived",
            ..
        }
    ));

    let bot = db
        .create_bot(&json!({
            "slug": "ops-bot",
            "displayName": "Ops Bot",
            "kind": "specialist",
            "role": "ops"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    let run = db
        .create_bot_run(&bot_id, &json!({ "domain": "custom" }))
        .expect("create run");
    let run_id = run["runId"].as_str().expect("runId").to_string();
    let step_id = run["stepId"].as_str().expect("stepId").to_string();

    let email_err = db
        .create_bot_approval(&bot_id, &run_id, &step_id, "send", Some("email"))
        .expect_err("email channel approval must be forbidden");
    assert!(matches!(
        email_err,
        DbError::Forbidden {
            code: "email_approval_channel_forbidden",
            ..
        }
    ));

    let approval = db
        .create_bot_approval(
            &bot_id,
            &run_id,
            &step_id,
            "write_external",
            Some("desktop"),
        )
        .expect("create approval");
    let approval_id = approval["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let approval_sha = approval["payloadSha256"]
        .as_str()
        .expect("payloadSha256")
        .to_string();
    let approval_epoch = approval["policyEpoch"].as_i64().expect("policyEpoch");

    let mismatch_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some("wrong-step"),
            expected_payload_sha256: None,
            expected_policy_epoch: None,
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("step mismatch must conflict");
    assert!(matches!(mismatch_err, DbError::Conflict { .. }));

    let bad_sha_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some("wrong-sha"),
            expected_policy_epoch: Some(approval_epoch),
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("payload sha mismatch must conflict");
    assert!(matches!(bad_sha_err, DbError::Conflict { .. }));

    let bad_epoch_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some(&approval_sha),
            expected_policy_epoch: Some(approval_epoch + 99),
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("policy epoch mismatch must conflict");
    assert!(matches!(bad_epoch_err, DbError::Conflict { .. }));

    let email_consume_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some(&approval_sha),
            expected_policy_epoch: Some(approval_epoch),
            channel: Some("email"),
            actor: "owner",
        })
        .expect_err("email channel must be forbidden on execute");
    assert!(matches!(
        email_consume_err,
        DbError::Forbidden {
            code: "email_approval_channel_forbidden",
            ..
        }
    ));

    let consumed = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some(&approval_sha),
            expected_policy_epoch: Some(approval_epoch),
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect("first CAS consume succeeds");
    assert_eq!(consumed["status"], "consumed");

    let double_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: None,
            expected_policy_epoch: None,
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("second CAS consume must conflict");
    assert!(matches!(double_err, DbError::Conflict { .. }));

    let turn1 = db
        .upsert_bot_chat_turn(
            &bot_id,
            &json!({
                "conversationId": "conv-dup",
                "clientMessageId": "cm-1",
                "content": "original text"
            }),
        )
        .expect("first chat turn");
    assert_eq!(turn1["duplicate"], false);
    let turn_dup = db
        .upsert_bot_chat_turn(
            &bot_id,
            &json!({
                "conversationId": "conv-dup",
                "clientMessageId": "cm-1",
                "content": "tampered text"
            }),
        )
        .expect("duplicate chat turn");
    assert_eq!(turn_dup["duplicate"], true);
    assert_eq!(turn_dup["userMessage"]["content"], "original text");
    assert_eq!(
        turn_dup["assistantMessage"]["content"],
        turn1["assistantMessage"]["content"]
    );

    db.set_estop(true).expect("enable estop");
    let estop_err = db
        .create_bot_run(&bot_id, &json!({ "domain": "custom" }))
        .expect_err("estopped bot run must fail");
    assert!(matches!(
        estop_err,
        DbError::Forbidden {
            code: "estop_active",
            ..
        }
    ));
    db.set_estop(false).expect("disable estop");

    let loop_res = db
        .upsert_factory_loop_state("proj-1", "running", &json!({ "concurrency": 2 }))
        .expect("upsert factory loop");
    assert_eq!(loop_res["state"], "running");

    db.with_conn(|conn| {
        let fk_rows: usize = conn
            .prepare("PRAGMA foreign_key_check")?
            .query_map([], |_| Ok(()))?
            .count();
        assert_eq!(fk_rows, 0);
        Ok(())
    })
    .expect("foreign_key_check");
}
