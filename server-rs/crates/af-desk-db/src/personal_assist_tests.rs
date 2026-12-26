use crate::personal_assist::*;
use crate::{DbError, DeskDb};
use rusqlite::params;

mod claim_tests;
mod receipt_tests;
use std::sync::{Arc, Barrier};

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;
const T0: i64 = 1_800_000_000_000;

fn test_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open memory db")
}

fn seed_successes(db: &DeskDb, account: &str, ids: &[&str], at: i64) {
    for id in ids {
        let rec = db
            .record_personal_assist_signal(account, id, "personal_reply", "succeeded", at, at)
            .expect("record");
        assert!(rec.recorded);
    }
}

fn table_count(db: &DeskDb, sql: &str, account: &str) -> i64 {
    db.with_conn(|conn| Ok(conn.query_row(sql, params![account], |r| r.get(0))?))
        .expect("count")
}

fn show(decision: SuggestionDecision) -> Suggestion {
    match decision {
        SuggestionDecision::Show { suggestion, .. } => suggestion,
        SuggestionDecision::Quiet { reason } => panic!("expected show, got {reason}"),
    }
}

fn quiet(decision: SuggestionDecision) -> &'static str {
    match decision {
        SuggestionDecision::Quiet { reason } => reason,
        SuggestionDecision::Show { suggestion, .. } => {
            panic!("expected quiet, got {}", suggestion.suggestion_id)
        }
    }
}

#[test]
fn signals_dedupe_and_only_successes_in_window_count() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2"], T0);
    let dup = db
        .record_personal_assist_signal("acct-a", "r2", "personal_reply", "succeeded", T0, T0)
        .expect("dup");
    assert_eq!(
        dup,
        SignalRecord {
            recorded: false,
            duplicate: true
        }
    );
    db.record_personal_assist_signal("acct-a", "r3", "personal_reply", "failed", T0, T0)
        .expect("failed");
    db.record_personal_assist_signal("acct-a", "r4", "personal_reply", "cancelled", T0, T0)
        .expect("cancelled");
    seed_successes(&db, "acct-b", &["rb1"], T0);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r2", T0 + 1)
                .expect("eval")
        ),
        NONE_INSUFFICIENT_SIGNALS
    );
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-b", "dev-1", "rb1", T0 + 1)
                .expect("eval")
        ),
        NONE_INSUFFICIENT_SIGNALS
    );
    seed_successes(&db, "acct-a", &["r5"], T0 + 2);
    let s = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r5", T0 + 3)
            .expect("eval"),
    );
    assert_eq!(s.completed_count, 3);
    assert_eq!(s.window_days, 7);
    assert_eq!(s.status, STATUS_RESERVED);

    let err = db
        .record_personal_assist_signal("acct-a", "r9", "group_reply", "succeeded", T0, T0)
        .expect_err("kind");
    assert!(matches!(err, DbError::InvalidInput { code, .. } if code == ERR_UNSUPPORTED_TASK_KIND));
    let err = db
        .record_personal_assist_signal("acct a", "r9", "personal_reply", "succeeded", T0, T0)
        .expect_err("account");
    assert!(matches!(err, DbError::InvalidInput { code, .. } if code == "invalid_account_id"));
}

#[test]
fn seven_day_window_boundary_excludes_old_signals() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["old"], T0);
    seed_successes(&db, "acct-a", &["n1", "n2"], T0 + 7 * DAY);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n2", T0 + 7 * DAY)
                .expect("eval")
        ),
        NONE_INSUFFICIENT_SIGNALS
    );
    let db = test_db();
    seed_successes(&db, "acct-a", &["old"], T0 + 1);
    seed_successes(&db, "acct-a", &["n1", "n2"], T0 + 7 * DAY);
    show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n2", T0 + 7 * DAY)
            .expect("eval"),
    );
}

