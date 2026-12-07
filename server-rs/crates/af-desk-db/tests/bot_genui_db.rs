#![forbid(unsafe_code)]

use std::path::PathBuf;

use af_desk_db::DeskDb;
use af_desk_db::bot_genui::compute_genui_submission_sha256;
use rusqlite::params;
use serde_json::json;

fn unique_db_path(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "af-desk-bot-genui-{label}-{}-{nanos}.sqlite",
        std::process::id()
    ))
}

fn seed_bot(db: &DeskDb, bot_id: &str) {
    db.create_bot(&json!({
        "botId": bot_id,
        "slug": bot_id,
        "displayName": "GenUI Test Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create bot");
}

#[test]
fn bot_genui_persists_across_reopen_binds_sha_and_delivers_once() {
    let db_path = unique_db_path("persist");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&db_path, Some(&migrations)).expect("open db");
    seed_bot(&db, "bot-genui-1");

    let created = db
        .create_bot_genui_block(
            "bot-genui-1",
            &json!({
                "blockId": "blk-form-1",
                "kind": "form",
                "title": "Deploy Confirmation",
                "runId": "run-genui-1",
                "conversationId": "conv-genui-1",
                "fields": [
                    { "id": "target", "label": "Target", "required": true }
                ]
            }),
        )
        .expect("create genui block");
    assert_eq!(created["blockId"], "blk-form-1");
    assert_eq!(created["status"], "open");

    db.update_open_bot_genui_block_with("bot-genui-1", "blk-form-1", |val| {
        if let Some(obj) = val.as_object_mut() {
            obj.insert("subtitle".to_string(), json!("Updated before submit"));
            true
        } else {
            false
        }
    })
    .expect("update open genui block");
    drop(db);

    let reopened = DeskDb::open(&db_path, Some(&migrations)).expect("reopen db");
    let listed = reopened
        .list_bot_genui_blocks("bot-genui-1")
        .expect("list after reopen");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["subtitle"], "Updated before submit");
    assert_eq!(listed[0]["status"], "open");

    let submitted = reopened
        .submit_bot_genui_block(
            "bot-genui-1",
            "blk-form-1",
            &json!({ "target": "staging", "dryRun": true }),
            "owner-desktop",
        )
        .expect("submit genui block");
    let expected_sha = compute_genui_submission_sha256(
        "bot-genui-1",
        "blk-form-1",
        &submitted.run_id,
        &json!({ "dryRun": true, "target": "staging" }),
    )
    .expect("canonical hash");
    assert_eq!(submitted.payload_sha256, expected_sha);

    let dup_err = reopened
        .submit_bot_genui_block(
            "bot-genui-1",
            "blk-form-1",
            &json!({ "target": "prod" }),
            "owner",
        )
        .expect_err("duplicate submit must conflict");
    assert!(
        dup_err.to_string().contains("already submitted"),
        "{dup_err}"
    );

    reopened
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_approvals SET status = 'consumed', consumed_at = 1700000000000 WHERE approval_id = ?1",
                params![submitted.approval_id],
            )?;
            Ok(())
        })
        .expect("mark approval consumed");

    let delivery = reopened
        .consume_genui_submission_for_approval("bot-genui-1", &submitted.approval_id)
        .expect("consume delivery")
        .expect("delivery record");
    assert_eq!(delivery.block_id, "blk-form-1");
    assert_eq!(delivery.title, "Deploy Confirmation");
    assert_eq!(delivery.values["target"], "staging");

    let second = reopened
        .consume_genui_submission_for_approval("bot-genui-1", &submitted.approval_id)
        .expect("second consume returns None");
    assert!(second.is_none());

    let after_delivery = reopened
        .get_bot_genui_block("bot-genui-1", "blk-form-1")
        .expect("get after delivery")
        .expect("block present");
    assert_eq!(after_delivery["status"], "submitted");
    assert!(after_delivery["deliveredAt"].as_i64().is_some());

    let _ = std::fs::remove_file(&db_path);
}

#[test]
fn bot_genui_rejects_tampered_values_hash_and_supports_cancel() {
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");
    seed_bot(&db, "bot-genui-2");

    db.create_bot_genui_block(
        "bot-genui-2",
        &json!({
            "blockId": "blk-tamper",
            "kind": "form",
            "title": "Tamper Guard"
        }),
    )
    .expect("create blk-tamper");
    let sub_tamper = db
        .submit_bot_genui_block(
            "bot-genui-2",
            "blk-tamper",
            &json!({ "amount": "10" }),
            "owner",
        )
        .expect("submit blk-tamper");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_approvals SET status = 'approved' WHERE approval_id = ?1",
            params![sub_tamper.approval_id],
        )?;
        conn.execute(
            "UPDATE bot_genui_blocks SET submitted_values_json = ?1 WHERE block_id = 'blk-tamper'",
            params![r#"{"amount":"9999"}"#],
        )?;
        Ok(())
    })
    .expect("tamper values");

    let err = db
        .consume_genui_submission_for_approval("bot-genui-2", &sub_tamper.approval_id)
        .expect_err("tampered payload must fail closed");
    assert!(err.to_string().contains("mismatch"), "{err}");

    db.create_bot_genui_block(
        "bot-genui-2",
        &json!({
            "blockId": "blk-cancel",
            "kind": "form",
            "title": "Cancel Guard"
        }),
    )
    .expect("create blk-cancel");
    let sub_cancel = db
        .submit_bot_genui_block("bot-genui-2", "blk-cancel", &json!({ "ok": true }), "owner")
        .expect("submit blk-cancel");
    let cancelled = db
        .mark_genui_submission_cancelled_for_approval("", &sub_cancel.approval_id)
        .expect("cancel genui without explicit bot_id");
    assert!(cancelled);
    let cancelled_block = db
        .get_bot_genui_block("bot-genui-2", "blk-cancel")
        .expect("read cancelled")
        .expect("present");
    assert_eq!(cancelled_block["status"], "cancelled");
}
