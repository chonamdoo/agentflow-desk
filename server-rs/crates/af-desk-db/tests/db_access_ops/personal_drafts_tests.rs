use af_desk_db::personal_drafts::*;
use af_desk_db::{DbError, DeskDb};
use rusqlite::params;

const NOW: i64 = 200_000;
fn fixture() -> (DeskDb, DraftScope) {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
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
fn retry_at_timeout_records_one_cancellation_before_late_success() {
    let (db, scope) = fixture();
    let job = begin(&db, &scope);
    let end = NOW + DRAFT_LIFETIME_MS;
    assert!(matches!(
        retry(&db, &scope, Some("hash"), end - 1),
        DraftResult::Pending
    ));
    assert_eq!(counts(&db), (0, 1, 0, 0));
    assert!(matches!(
        retry(&db, &scope, None, end),
        DraftResult::Cancelled
    ));
    assert_eq!(counts(&db), (0, 0, 1, 1));
    let late = db
        .finish_personal_draft(
            &job,
            DraftCompletion::Success("late".into()),
            end + 1,
            || true,
        )
        .unwrap();
    assert!(matches!(late, DraftResult::Cancelled));
    assert!(matches!(
        retry(&db, &scope, Some("changed"), end + 2),
        DraftResult::Cancelled
    ));
    let row: (String, i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT outcome,completed_at_ms,received_at_ms FROM personal_assist_signals
                 JOIN personal_assist_server_receipts USING(account_id,request_id)
                 WHERE account_id=?1 AND request_id=?2",
                params![scope.account_id, job.request_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(row, ("cancelled".into(), end, end));
    assert_eq!(counts(&db), (0, 0, 1, 1));
}

#[test]
fn retry_at_timeout_does_not_record_after_revocation_or_worker_loss() {
    let end = NOW + DRAFT_LIFETIME_MS;
    let (db, mut scope) = fixture();
    begin(&db, &scope);
    scope.account_generation = "reconnected".into();
    assert!(matches!(
        retry(&db, &scope, None, end),
        DraftResult::Cancelled
    ));
    assert_eq!(counts(&db), (0, 0, 0, 0));
    let (db, scope) = fixture();
    begin(&db, &scope);
    assert!(matches!(
        db.reserve_personal_draft(&scope, "key", None, end, |_| false)
            .unwrap(),
        DraftResult::StoreFailed
    ));
    assert_eq!(counts(&db), (0, 0, 0, 0));
}

#[test]
fn timeout_receipt_failure_keeps_cancellation_without_partial_signal_or_backfill() {
    let (db, scope) = fixture();
    let job = begin(&db, &scope);
    let end = NOW + DRAFT_LIFETIME_MS;
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER stop_receipt BEFORE INSERT ON personal_assist_server_receipts
             BEGIN SELECT RAISE(ABORT,'busy'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        retry(&db, &scope, None, end),
        DraftResult::Cancelled
    ));
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER stop_receipt")?))
        .unwrap();
    assert!(matches!(
        db.finish_personal_draft(&job, DraftCompletion::Cancelled, end + 1, || true)
            .unwrap(),
        DraftResult::Cancelled
    ));
    assert!(matches!(
        retry(&db, &scope, None, end + 2),
        DraftResult::Cancelled
    ));
    assert_eq!(counts(&db), (0, 0, 0, 0));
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

fn open_card_with_drafts(db: &DeskDb, scope: &DraftScope) -> String {
    use af_desk_db::personal_assist::SuggestionDecision;
    let mut anchor = String::new();
    for key in ["one", "two", "three"] {
        let DraftResult::Start(job) = db
            .reserve_personal_draft(scope, key, Some("hash"), NOW, |_| false)
            .unwrap()
        else {
            panic!("did not reserve {key}");
        };
        db.finish_personal_draft(&job, DraftCompletion::Success("draft".into()), NOW, || true)
            .unwrap();
        anchor = job.request_id;
    }
    begin(db, scope);
    let SuggestionDecision::Show { suggestion, .. } = db
        .evaluate_and_claim_reply_style(&scope.account_id, "device", &anchor, NOW)
        .unwrap()
    else {
        panic!("expected a suggestion");
    };
    assert_eq!(counts(db), (3, 4, 3, 3));
    suggestion.suggestion_id
}

fn block_suggestion_cleanup(db: &DeskDb) {
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER fail_cleanup BEFORE UPDATE ON personal_assist_exposures
             BEGIN SELECT RAISE(ABORT,'cleanup'); END;",
        )?)
    })
    .unwrap();
}