#[test]
fn global_proactive_cap_allows_one_per_24_hours() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let first = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    db.mark_personal_assist_suggestion_shown(
        &first.account_id,
        &first.suggestion_id,
        "dev-1",
        T0 + 1,
    )
    .expect("shown");
    seed_successes(&db, "acct-a", &["r4"], T0 + HOUR);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", T0 + HOUR)
                .expect("eval")
        ),
        NONE_DAILY_CAP
    );
    seed_successes(&db, "acct-a", &["r5"], T0 + DAY - 1);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r5", T0 + DAY - 1)
                .expect("eval")
        ),
        NONE_DAILY_CAP
    );
    seed_successes(&db, "acct-a", &["r6"], T0 + DAY);
    show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r6", T0 + DAY)
            .expect("eval"),
    );
}

#[test]
fn expired_unshown_reservation_frees_cap_but_never_reoffers_request() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let first = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    let after = T0 + EXPOSURE_LEASE_MS;
    let err = db
        .mark_personal_assist_suggestion_shown(
            &first.account_id,
            &first.suggestion_id,
            "dev-1",
            after,
        )
        .expect_err("expired");
    assert!(matches!(err, DbError::Gone { code, .. } if code == ERR_SUGGESTION_EXPIRED));
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-2", "r3", after)
                .expect("eval")
        ),
        NONE_ALREADY_CLAIMED
    );
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", after)
                .expect("eval")
        ),
        NONE_ALREADY_CLAIMED
    );
    seed_successes(&db, "acct-a", &["r4"], after);
    show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", after)
            .expect("eval"),
    );
}

#[test]
fn dismiss_sets_seven_day_cooldown_and_requires_new_request() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let s = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    let prefs = db
        .record_personal_assist_feedback(
            &s.account_id,
            &s.suggestion_id,
            &s.device_id,
            FeedbackAction::Dismiss,
            T0 + 1,
        )
        .expect("dismiss");
    assert_eq!(prefs.snoozed_until_ms, Some(T0 + 1 + DISMISS_COOLDOWN_MS));
    assert!(!prefs.opted_out);
    let err = db
        .record_personal_assist_feedback(
            &s.account_id,
            &s.suggestion_id,
            &s.device_id,
            FeedbackAction::Dismiss,
            T0 + 2,
        )
        .expect_err("closed");
    assert!(matches!(err, DbError::Conflict { code, .. } if code == ERR_SUGGESTION_CLOSED));

    let mid = T0 + 3 * DAY;
    seed_successes(&db, "acct-a", &["r4", "r5", "r6"], mid);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r6", mid)
                .expect("eval")
        ),
        NONE_COOLDOWN
    );
    let edge = T0 + 1 + DISMISS_COOLDOWN_MS - 1;
    seed_successes(&db, "acct-a", &["r7"], edge);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r7", edge)
                .expect("eval")
        ),
        NONE_COOLDOWN
    );
    let end = T0 + 1 + DISMISS_COOLDOWN_MS;
    let after = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r6", end)
            .expect("eval"),
    );
    assert_eq!(after.completed_count, 4);
}

#[test]
fn dismiss_cooldown_ends_after_seven_days_for_new_request() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let s = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    db.record_personal_assist_feedback(
        &s.account_id,
        &s.suggestion_id,
        &s.device_id,
        FeedbackAction::Dismiss,
        T0,
    )
    .expect("dismiss");
    let end = T0 + DISMISS_COOLDOWN_MS;
    seed_successes(&db, "acct-a", &["n1", "n2", "n3"], end);
    show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n3", end)
            .expect("eval"),
    );
}

#[test]
fn opt_out_persists_until_opt_in() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let s = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    let prefs = db
        .record_personal_assist_feedback(
            &s.account_id,
            &s.suggestion_id,
            &s.device_id,
            FeedbackAction::OptOut,
            T0,
        )
        .expect("opt out");
    assert!(prefs.opted_out);
    let later = T0 + 30 * DAY;
    seed_successes(&db, "acct-a", &["n1", "n2", "n3"], later);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n3", later)
                .expect("eval")
        ),
        NONE_OPTED_OUT
    );
    let prefs = db
        .opt_in_personal_assist_reply_style("acct-a", later)
        .expect("opt in");
    assert!(!prefs.opted_out);
    show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "n3", later)
            .expect("eval"),
    );
}

