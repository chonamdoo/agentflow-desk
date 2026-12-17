use super::*;

const NOW: i64 = 200_000;
fn fixture() -> (DeskDb, DraftScope) {
    let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
    let scope = DraftScope {
        account_id: "a".into(),
        session_id: "web".into(),
        grant_generation: "grant".into(),
        account_generation: "owner".into(),
        feature_generation: "enabled".into(),
    };
    (db, scope)
}
fn begin(db: &DeskDb, scope: &DraftScope) -> DraftJob {
    match db
        .reserve_personal_draft(scope, "key", Some("hash"), NOW, |_| false)
        .unwrap()
    {
        DraftResult::Start(job) => job,
        _ => panic!("did not reserve"),
    }
}
fn retry(db: &DeskDb, scope: &DraftScope, key: Option<&str>, at: i64) -> DraftResult {
    db.reserve_personal_draft(scope, "key", key, at, |_| true)
        .unwrap()
}
fn counts(db: &DeskDb) -> (i64, i64, i64, i64) {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT count(draft),count(input_mac),(SELECT count(*) FROM personal_assist_signals),
        (SELECT count(*) FROM personal_assist_server_receipts) FROM personal_reply_drafts",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    })
    .unwrap()
}

#[test]
fn duplicate_scope_precedence_expiry_and_deletion() {
    let (db, scope) = fixture();
    let job = begin(&db, &scope);
    assert!(matches!(
        retry(&db, &scope, Some("hash"), NOW),
        DraftResult::Pending
    ));
    assert!(matches!(
        retry(&db, &scope, None, NOW),
        DraftResult::Conflict
    ));
    assert!(matches!(
        retry(&db, &scope, Some("changed"), NOW),
        DraftResult::Conflict
    ));
    let other = DraftScope {
        session_id: "mac".into(),
        ..scope.clone()
    };
    assert!(matches!(
        retry(&db, &other, None, NOW),
        DraftResult::NotFound
    ));
    let other_account = DraftScope {
        account_id: "b".into(),
        ..scope.clone()
    };
    assert_ne!(begin(&db, &other_account).request_id, job.request_id);
    db.delete_personal_draft_account("b").unwrap();
    let at = NOW + 17;
    db.finish_personal_draft(&job, DraftCompletion::Success("draft".into()), at, || true)
        .unwrap();
    assert_eq!(counts(&db), (1, 1, 1, 1));
    let timestamps: (i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT completed_at_ms,received_at_ms FROM personal_assist_signals
             JOIN personal_assist_server_receipts USING(account_id,request_id)
             WHERE request_id=?1",
                [&job.request_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(timestamps, (at, at));
    assert!(
        matches!(retry(&db,&scope,Some("hash"),at+DRAFT_LIFETIME_MS-1),
        DraftResult::Success{request_id,draft,..} if request_id==job.request_id && draft=="draft")
    );
    assert!(matches!(
        retry(&db, &scope, None, at),
        DraftResult::Conflict
    ));
    assert!(matches!(
        retry(&db, &other, Some("hash"), at),
        DraftResult::NotFound
    ));
    assert!(matches!(
        retry(&db, &scope, None, at + DRAFT_LIFETIME_MS),
        DraftResult::Expired
    ));
    assert_eq!(counts(&db), (0, 0, 1, 1));
    db.delete_personal_draft_account("a").unwrap();
    assert_eq!(
        db.with_conn(|conn| Ok(conn.query_row(
            "SELECT COUNT(*) FROM personal_reply_drafts",
            [],
            |r| r.get::<_, i64>(0)
        )?))
        .unwrap(),
        0
    );
}

#[test]
fn permission_lost_before_result_or_right_before_commit_discards_everything() {
    for allow in [0, 1] {
        let (db, scope) = fixture();
        let job = begin(&db, &scope);
        let mut calls = 0;
        let result = db
            .finish_personal_draft(&job, DraftCompletion::Success("draft".into()), NOW, || {
                calls += 1;
                calls <= allow
            })
            .unwrap();
        assert!(matches!(result, DraftResult::Cancelled));
        assert!(matches!(
            retry(&db, &scope, None, NOW),
            DraftResult::Cancelled
        ));
        assert_eq!(counts(&db), (0, 0, 0, 0));
    }
}

#[test]
fn account_switch_after_commit_and_return_with_a_new_generation_never_reveals_old_draft() {
    for field in 0..3 {
        let (db, mut scope) = fixture();
        let job = begin(&db, &scope);
        db.finish_personal_draft(&job, DraftCompletion::Success("draft".into()), NOW, || true)
            .unwrap();
        db.with_conn(|c| Ok(c.execute_batch("CREATE TRIGGER keep BEFORE UPDATE ON personal_reply_drafts BEGIN SELECT RAISE(ABORT,'busy'); END;")?)).unwrap();
        match field {
            0 => scope.account_generation = "new".into(),
            1 => scope.grant_generation = "new".into(),
            _ => scope.feature_generation = "new".into(),
        }
        assert!(matches!(
            retry(&db, &scope, Some("hash"), NOW),
            DraftResult::Expired
        ));
        db.with_conn(|c| Ok(c.execute_batch("DROP TRIGGER keep;")?))
            .unwrap();
        db.purge_personal_draft_session("a", "web").unwrap();
        assert_eq!(counts(&db), (0, 0, 1, 1));
    }
}

#[test]
fn signal_or_receipt_failure_preserves_draft_without_backfill() {
    for table in ["personal_assist_signals", "personal_assist_server_receipts"] {
        let (db, scope) = fixture();
        let job = begin(&db, &scope);
        db.with_conn(|c| Ok(c.execute_batch(&format!("CREATE TRIGGER stop BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT,'busy'); END;"))?))
            .unwrap();
        assert!(matches!(
            db.finish_personal_draft(&job, DraftCompletion::Success("draft".into()), NOW, || true)
                .unwrap(),
            DraftResult::Success { .. }
        ));
        db.with_conn(|c| Ok(c.execute_batch("DROP TRIGGER stop;")?))
            .unwrap();
        assert!(matches!(
            retry(&db, &scope, Some("hash"), NOW),
            DraftResult::Success { .. }
        ));
        assert_eq!(counts(&db), (1, 1, 0, 0));
    }
}

#[test]
fn crash_and_store_failure_only_return_store_failed() {
    for trigger in ["", "WHEN NEW.status='succeeded'", "restart"] {
        let (db, scope) = fixture();
        let job = begin(&db, &scope);
        if trigger == "restart" {
            db.recover_personal_drafts().unwrap();
        } else {
            db.with_conn(|c| Ok(c.execute_batch(&format!("CREATE TRIGGER stop BEFORE UPDATE ON personal_reply_drafts {trigger} BEGIN SELECT RAISE(ABORT,'busy'); END;"))?))
                .unwrap();
            let result = db.finish_personal_draft(
                &job,
                DraftCompletion::Success("draft".into()),
                NOW,
                || true,
            );
            assert!(matches!(result, Err(_) | Ok(DraftResult::StoreFailed)));
            db.with_conn(|c| Ok(c.execute_batch("DROP TRIGGER stop;")?))
                .unwrap();
        }
        assert!(matches!(
            db.reserve_personal_draft(&scope, "key", None, NOW, |_| false)
                .unwrap(),
            DraftResult::StoreFailed
        ));
        assert_eq!(counts(&db), (0, 0, 0, 0));
    }
}

#[test]
fn terminal_error_precedes_input_and_lost_key() {
    for (output, elapsed, cancel) in [
        (DraftCompletion::Cancelled, 0, true),
        (
            DraftCompletion::Success("late".into()),
            DRAFT_LIFETIME_MS,
            true,
        ),
        (DraftCompletion::Success(" ".into()), 0, false),
        (DraftCompletion::Failed, 0, false),
    ] {
        let (db, scope) = fixture();
        let job = begin(&db, &scope);
        db.finish_personal_draft(&job, output, NOW + elapsed, || true)
            .unwrap();
        for mac in [None, Some("different")] {
            let result = retry(&db, &scope, mac, NOW + elapsed);
            if cancel {
                assert!(matches!(result, DraftResult::Cancelled));
            } else {
                assert!(matches!(result, DraftResult::Failed));
            }
        }
        assert_eq!(counts(&db), (0, 0, 1, 1));
    }
}

#[test]
fn failed_cancellation_is_store_failed_even_after_key_loss() {
    let (db, scope) = fixture();
    let job = begin(&db, &scope);
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_cancel BEFORE UPDATE OF status ON personal_reply_drafts
            WHEN NEW.status='cancelled' BEGIN SELECT RAISE(ABORT,'blocked'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let mut checks = 0;
    let outcome = db
        .finish_personal_draft(
            &job,
            DraftCompletion::Success("discard".to_owned()),
            NOW,
            || {
                checks += 1;
                checks == 1
            },
        )
        .unwrap();
    assert!(matches!(outcome, DraftResult::StoreFailed));
    assert!(matches!(
        retry(&db, &scope, None, NOW),
        DraftResult::StoreFailed
    ));
    assert_eq!(counts(&db), (0, 0, 0, 0));
}

#[test]
fn obsolete_session_cleanup_does_not_cancel_new_grant() {
    let (db, mut scope) = fixture();
    let original = scope.clone();
    let prior = begin(&db, &scope);
    db.purge_personal_draft_scope(&scope).unwrap();
    assert!(!db.personal_draft_pending(&prior).unwrap());
    scope.grant_generation = "renewed".into();
    let job = match db
        .reserve_personal_draft(&scope, "later", Some("hash"), NOW, |_| false)
        .unwrap()
    {
        DraftResult::Start(new) => new,
        _ => panic!("missing renewed job"),
    };
    db.purge_personal_draft_scope(&original).unwrap();
    assert!(db.personal_draft_pending(&job).unwrap());
    db.purge_personal_draft_session("a", "web").unwrap();
    assert!(!db.personal_draft_pending(&job).unwrap());
}