#[test]
fn disabling_stays_off_after_cleanup_failure_and_repeating_it_finishes_cleanup() {
    let dir = std::env::temp_dir().join(format!("af-personal-disable-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        r#"{"personalAssist":{"replyStyleEnabled":true}}"#,
    )
    .unwrap();
    let (db, scope) = fixture();
    let card = open_card_with_drafts(&db, &scope);
    let off = serde_json::json!({"personalAssist":{"replyStyleEnabled":false}});

    block_suggestion_cleanup(&db);
    assert!(
        db.patch_settings_json_for_actor(&dir, &off, af_desk_db::SettingsWriter::LocalOwner)
            .is_err()
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(saved["personalAssist"]["replyStyleEnabled"], false);
    assert_eq!(counts(&db), (3, 4, 3, 3));

    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_cleanup")?))
        .unwrap();
    db.patch_settings_json_for_actor(&dir, &off, af_desk_db::SettingsWriter::LocalOwner)
        .unwrap();
    assert_eq!(counts(&db), (0, 0, 3, 3));
    assert!(matches!(
        retry(&db, &scope, None, NOW),
        DraftResult::Cancelled
    ));
    assert!(matches!(
        db.mark_personal_assist_suggestion_shown(&scope.account_id, &card, "device", NOW),
        Err(DbError::Conflict {
            code: "suggestion_closed",
            ..
        })
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn disabling_after_failed_startup_cleanup_reports_failure_then_retries_without_reopening() {
    let dir = std::env::temp_dir().join(format!("af-personal-startup-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        r#"{"personalAssist":{"replyStyleEnabled":true}}"#,
    )
    .unwrap();
    let (mut db, scope) = fixture();
    let card = open_card_with_drafts(&db, &scope);
    let off = serde_json::json!({"personalAssist":{"replyStyleEnabled":false}});
    block_suggestion_cleanup(&db);
    db.start_personal_drafts();
    assert!(!db.personal_assist_ready());

    for _ in 0..2 {
        let error = db
            .patch_settings_json_for_actor(&dir, &off, af_desk_db::SettingsWriter::LocalOwner)
            .unwrap_err();
        assert!(error.to_string().contains("cleanup"), "{error}");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(saved["personalAssist"]["replyStyleEnabled"], false);
        assert_eq!(counts(&db), (3, 4, 3, 3));
    }

    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_cleanup")?))
        .unwrap();
    db.patch_settings_json_for_actor(&dir, &off, af_desk_db::SettingsWriter::LocalOwner)
        .unwrap();
    assert_eq!(counts(&db), (0, 0, 3, 3));
    let status: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT status FROM personal_assist_exposures WHERE suggestion_id=?1",
                [&card],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(status, "invalidated");
    assert!(!db.personal_assist_ready());
    assert!(
        db.reserve_personal_draft(&scope, "new", Some("hash"), NOW, |_| false)
            .is_err()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_settings_save_keeps_drafts_and_suggestions_and_returns_the_save_error() {
    let dir = std::env::temp_dir().join(format!("af-personal-save-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let settings = dir.join("settings.json");
    let enabled = r#"{"personalAssist":{"replyStyleEnabled":true}}"#;
    std::fs::write(&settings, enabled).unwrap();
    let (db, scope) = fixture();
    let card = open_card_with_drafts(&db, &scope);
    let off = serde_json::json!({"personalAssist":{"replyStyleEnabled":false}});
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER fail_save BEFORE INSERT ON events
             BEGIN SELECT RAISE(ABORT,'settings save'); END;",
        )?)
    })
    .unwrap();

    let assert_save_fails = || {
        let error = db
            .patch_settings_json_for_actor(&dir, &off, af_desk_db::SettingsWriter::LocalOwner)
            .unwrap_err();
        assert!(error.to_string().contains("settings save"), "{error}");
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), enabled);
        assert_eq!(counts(&db), (3, 4, 3, 3));
    };
    assert_save_fails();
    db.mark_personal_assist_suggestion_shown(&scope.account_id, &card, "device", NOW)
        .unwrap();
    block_suggestion_cleanup(&db);
    assert_save_fails();

    db.with_conn(|conn| {
        Ok(conn.execute_batch("DROP TRIGGER fail_save; DROP TRIGGER fail_cleanup;")?)
    })
    .unwrap();
    db.patch_settings_json_for_actor(&dir, &off, af_desk_db::SettingsWriter::LocalOwner)
        .unwrap();
    assert_eq!(counts(&db), (0, 0, 3, 3));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restart_blocks_personal_assist_when_open_suggestions_cannot_be_closed() {
    let (mut db, scope) = fixture();
    let card = open_card_with_drafts(&db, &scope);
    block_suggestion_cleanup(&db);
    db.start_personal_drafts();
    assert!(!db.personal_assist_ready());
    assert!(
        db.mark_personal_assist_suggestion_shown(&scope.account_id, &card, "device", NOW)
            .is_err()
    );
    assert!(
        db.reserve_personal_draft(&scope, "one", Some("hash"), NOW, |_| false)
            .is_err()
    );
}

fn original(db: &DeskDb, scope: &DraftScope, text: &str) -> DraftJob {
    let job = begin(db, scope);
    db.finish_personal_draft(&job, DraftCompletion::Success(text.into()), NOW, || true)
        .unwrap();
    job
}

fn reserve_style(db: &DeskDb, scope: &DraftScope, job: &DraftJob) -> Box<style::StyleJob> {
    let style::StyleResult::Start(job) = db
        .reserve_personal_style(scope, &job.request_id, NOW, None)
        .unwrap()
    else {
        panic!("style not started")
    };
    job
}

#[test]
fn style_revoke_rolls_back_on_cleanup_error_and_purges_in_the_same_transaction() {
    use style::StyleResult;
    let (db, scope) = fixture();
    let job = original(&db, &scope, "목요일 오후 2시에 뵙겠습니다");
    let example = db
        .add_personal_style_example("a", "안녕하세요", NOW)
        .unwrap();
    let style = reserve_style(&db, &scope, &job);
    assert!(matches!(
        db.finish_personal_style(
            &style.original,
            &style.generation,
            DraftCompletion::Success("좋아요, 목요일 오후 2시에 뵐게요!".into()),
            NOW,
            || true
        )
        .unwrap(),
        StyleResult::Success { .. }
    ));
    let count = || {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT count(styled) FROM personal_styled_drafts",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .unwrap()
    };
    assert_eq!(count(), 1);
    db.add_personal_style_example("b", "다른 계정", NOW)
        .unwrap();
    assert_eq!(count(), 1);
    db.with_conn(|c|{c.execute_batch("CREATE TRIGGER fail_cleanup BEFORE UPDATE OF styled ON personal_styled_drafts BEGIN SELECT RAISE(ABORT,'cleanup'); END;")?;Ok(())}).unwrap();
    assert!(db.revoke_personal_style("a", NOW).is_err());
    assert!(
        db.delete_personal_style_example("a", &example.example_id)
            .is_err()
    );
    assert!(db.add_personal_style_example("a", "새 예문", NOW).is_err());
    assert_eq!(db.list_personal_style_examples("a").unwrap().len(), 1);
    assert_eq!(count(), 1);
    db.with_conn(|c| {
        c.execute_batch("DROP TRIGGER fail_cleanup")?;
        Ok(())
    })
    .unwrap();
    db.revoke_personal_style("a", NOW).unwrap();
    assert_eq!(count(), 0);
    db.add_personal_style_example("a", "안녕하세요", NOW)
        .unwrap();
    assert!(matches!(
        db.reserve_personal_style(&scope, &job.request_id, NOW, None)
            .unwrap(),
        StyleResult::Changed
    ));
    assert_eq!(counts(&db), (1, 1, 1, 1));
    db.delete_personal_draft_account("a").unwrap();
    assert_eq!(
        db.with_conn(|c| Ok(c.query_row(
            "SELECT count(*) FROM personal_styled_drafts",
            [],
            |r| r.get::<_, i64>(0)
        )?))
        .unwrap(),
        0
    );
}

#[test]
fn style_failure_retains_only_terminal_state_and_expiry_and_restart_precede_style() {
    use style::StyleResult;
    for mode in [
        "expiry",
        "failure",
        "restart",
        "transition",
        "deletion",
        "save",
    ] {
        let (db, scope) = fixture();
        let job = original(&db, &scope, "감사합니다");
        let example = db.add_personal_style_example("a", "예시", NOW).unwrap();
        let style = reserve_style(&db, &scope, &job);
        match mode{
            "expiry"=>db.expire_personal_drafts(NOW+DRAFT_LIFETIME_MS).unwrap(),
            "restart"=>db.recover_personal_drafts().unwrap(),
            "failure"=>db.with_conn(|c|{c.execute_batch("CREATE TRIGGER fail_commit BEFORE UPDATE OF status ON personal_styled_drafts WHEN NEW.status='succeeded' BEGIN SELECT RAISE(ABORT,'commit'); END;")?;Ok(())}).unwrap(),
            "deletion"=>db.delete_personal_style_example("a",&example.example_id).unwrap(),
            "save"=>{db.add_personal_style_example("a","예시",NOW).unwrap();},
            _=>{}
        }
        let mut checks = 0;
        let outcome = db.finish_personal_style(
            &style.original,
            &style.generation,
            DraftCompletion::Success("고맙습니다".into()),
            NOW,
            || {
                checks += 1;
                mode != "transition" || checks == 1
            },
        );
        let replay = db
            .reserve_personal_style(&scope, &job.request_id, NOW, None)
            .unwrap();
        match mode {
            "expiry" | "restart" => assert!(matches!(
                replay,
                StyleResult::Original(DraftResult::Expired)
            )),
            "deletion" | "save" => assert!(matches!(replay, StyleResult::Changed)),
            _ => {
                assert!(outcome.is_err());
                assert!(matches!(
                    replay,
                    StyleResult::Original(DraftResult::StoreFailed)
                ));
            }
        }
        assert_eq!(db.with_conn(|c|Ok(c.query_row("SELECT count(*) FROM personal_styled_drafts WHERE styled IS NOT NULL OR generation IS NOT NULL",[],|r|r.get::<_,i64>(0))?)).unwrap(),0);
    }
}

#[test]
fn style_expiry_propagates_cleanup_failure_and_can_retry() {
    use style::StyleResult;
    let (db, scope) = fixture();
    let job = original(&db, &scope, "감사합니다");
    db.add_personal_style_example("a", "예시", NOW).unwrap();
    let style = reserve_style(&db, &scope, &job);
    assert!(matches!(
        db.finish_personal_style(
            &style.original,
            &style.generation,
            DraftCompletion::Success("고맙습니다".into()),
            NOW,
            || true
        )
        .unwrap(),
        StyleResult::Success { .. }
    ));
    db.with_conn(|c| {
        c.execute_batch(
            "CREATE TRIGGER fail_expiry BEFORE UPDATE OF status ON personal_styled_drafts
        WHEN NEW.status='expired' BEGIN SELECT RAISE(ABORT,'expiry'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let read = || db.read_personal_style(&scope, &job.request_id, NOW + DRAFT_LIFETIME_MS);
    assert!(read().is_err());
    db.with_conn(|c| {
        c.execute_batch("DROP TRIGGER fail_expiry")?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        read().unwrap(),
        StyleResult::Original(DraftResult::Expired)
    ));
    assert_eq!(db.with_conn(|c| Ok(c.query_row(
        "SELECT count(*) FROM personal_reply_drafts d JOIN personal_styled_drafts s USING(account_id,request_id)
        WHERE d.status='expired' AND s.status='expired' AND d.draft IS NULL AND s.styled IS NULL",
        [],|r|r.get::<_, i64>(0)
    )?)).unwrap(),1);
}

#[test]
fn style_pending_requires_the_reserved_generation() {
    use style::StyleResult;
    let (db, scope) = fixture();
    let job = original(&db, &scope, "감사합니다");
    db.add_personal_style_example("a", "예시", NOW).unwrap();
    let style = reserve_style(&db, &scope, &job);
    let reserve = |active: &str| {
        db.reserve_personal_style(&scope, &job.request_id, NOW, Some(active))
            .unwrap()
    };
    assert!(matches!(reserve(&style.generation), StyleResult::Pending));
    assert!(matches!(
        reserve("other"),
        StyleResult::Original(DraftResult::StoreFailed)
    ));
    assert!(matches!(
        reserve(&style.generation),
        StyleResult::Original(DraftResult::StoreFailed)
    ));
}

#[test]
fn style_expiry_without_style_row_still_purges_original() {
    let (db, scope) = fixture();
    let job = original(&db, &scope, "감사합니다");
    assert!(matches!(
        db.read_personal_style(&scope, &job.request_id, NOW + DRAFT_LIFETIME_MS)
            .unwrap(),
        style::StyleResult::Original(DraftResult::Expired)
    ));
    assert_eq!(
        db.with_conn(|c| Ok(c.query_row(
            "SELECT count(*) FROM personal_reply_drafts WHERE status='expired' AND draft IS NULL",
            [],
            |r| r.get::<_, i64>(0)
        )?))
        .unwrap(),
        1
    );
}