#[test]
fn sequential_two_device_claim_grants_exactly_one_device() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let first = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-2", "r3", T0 + 1)
                .expect("eval")
        ),
        NONE_ALREADY_CLAIMED
    );
    match db
        .evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0 + 2)
        .expect("eval")
    {
        SuggestionDecision::Show { suggestion, reused } => {
            assert!(reused);
            assert_eq!(suggestion.suggestion_id, first.suggestion_id);
        }
        SuggestionDecision::Quiet { reason } => panic!("{reason}"),
    }
    let err = db
        .mark_personal_assist_suggestion_shown(
            &first.account_id,
            &first.suggestion_id,
            "dev-2",
            T0 + 3,
        )
        .expect_err("other device");
    assert!(
        matches!(err, DbError::Conflict { code, .. } if code == ERR_SUGGESTION_CLAIMED_BY_OTHER_DEVICE)
    );
    assert_eq!(
        table_count(
            &db,
            "SELECT COUNT(*) FROM personal_assist_exposures WHERE account_id = ?1",
            "acct-a"
        ),
        1
    );
}

#[test]
fn concurrent_two_device_claim_on_separate_connections_grants_one() {
    let dir = std::env::temp_dir().join(format!(
        "af-personal-assist-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join("desk.db");
    let migrations = crate::test_support::migrations_dir();
    let seed = DeskDb::open(&path, Some(&migrations)).expect("open seed");
    seed_successes(&seed, "acct-a", &["r1", "r2", "r3"], T0);
    let dbs: Vec<DeskDb> = (0..2)
        .map(|_| DeskDb::open(&path, Some(&migrations)).expect("open"))
        .collect();
    let barrier = Arc::new(Barrier::new(dbs.len()));
    let decisions: Vec<SuggestionDecision> = std::thread::scope(|scope| {
        let handles: Vec<_> = dbs
            .iter()
            .enumerate()
            .map(|(i, db)| {
                let barrier = Arc::clone(&barrier);
                scope.spawn(move || {
                    barrier.wait();
                    db.evaluate_and_claim_reply_style("acct-a", &format!("dev-{i}"), "r3", T0 + 1)
                        .expect("eval")
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("join"))
            .collect()
    });
    let winners = decisions
        .iter()
        .filter(|d| matches!(d, SuggestionDecision::Show { .. }))
        .count();
    assert_eq!(winners, 1, "{decisions:?}");
    assert!(decisions.iter().any(|d| matches!(
        d,
        SuggestionDecision::Quiet { reason } if *reason == NONE_ALREADY_CLAIMED
    )));
    assert_eq!(
        table_count(
            &seed,
            "SELECT COUNT(*) FROM personal_assist_exposures WHERE account_id = ?1",
            "acct-a"
        ),
        1
    );
    drop(dbs);
    drop(seed);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn style_examples_are_bounded_and_revoke_removes_every_row() {
    let db = test_db();
    let err = db
        .add_personal_style_example("acct-a", "   ", T0)
        .expect_err("empty");
    assert!(matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_EMPTY));
    let too_long = "가".repeat(MAX_STYLE_EXAMPLE_CHARS + 1);
    let err = db
        .add_personal_style_example("acct-a", &too_long, T0)
        .expect_err("long");
    assert!(
        matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_TOO_LONG)
    );
    let max_len = "가".repeat(MAX_STYLE_EXAMPLE_CHARS);
    db.add_personal_style_example("acct-a", &max_len, T0)
        .expect("max length");
    for i in 1..MAX_STYLE_EXAMPLES {
        db.add_personal_style_example("acct-a", &format!("좋아요, 목요일 {i}시에 뵐게요!"), T0 + i)
            .expect("add");
    }
    let err = db
        .add_personal_style_example("acct-a", "one more", T0 + 100)
        .expect_err("limit");
    assert!(matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_LIMIT));
    db.add_personal_style_example("acct-b", "다른 계정 예문", T0)
        .expect("other account");

    let listed = db.list_personal_style_examples("acct-a").expect("list");
    assert_eq!(listed.len() as i64, MAX_STYLE_EXAMPLES);
    db.delete_personal_style_example("acct-a", &listed[0].example_id)
        .expect("delete one");
    let err = db
        .delete_personal_style_example("acct-a", &listed[0].example_id)
        .expect_err("gone");
    assert!(matches!(err, DbError::NotFound { code, .. } if code == ERR_STYLE_EXAMPLE_NOT_FOUND));
    let err = db
        .delete_personal_style_example("acct-b", &listed[1].example_id)
        .expect_err("cross account");
    assert!(matches!(err, DbError::NotFound { code, .. } if code == ERR_STYLE_EXAMPLE_NOT_FOUND));
    assert!(
        db.personal_style_prompt_examples("acct-a")
            .expect("prompt")
            .is_some_and(|v| v.len() as i64 == MAX_STYLE_EXAMPLES - 1)
    );

    let removed = db
        .revoke_personal_style("acct-a", T0 + 200)
        .expect("revoke");
    assert_eq!(removed as i64, MAX_STYLE_EXAMPLES - 1);
    assert_eq!(
        table_count(
            &db,
            "SELECT COUNT(*) FROM personal_assist_style_examples WHERE account_id = ?1",
            "acct-a"
        ),
        0
    );
    assert!(
        db.list_personal_style_examples("acct-a")
            .expect("list")
            .is_empty()
    );
    assert_eq!(
        db.personal_style_prompt_examples("acct-a").expect("prompt"),
        None
    );
    assert_eq!(
        db.list_personal_style_examples("acct-b")
            .expect("list b")
            .len(),
        1
    );
}

#[test]
fn saved_style_hides_and_invalidates_suggestions() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let s = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    db.add_personal_style_example("acct-a", "목요일 오후 2시에 뵙겠습니다", T0 + 1)
        .expect("add");
    let err = db
        .mark_personal_assist_suggestion_shown(&s.account_id, &s.suggestion_id, "dev-1", T0 + 2)
        .expect_err("invalidated");
    assert!(matches!(err, DbError::Conflict { code, .. } if code == ERR_SUGGESTION_CLOSED));
    seed_successes(&db, "acct-a", &["r4"], T0 + 2 * DAY);
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", T0 + 2 * DAY)
                .expect("eval")
        ),
        NONE_STYLE_EXISTS
    );
    db.revoke_personal_style("acct-a", T0 + 2 * DAY)
        .expect("revoke");
    show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", T0 + 2 * DAY)
            .expect("eval"),
    );
}

