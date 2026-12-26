use af_desk_db::migrate::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db_core::DbError;
use rusqlite::params;
use serde_json::json;

fn seed_requested_changes_review(db: &DeskDb) -> (String, String) {
    let (source, _) = db
        .create_session(
            &json!({
                "role": "agent",
                "provider": "codex",
                "purpose": "Source session",
                "cwd": "/tmp/c56-review-src"
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create source");
    let (review, _) = db
        .create_session(
            &json!({
                "role": "agent",
                "provider": "claude",
                "purpose": "Review round 1",
                "autonomy": "read_only",
                "cwd": "/tmp/c56-review-r1",
                "forkedFrom": {
                    "sessionId": source.id,
                    "kind": "review",
                    "reviewedSha": "1".repeat(40)
                }
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create review");
    let root_thread = review.root_thread_id.clone().expect("root thread");
    let turn1 = db
        .append_session_turn_message(
            &review.id,
            "messages",
            &json!({ "text": "Round 1 prompt" }),
            TurnOrigin::Host,
        )
        .expect("turn 1");
    let turn1_id = turn1["turnId"].as_str().expect("turn1 id").to_string();
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'completed', completed_at = '2026-01-01T00:01:00Z'
             WHERE session_id = ?1 AND id = ?2",
            params![review.id, turn1_id],
        )?;
        tx.execute(
            "INSERT INTO items (id, session_id, thread_id, turn_id, kind, status, position, data, created_at, updated_at)
             VALUES ('item-r1', ?1, ?2, ?3, 'assistant_message', 'completed', 2, ?4, '2026-01-01T00:01:00Z', '2026-01-01T00:01:00Z')",
            params![
                review.id,
                root_thread,
                turn1_id,
                json!({
                    "id": "item-r1",
                    "kind": "assistant_message",
                    "status": "completed",
                    "text": "BLOCKING: 1 | MAJOR: 0 | MINOR: 0\nVERDICT: REQUEST_CHANGES"
                })
                .to_string(),
            ],
        )?;
        tx.execute(
            "UPDATE sessions SET status = 'idle' WHERE id = ?1",
            [&review.id],
        )?;
        Ok(())
    })
    .expect("complete review turn 1");
    (source.id, review.id)
}

#[test]
fn prior_session_reviews_leaves_out_a_deleted_review_before_the_purge() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let (source_id, review_id) = seed_requested_changes_review(&db);
    assert_eq!(
        db.prior_session_reviews(&source_id)
            .expect("before delete")
            .len(),
        1
    );

    db.delete_session(&review_id, |_| None)
        .expect("delete review conversation");

    assert!(
        db.prior_session_reviews(&source_id)
            .expect("after delete")
            .is_empty()
    );
}

#[test]
fn c56_prior_session_reviews_keeps_completed_verdict_after_interrupted_followup() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let (source_id, review_id) = seed_requested_changes_review(&db);

    assert_eq!(
        db.prior_session_reviews(&source_id).expect("round 1").len(),
        1
    );

    let turn2 = db
        .append_session_turn_message(
            &review_id,
            "messages",
            &json!({ "text": "Follow-up question" }),
            TurnOrigin::Host,
        )
        .expect("turn 2");
    let turn2_id = turn2["turnId"].as_str().expect("turn2 id").to_string();
    let active_err = match db.prior_session_reviews(&source_id) {
        Err(err) => err,
        Ok(_) => panic!("running follow-up must block concurrent review"),
    };
    assert!(matches!(
        active_err,
        DbError::Conflict {
            code: "turn_running",
            ..
        }
    ));

    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'interrupted', completed_at = '2026-01-01T00:02:00Z'
             WHERE session_id = ?1 AND id = ?2",
            params![review_id, turn2_id],
        )?;
        tx.execute(
            "UPDATE sessions SET status = 'interrupted' WHERE id = ?1",
            [&review_id],
        )?;
        Ok(())
    })
    .expect("interrupt follow-up");

    let after_interrupt = db
        .prior_session_reviews(&source_id)
        .expect("completed verdict survives interrupted follow-up");
    assert_eq!(after_interrupt.len(), 1);
    assert!(after_interrupt[0].summary.contains("REQUEST_CHANGES"));

    let (aborted_only, _) = db
        .create_session(
            &json!({
                "role": "agent",
                "provider": "claude",
                "purpose": "Interrupted first turn review",
                "autonomy": "read_only",
                "cwd": "/tmp/c56-review-aborted",
                "forkedFrom": {
                    "sessionId": source_id,
                    "kind": "review",
                    "reviewedSha": "2".repeat(40)
                }
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create aborted-only review");
    let aborted_turn = db
        .append_session_turn_message(
            &aborted_only.id,
            "messages",
            &json!({ "text": "Never finished" }),
            TurnOrigin::Host,
        )
        .expect("aborted turn");
    let aborted_tid = aborted_turn["turnId"].as_str().expect("tid").to_string();
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'interrupted', completed_at = '2026-01-01T00:03:00Z'
             WHERE session_id = ?1 AND id = ?2",
            params![aborted_only.id, aborted_tid],
        )?;
        tx.execute(
            "UPDATE sessions SET status = 'idle' WHERE id = ?1",
            [&aborted_only.id],
        )?;
        Ok(())
    })
    .expect("interrupt only turn");
    assert_eq!(
        db.prior_session_reviews(&source_id)
            .expect("aborted-only review is not counted")
            .len(),
        1
    );
}
