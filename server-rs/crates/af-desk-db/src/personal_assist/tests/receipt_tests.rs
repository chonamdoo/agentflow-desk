use super::*;

#[test]
fn arrival_window_checks_anchor_and_count_against_same_receipts() -> Result<(), DbError> {
    for (completed, received, valid) in [
        (T0 - TRIGGER_WINDOW_MS, T0, false),
        (T0 - TRIGGER_WINDOW_MS + 1, T0, true),
        (T0 - 5, T0 + 1, false),
        (T0, T0 - 1, false),
    ] {
        let db = test_db();
        seed_successes(&db, "a", &["r1", "r2"], T0);
        db.record_personal_assist_signal(
            "a",
            "r3",
            TASK_KIND_PERSONAL_REPLY,
            "succeeded",
            completed,
            received,
        )?;
        let anchor = db.evaluate_and_claim_reply_style("a", "device", "r1", T0)?;
        if valid {
            assert_eq!(show(anchor).completed_count, 3);
        } else {
            assert_eq!(quiet(anchor), NONE_INSUFFICIENT_SIGNALS);
            assert_eq!(
                quiet(db.evaluate_and_claim_reply_style("a", "device", "r3", T0)?),
                NONE_UNKNOWN_REQUEST
            );
        }
    }
    Ok(())
}

#[test]
fn duplicate_reports_cannot_promote_failures_or_move_either_timestamp() -> Result<(), DbError> {
    let db = test_db();
    for outcome in ["succeeded", "failed", "cancelled"] {
        db.record_personal_assist_signal(
            "a",
            outcome,
            TASK_KIND_PERSONAL_REPLY,
            outcome,
            T0 - 4,
            T0 - 2,
        )?;
        let duplicate = db.record_personal_assist_signal(
            "a",
            outcome,
            TASK_KIND_PERSONAL_REPLY,
            "succeeded",
            T0,
            T0,
        )?;
        assert!(!duplicate.recorded && duplicate.duplicate);
        let stored: (String, i64, i64) = db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT outcome, completed_at_ms, received_at_ms FROM personal_assist_signals
             JOIN personal_assist_server_receipts USING(account_id,request_id)
             WHERE account_id = 'a' AND request_id = ?1",
                [outcome],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })?;
        assert_eq!(stored, (outcome.into(), T0 - 4, T0 - 2));
    }
    assert_eq!(
        quiet(db.evaluate_and_claim_reply_style("a", "device", "succeeded", T0)?),
        NONE_INSUFFICIENT_SIGNALS
    );
    Ok(())
}

#[test]
fn failed_receipt_rolls_back_new_signal() -> Result<(), DbError> {
    for abort in ["ABORT, 'receipt failure'", "IGNORE"] {
        let db = test_db();
        db.with_conn(|conn| {
            Ok(conn.execute_batch(&format!(
                "CREATE TRIGGER stop_receipt BEFORE INSERT ON personal_assist_server_receipts
             BEGIN SELECT RAISE({abort}); END;"
            ))?)
        })?;
        assert!(
            db.record_personal_assist_signal(
                "a",
                "r",
                TASK_KIND_PERSONAL_REPLY,
                "succeeded",
                T0,
                T0
            )
            .is_err()
        );
        let counts: (i64, i64) = db.with_conn(|conn| Ok(conn.query_row(
            "SELECT (SELECT COUNT(*) FROM personal_assist_signals), (SELECT COUNT(*) FROM personal_assist_server_receipts)",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        )?))?;
        assert_eq!(counts, (0, 0));
    }
    Ok(())
}