#[test]
fn unknown_or_unsuccessful_request_never_triggers() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    db.record_personal_assist_signal("acct-a", "rf", "personal_reply", "failed", T0, T0)
        .expect("failed");
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "rf", T0)
                .expect("eval")
        ),
        NONE_UNKNOWN_REQUEST
    );
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-a", "dev-1", "missing", T0)
                .expect("eval")
        ),
        NONE_UNKNOWN_REQUEST
    );
    assert_eq!(
        quiet(
            db.evaluate_and_claim_reply_style("acct-b", "dev-1", "r3", T0)
                .expect("eval")
        ),
        NONE_UNKNOWN_REQUEST
    );
}

fn example_rows(db: &DeskDb, account: &str) -> i64 {
    table_count(
        db,
        "SELECT COUNT(*) FROM personal_assist_style_examples WHERE account_id = ?1",
        account,
    )
}

#[test]
fn style_examples_reject_nul_and_control_chars_without_writing() {
    let db = test_db();
    for bad in [
        "\0hello".to_string(),
        "hi\0<hidden>".to_string(),
        format!("ring{}bell", '\u{0007}'),
        format!("csi{}seq", '\u{009B}'),
    ] {
        let err = db
            .add_personal_style_example("acct-a", &bad, T0)
            .expect_err("control char");
        assert!(
            matches!(err, DbError::InvalidInput { code, .. } if code == ERR_STYLE_EXAMPLE_INVALID_CHAR),
            "{bad:?}"
        );
    }
    assert_eq!(example_rows(&db, "acct-a"), 0);
    for ok in ["줄\n바꿈", "탭\t구분", "캐리지\r\n리턴"] {
        let saved = db
            .add_personal_style_example("acct-a", ok, T0)
            .expect("whitespace controls stay allowed");
        assert_eq!(saved.text, ok);
    }
    assert_eq!(example_rows(&db, "acct-a"), 3);
}

