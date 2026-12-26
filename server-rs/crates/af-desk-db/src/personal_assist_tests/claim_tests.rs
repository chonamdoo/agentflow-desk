use super::*;

const EXPOSURES: &str = "SELECT COUNT(*) FROM personal_assist_exposures WHERE account_id = ?1";
const OPEN_EXPOSURES: &str = "SELECT COUNT(*) FROM personal_assist_exposures
     WHERE account_id = ?1 AND status IN ('reserved', 'shown')";

fn with_two_connections(
    check: impl FnOnce(&DeskDb, &DeskDb) -> Result<(), DbError>,
) -> Result<(), DbError> {
    let dir = std::env::temp_dir().join(format!("af-personal-claim-{}", uuid::Uuid::new_v4()));
    let path = dir.join("desk.db");
    let open = || DeskDb::open(&path, Some(&crate::test_support::migrations_dir()));
    let first = open()?;
    let second = open()?;
    check(&first, &second)?;
    drop(first);
    drop(second);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

fn race<A: Send, B: Send>(
    left: impl FnOnce() -> A + Send,
    right: impl FnOnce() -> B + Send,
) -> (A, B) {
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let left = scope.spawn(|| {
            barrier.wait();
            left()
        });
        let right = scope.spawn(|| {
            barrier.wait();
            right()
        });
        (
            left.join().expect("left thread"),
            right.join().expect("right thread"),
        )
    })
}

#[test]
fn concurrent_claims_for_different_requests_share_one_daily_cap() -> Result<(), DbError> {
    with_two_connections(|first, second| {
        seed_successes(first, "a", &["r1", "r2", "r3", "r4"], T0);
        let (left, right) = race(
            || first.evaluate_and_claim_reply_style("a", "web", "r3", T0 + 1),
            || second.evaluate_and_claim_reply_style("a", "phone", "r4", T0 + 1),
        );
        let loser = match (left?, right?) {
            (SuggestionDecision::Show { .. }, other) | (other, SuggestionDecision::Show { .. }) => {
                other
            }
            other => panic!("expected one winner, got {other:?}"),
        };
        assert_eq!(quiet(loser), NONE_DAILY_CAP);
        assert_eq!(table_count(first, EXPOSURES, "a"), 1);
        Ok(())
    })
}

#[test]
fn concurrent_style_save_never_leaves_an_open_claim() -> Result<(), DbError> {
    with_two_connections(|first, second| {
        seed_successes(first, "a", &["r1", "r2", "r3"], T0);
        let (claim, saved) = race(
            || first.evaluate_and_claim_reply_style("a", "web", "r3", T0 + 1),
            || second.add_personal_style_example("a", "first", T0 + 1),
        );
        saved?;
        match claim? {
            SuggestionDecision::Show { suggestion, .. } => assert!(matches!(
                first.mark_personal_assist_suggestion_shown(
                    "a",
                    &suggestion.suggestion_id,
                    "web",
                    T0 + 2
                ),
                Err(DbError::Conflict {
                    code: ERR_SUGGESTION_CLOSED,
                    ..
                })
            )),
            SuggestionDecision::Quiet { reason } => assert_eq!(reason, NONE_STYLE_EXISTS),
        }
        assert_eq!(table_count(first, OPEN_EXPOSURES, "a"), 0);
        Ok(())
    })
}

#[test]
fn concurrent_feedback_applies_only_the_winning_action() -> Result<(), DbError> {
    with_two_connections(|first, second| {
        seed_successes(first, "a", &["r1", "r2", "r3"], T0);
        let card = show(first.evaluate_and_claim_reply_style("a", "web", "r3", T0)?);
        let id = card.suggestion_id.as_str();
        let send = |db: &DeskDb, action| {
            db.record_personal_assist_feedback("a", id, "web", action, T0 + 1)
        };
        let (dismiss, opt_out) = race(
            || send(first, FeedbackAction::Dismiss),
            || send(second, FeedbackAction::OptOut),
        );
        let (winner, loser, opted_out) = match (dismiss, opt_out) {
            (Ok(prefs), Err(err)) => (prefs, err, false),
            (Err(err), Ok(prefs)) => (prefs, err, true),
            other => panic!("expected one accepted action, got {other:?}"),
        };
        assert!(matches!(
            loser,
            DbError::Conflict {
                code: ERR_SUGGESTION_CLOSED,
                ..
            }
        ));
        assert_eq!(winner.opted_out, opted_out);
        assert_eq!(winner.snoozed_until_ms.is_none(), opted_out);
        assert_eq!(first.personal_assist_reply_style_prefs("a")?, winner);
        Ok(())
    })
}

#[test]
fn invalidated_claim_is_closed_for_every_device() -> Result<(), DbError> {
    let db = test_db();
    seed_successes(&db, "a", &["r1", "r2", "r3"], T0);
    let card = show(db.evaluate_and_claim_reply_style("a", "web", "r3", T0)?);
    db.revoke_personal_style("a", T0 + 1)?;
    for device in ["web", "phone"] {
        assert!(matches!(
            db.mark_personal_assist_suggestion_shown("a", &card.suggestion_id, device, T0 + 2),
            Err(DbError::Conflict {
                code: ERR_SUGGESTION_CLOSED,
                ..
            })
        ));
        for action in [FeedbackAction::Dismiss, FeedbackAction::OptOut] {
            assert!(matches!(
                db.record_personal_assist_feedback(
                    "a",
                    &card.suggestion_id,
                    device,
                    action,
                    T0 + 2
                ),
                Err(DbError::Conflict {
                    code: ERR_SUGGESTION_CLOSED,
                    ..
                })
            ));
        }
        assert_eq!(
            quiet(db.evaluate_and_claim_reply_style("a", device, "r3", T0 + 2)?),
            NONE_ALREADY_CLAIMED
        );
    }
    let prefs = db.personal_assist_reply_style_prefs("a")?;
    assert!(!prefs.opted_out);
    assert_eq!(prefs.snoozed_until_ms, None);
    assert_eq!(prefs.dismissed_at_ms, None);
    Ok(())
}

#[test]
fn display_at_last_lease_millisecond_keeps_the_claim_and_daily_cap() -> Result<(), DbError> {
    let db = test_db();
    seed_successes(&db, "a", &["r1", "r2", "r3", "r4"], T0);
    let card = show(db.evaluate_and_claim_reply_style("a", "web", "r3", T0)?);
    let last = T0 + EXPOSURE_LEASE_MS - 1;
    let shown = db.mark_personal_assist_suggestion_shown("a", &card.suggestion_id, "web", last)?;
    assert_eq!(shown.shown_at_ms, Some(last));
    let after = T0 + EXPOSURE_LEASE_MS;
    let repeated =
        db.mark_personal_assist_suggestion_shown("a", &card.suggestion_id, "web", after)?;
    assert_eq!(repeated, shown);
    assert_eq!(
        show(db.evaluate_and_claim_reply_style("a", "web", "r3", after)?),
        shown
    );
    assert_eq!(
        quiet(db.evaluate_and_claim_reply_style("a", "phone", "r3", after)?),
        NONE_ALREADY_CLAIMED
    );
    assert_eq!(
        quiet(db.evaluate_and_claim_reply_style("a", "phone", "r4", after)?),
        NONE_DAILY_CAP
    );
    assert_eq!(table_count(&db, EXPOSURES, "a"), 1);
    Ok(())
}