#[test]
fn legacy_signals_never_gain_a_receipt_and_only_open_exposures_are_invalidated()
-> Result<(), DbError> {
    let dir = std::env::temp_dir().join(format!("af-personal-receipts-{}", uuid::Uuid::new_v4()));
    let path = dir.join("desk.db");
    let open = || DeskDb::open(&path, Some(&crate::test_support::migrations_dir()));
    let db = open()?;
    let mut cards = Vec::new();
    for account in ["reserved", "shown", "closed", "bare"] {
        seed_successes(&db, account, &["r1", "r2", "r3"], T0);
        if account == "bare" {
            continue;
        }
        let mut card = show(db.evaluate_and_claim_reply_style(account, "device", "r3", T0)?);
        if account != "reserved" {
            card = db.mark_personal_assist_suggestion_shown(
                &card.account_id,
                &card.suggestion_id,
                "device",
                T0 + 1,
            )?;
        }
        if account == "closed" {
            db.record_personal_assist_feedback(
                &card.account_id,
                &card.suggestion_id,
                "device",
                FeedbackAction::OptOut,
                T0 + 2,
            )?;
        }
        cards.push(card);
    }
    db.add_personal_style_example("style", "first", T0)?;
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TABLE personal_assist_server_receipts")?))?;
    drop(db);
    for _ in 0..2 {
        let db = open()?;
        assert!(db.personal_assist_ready());
        let duplicate = db.record_personal_assist_signal(
            "bare",
            "r3",
            TASK_KIND_PERSONAL_REPLY,
            "succeeded",
            T0,
            T0,
        )?;
        assert!(duplicate.duplicate && !duplicate.recorded);
        assert_eq!(
            quiet(db.evaluate_and_claim_reply_style("bare", "device", "r3", T0 + 3)?),
            NONE_UNKNOWN_REQUEST
        );
        let count: i64 = db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM personal_assist_server_receipts",
                [],
                |r| r.get(0),
            )?)
        })?;
        assert_eq!(count, 0);
        assert_eq!(db.list_personal_style_examples("style")?[0].text, "first");
        assert!(db.personal_assist_reply_style_prefs("closed")?.opted_out);
        for before in &cards {
            let card = db
                .with_conn(|conn| suggestion_by_id_on_conn(conn, &before.suggestion_id))?
                .unwrap();
            assert_eq!(card.completed_count, before.completed_count);
            assert_eq!(card.shown_at_ms, before.shown_at_ms);
            if card.account_id == "closed" {
                assert_eq!(card.status, STATUS_OPTED_OUT);
                continue;
            }
            assert_eq!(card.status, STATUS_INVALIDATED);
            assert!(matches!(
                db.mark_personal_assist_suggestion_shown(
                    &card.account_id,
                    &card.suggestion_id,
                    "device",
                    T0 + 3
                ),
                Err(DbError::Conflict {
                    code: ERR_SUGGESTION_CLOSED,
                    ..
                })
            ));
            assert!(matches!(
                db.record_personal_assist_feedback(
                    &card.account_id,
                    &card.suggestion_id,
                    "device",
                    FeedbackAction::Dismiss,
                    T0 + 3
                ),
                Err(DbError::Conflict {
                    code: ERR_SUGGESTION_CLOSED,
                    ..
                })
            ));
            assert_eq!(
                quiet(db.evaluate_and_claim_reply_style(
                    &card.account_id,
                    "device",
                    "r3",
                    T0 + 3
                )?),
                NONE_UNKNOWN_REQUEST
            );
        }
    }
    let db = open()?;
    seed_successes(&db, "shown", &["n1", "n2", "n3"], T0 + 4);
    let fresh = show(db.evaluate_and_claim_reply_style("shown", "second", "n3", T0 + 5)?);
    assert_eq!(fresh.completed_count, 3);
    drop(db);
    let db = open()?;
    let again = show(db.evaluate_and_claim_reply_style("shown", "second", "n3", T0 + 6)?);
    assert_eq!(fresh.suggestion_id, again.suggestion_id);
    drop(db);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn orphaned_receipt_disables_only_personal_assist_after_reopening() -> Result<(), DbError> {
    let dir = std::env::temp_dir().join(format!("af-personal-orphan-{}", uuid::Uuid::new_v4()));
    let path = dir.join("desk.db");
    let open = || DeskDb::open(&path, Some(&crate::test_support::migrations_dir()));
    let db = open()?;
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "PRAGMA foreign_keys=OFF;
         INSERT INTO personal_assist_server_receipts VALUES ('a','orphan',1);
         PRAGMA foreign_keys=ON;",
        )?)
    })?;
    drop(db);
    let db = open()?;
    assert!(!db.personal_assist_ready());
    assert!(
        db.evaluate_and_claim_reply_style("a", "device", "orphan", T0)
            .is_err()
    );
    assert!(db.add_personal_style_example("a", "blocked", T0).is_err());
    db.with_conn(|conn| Ok(conn.execute_batch("DELETE FROM personal_assist_server_receipts;")?))?;
    drop(db);
    assert!(open()?.personal_assist_ready());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