#[test]
fn style_examples_reject_secrets_without_writing() {
    let db = test_db();
    for secret in [
        format!("토큰은 ghp_{} 이에요", "a".repeat(30)),
        format!("key AKIA{} 입니다", "A1".repeat(8)),
    ] {
        let err = db
            .add_personal_style_example("acct-a", &secret, T0)
            .expect_err("secret");
        assert!(
            matches!(err, DbError::InvalidInput { code, .. } if code == "secret_detected"),
            "{err:?}"
        );
    }
    assert_eq!(example_rows(&db, "acct-a"), 0);
}

#[test]
fn feedback_and_display_require_the_claimed_account_and_device() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let claim = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("claim"),
    );
    let id = &claim.suggestion_id;
    for (account, device, expected) in [
        ("acct-b", "dev-1", ERR_SUGGESTION_NOT_FOUND),
        ("acct-a", "dev-2", ERR_SUGGESTION_CLAIMED_BY_OTHER_DEVICE),
    ] {
        let display = db
            .mark_personal_assist_suggestion_shown(account, id, device, T0)
            .expect_err("display denied");
        let feedback = db
            .record_personal_assist_feedback(account, id, device, FeedbackAction::OptOut, T0)
            .expect_err("feedback denied");
        for err in [display, feedback] {
            match err {
                DbError::NotFound { code, .. } | DbError::Conflict { code, .. } => {
                    assert_eq!(code, expected)
                }
                other => panic!("unexpected error {other:?}"),
            }
        }
    }
    assert!(
        !db.personal_assist_reply_style_prefs("acct-a")
            .expect("prefs")
            .opted_out
    );
    db.mark_personal_assist_suggestion_shown("acct-a", id, "dev-1", T0)
        .expect("owner display");
    db.record_personal_assist_feedback("acct-a", id, "dev-1", FeedbackAction::Dismiss, T0)
        .expect("owner feedback");
}

#[test]
fn feedback_on_expired_unshown_reservation_is_gone_and_frees_cap() {
    let db = test_db();
    seed_successes(&db, "acct-a", &["r1", "r2", "r3"], T0);
    let first = show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r3", T0)
            .expect("eval"),
    );
    let after = T0 + EXPOSURE_LEASE_MS;
    for action in [FeedbackAction::Dismiss, FeedbackAction::OptOut] {
        let err = db
            .record_personal_assist_feedback(
                &first.account_id,
                &first.suggestion_id,
                &first.device_id,
                action,
                after,
            )
            .expect_err("expired");
        assert!(matches!(err, DbError::Gone { code, .. } if code == ERR_SUGGESTION_EXPIRED));
    }
    let prefs = db
        .personal_assist_reply_style_prefs("acct-a")
        .expect("prefs");
    assert!(!prefs.opted_out);
    assert_eq!(prefs.snoozed_until_ms, None);
    seed_successes(&db, "acct-a", &["r4"], after);
    show(
        db.evaluate_and_claim_reply_style("acct-a", "dev-1", "r4", after)
            .expect("eval"),
    );
}
