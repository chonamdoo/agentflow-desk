#![forbid(unsafe_code)]

use std::path::PathBuf;

use af_desk_db::rusqlite::params;
use af_desk_db::{BotMessagePhase, BotResumeRotation, DbError, DeskDb};
use serde_json::{Value, json};

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn setup_db_with_bot(bot_id: &str) -> DeskDb {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.create_bot(&json!({
        "botId": bot_id,
        "displayName": "Resume Test Bot",
        "role": "researcher"
    }))
    .expect("create bot");
    db
}

fn read_resume_slot(
    db: &DeskDb,
    bot_id: &str,
    conv_id: &str,
) -> (Option<String>, Option<String>, i64) {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT resume_token, resume_binding_hash, resume_epoch
             FROM bot_conversations
             WHERE bot_id = ?1 AND conversation_id = ?2",
            params![bot_id, conv_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(DbError::from)
    })
    .expect("read bot_conversations resume slot")
}

fn create_turn(db: &DeskDb, bot_id: &str, conv_id: &str, content: &str) -> (String, i64, i64) {
    let turn = db
        .upsert_bot_chat_turn_with_initial_content(
            bot_id,
            &json!({
                "conversationId": conv_id,
                "content": content
            }),
            Some("생각 중…"),
        )
        .expect("create turn");
    let assistant_id = turn["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant message id")
        .to_string();
    let user_seq = turn["userMessage"]["seq"].as_i64().expect("user seq");
    let assistant_seq = turn["assistantMessage"]["seq"]
        .as_i64()
        .expect("assistant seq");
    (assistant_id, user_seq, assistant_seq)
}

fn read_message_state(db: &DeskDb, message_id: &str) -> (String, String, i64) {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT phase, content, content_revision
             FROM bot_chat_messages
             WHERE message_id = ?1",
            params![message_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(DbError::from)
    })
    .expect("read bot_chat_messages state")
}

fn count_events(db: &DeskDb) -> i64 {
    db.with_conn(|conn| {
        conn.query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
            .map_err(DbError::from)
    })
    .expect("count events")
}

#[test]
fn b01_preclear_atomically_reads_and_nulls_slot_while_bumping_epoch() {
    let db = setup_db_with_bot("bot-b01");
    let (assistant_1, _, _) = create_turn(&db, "bot-b01", "conv-b01", "turn 1");
    assert_eq!(
        read_resume_slot(&db, "bot-b01", "conv-b01"),
        (None, None, 0)
    );

    let lease_1 = db
        .consume_bot_conversation_resume_token("bot-b01", "conv-b01")
        .expect("preclear turn 1");
    assert_eq!(lease_1.resume_token, None);
    assert_eq!(lease_1.resume_binding_hash, None);
    assert_eq!(lease_1.resume_epoch, 1);
    assert_eq!(
        read_resume_slot(&db, "bot-b01", "conv-b01"),
        (None, None, 1)
    );

    let rotated = db
        .complete_bot_chat_message_and_rotate_resume(
            &assistant_1,
            "answer 1",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-b01",
                expected_epoch: lease_1.resume_epoch,
                resume_token: "sess-tok-1",
                resume_binding_hash: "hash-1",
            }),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect("complete turn 1");
    assert!(rotated);
    assert_eq!(
        read_resume_slot(&db, "bot-b01", "conv-b01"),
        (
            Some("sess-tok-1".to_string()),
            Some("hash-1".to_string()),
            1
        )
    );

    let lease_2 = db
        .consume_bot_conversation_resume_token("bot-b01", "conv-b01")
        .expect("preclear turn 2");
    assert_eq!(lease_2.resume_token.as_deref(), Some("sess-tok-1"));
    assert_eq!(lease_2.resume_binding_hash.as_deref(), Some("hash-1"));
    assert_eq!(lease_2.resume_epoch, 2);
    assert_eq!(
        read_resume_slot(&db, "bot-b01", "conv-b01"),
        (None, None, 2)
    );

    let lease_3 = db
        .consume_bot_conversation_resume_token("bot-b01", "conv-b01")
        .expect("second consume sees empty slot");
    assert_eq!(lease_3.resume_token, None);
    assert_eq!(lease_3.resume_binding_hash, None);
    assert_eq!(lease_3.resume_epoch, 3);
}

#[test]
fn b02_failed_or_abandoned_turn_leaves_resume_token_null() {
    let db = setup_db_with_bot("bot-b02");
    let (assistant_1, _, _) = create_turn(&db, "bot-b02", "conv-b02", "turn 1");
    let lease_1 = db
        .consume_bot_conversation_resume_token("bot-b02", "conv-b02")
        .expect("preclear 1");
    assert!(
        db.complete_bot_chat_message_and_rotate_resume(
            &assistant_1,
            "ok 1",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-b02",
                expected_epoch: lease_1.resume_epoch,
                resume_token: "sess-tok-1",
                resume_binding_hash: "hash-1",
            }),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect("rotate 1")
    );

    let (assistant_2, _, _) = create_turn(&db, "bot-b02", "conv-b02", "turn 2");
    let lease_2 = db
        .consume_bot_conversation_resume_token("bot-b02", "conv-b02")
        .expect("preclear 2");
    assert_eq!(lease_2.resume_token.as_deref(), Some("sess-tok-1"));
    assert_eq!(
        read_resume_slot(&db, "bot-b02", "conv-b02"),
        (None, None, 2)
    );

    db.update_bot_chat_message_content_with_phase(
        &assistant_2,
        "실행 실패 · provider error",
        BotMessagePhase::Failed,
    )
    .expect("mark failed");
    assert_eq!(
        read_resume_slot(&db, "bot-b02", "conv-b02"),
        (None, None, 2)
    );

    let (assistant_3, _, _) = create_turn(&db, "bot-b02", "conv-b02", "turn 3");
    let _lease_3 = db
        .consume_bot_conversation_resume_token("bot-b02", "conv-b02")
        .expect("preclear 3");
    assert!(
        db.abandon_open_bot_message(&assistant_3, "실행 실패 · abandoned")
            .expect("abandon open message")
    );
    assert_eq!(
        read_resume_slot(&db, "bot-b02", "conv-b02"),
        (None, None, 3)
    );
}

#[test]
fn b03_failed_done_update_rolls_back_resume_rotation_atomically() {
    let db = setup_db_with_bot("bot-b03");
    let (assistant_1, _, _) = create_turn(&db, "bot-b03", "conv-b03", "turn 1");
    let lease_1 = db
        .consume_bot_conversation_resume_token("bot-b03", "conv-b03")
        .expect("preclear 1");

    db.update_bot_chat_message_content_with_phase(
        &assistant_1,
        "실행 실패 · already failed",
        BotMessagePhase::Failed,
    )
    .expect("fail message first");

    let err = db
        .complete_bot_chat_message_and_rotate_resume(
            &assistant_1,
            "late answer",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-b03",
                expected_epoch: lease_1.resume_epoch,
                resume_token: "must-not-write",
                resume_binding_hash: "must-not-write-hash",
            }),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect_err("done after failed must fail");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "bot_message_phase_conflict",
            ..
        }
    ));
    assert_eq!(
        read_resume_slot(&db, "bot-b03", "conv-b03"),
        (None, None, 1)
    );
}

#[test]
fn b04_stale_epoch_rotation_writes_zero_rows_and_preserves_newer_slot() {
    let db = setup_db_with_bot("bot-b04");
    let (assistant_1, _, _) = create_turn(&db, "bot-b04", "conv-b04", "turn 1");
    let lease_1 = db
        .consume_bot_conversation_resume_token("bot-b04", "conv-b04")
        .expect("preclear 1");
    assert_eq!(lease_1.resume_epoch, 1);

    let (assistant_2, _, _) = create_turn(&db, "bot-b04", "conv-b04", "turn 2");
    let lease_2 = db
        .consume_bot_conversation_resume_token("bot-b04", "conv-b04")
        .expect("preclear 2");
    assert_eq!(lease_2.resume_epoch, 2);

    assert!(
        db.complete_bot_chat_message_and_rotate_resume(
            &assistant_2,
            "newer answer",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-b04",
                expected_epoch: lease_2.resume_epoch,
                resume_token: "newer-tok-2",
                resume_binding_hash: "newer-hash-2",
            }),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect("rotate newer")
    );

    let stale_rotated = db
        .complete_bot_chat_message_and_rotate_resume(
            &assistant_1,
            "stale answer",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-b04",
                expected_epoch: lease_1.resume_epoch,
                resume_token: "stale-tok-1",
                resume_binding_hash: "stale-hash-1",
            }),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect("stale done commits message without clobbering slot");
    assert!(!stale_rotated);
    assert_eq!(
        read_resume_slot(&db, "bot-b04", "conv-b04"),
        (
            Some("newer-tok-2".to_string()),
            Some("newer-hash-2".to_string()),
            2
        )
    );
}

#[test]
fn b13_estop_blocks_preclear_without_touching_slot_and_blocks_done_rotation() {
    let db = setup_db_with_bot("bot-b13");
    let (assistant_1, _, _) = create_turn(&db, "bot-b13", "conv-b13", "turn 1");
    let lease_1 = db
        .consume_bot_conversation_resume_token("bot-b13", "conv-b13")
        .expect("preclear 1");
    assert!(
        db.complete_bot_chat_message_and_rotate_resume(
            &assistant_1,
            "answer 1",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-b13",
                expected_epoch: lease_1.resume_epoch,
                resume_token: "saved-tok-1",
                resume_binding_hash: "saved-hash-1",
            }),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect("rotate 1")
    );

    let (assistant_2, _, _) = create_turn(&db, "bot-b13", "conv-b13", "turn 2");
    db.set_estop(true).expect("enable estop");

    let preclear_err = db
        .consume_bot_conversation_resume_token("bot-b13", "conv-b13")
        .expect_err("estop must block preclear");
    assert!(matches!(
        preclear_err,
        DbError::Forbidden {
            code: "estop_active",
            ..
        }
    ));
    assert_eq!(
        read_resume_slot(&db, "bot-b13", "conv-b13"),
        (
            Some("saved-tok-1".to_string()),
            Some("saved-hash-1".to_string()),
            1
        )
    );

    let done_err = db
        .complete_bot_chat_message_and_rotate_resume(
            &assistant_2,
            "blocked answer",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-b13",
                expected_epoch: 1,
                resume_token: "blocked-tok-2",
                resume_binding_hash: "blocked-hash-2",
            }),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect_err("estop must block done+rotate");
    assert!(matches!(
        done_err,
        DbError::Forbidden {
            code: "estop_active",
            ..
        }
    ));
    assert_eq!(
        read_resume_slot(&db, "bot-b13", "conv-b13"),
        (
            Some("saved-tok-1".to_string()),
            Some("saved-hash-1".to_string()),
            1
        )
    );
}

#[test]
fn estop_toggled_on_then_off_refuses_done_and_rotation_for_pre_stop_turn() {
    let db = setup_db_with_bot("bot-epoch-stale");
    let captured_epoch = db.get_estop_epoch().expect("captured estop epoch");
    let (assistant, _, _) = create_turn(&db, "bot-epoch-stale", "conv-epoch-stale", "turn 1");
    let lease = db
        .consume_bot_conversation_resume_token("bot-epoch-stale", "conv-epoch-stale")
        .expect("preclear");

    db.set_estop(true).expect("enable estop");
    db.set_estop(false).expect("disable estop");
    let (estop_active, _, current_epoch) = db.get_estop_state().expect("estop state");
    assert!(!estop_active);
    assert_ne!(current_epoch, captured_epoch);

    let message_before = read_message_state(&db, &assistant);
    let slot_before = read_resume_slot(&db, "bot-epoch-stale", "conv-epoch-stale");
    let events_before = count_events(&db);
    assert_ne!(message_before.0, BotMessagePhase::Done.as_str());
    assert_eq!(slot_before, (None, None, lease.resume_epoch));

    let err = db
        .complete_bot_chat_message_and_rotate_resume(
            &assistant,
            "pre-stop answer",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-epoch-stale",
                expected_epoch: lease.resume_epoch,
                resume_token: "pre-stop-tok",
                resume_binding_hash: "pre-stop-hash",
            }),
            captured_epoch,
        )
        .expect_err("pre-stop turn must not complete after estop toggled on and off");
    assert!(matches!(
        err,
        DbError::Forbidden {
            code: "estop_active",
            ..
        }
    ));
    assert_eq!(read_message_state(&db, &assistant), message_before);
    assert_eq!(
        read_resume_slot(&db, "bot-epoch-stale", "conv-epoch-stale"),
        slot_before
    );
    assert_eq!(count_events(&db), events_before);
}

#[test]
fn current_estop_epoch_after_toggle_completes_done_and_rotates_resume() {
    let db = setup_db_with_bot("bot-epoch-current");
    let initial_epoch = db.get_estop_epoch().expect("initial estop epoch");
    db.set_estop(true).expect("enable estop");
    db.set_estop(false).expect("disable estop");
    let current_epoch = db.get_estop_epoch().expect("current estop epoch");
    assert_ne!(current_epoch, initial_epoch);

    let (assistant, _, _) = create_turn(&db, "bot-epoch-current", "conv-epoch-current", "turn 1");
    let lease = db
        .consume_bot_conversation_resume_token("bot-epoch-current", "conv-epoch-current")
        .expect("preclear");
    let events_before = count_events(&db);

    let rotated = db
        .complete_bot_chat_message_and_rotate_resume(
            &assistant,
            "post-stop answer",
            &[],
            Some(BotResumeRotation {
                conversation_id: "conv-epoch-current",
                expected_epoch: lease.resume_epoch,
                resume_token: "post-stop-tok",
                resume_binding_hash: "post-stop-hash",
            }),
            current_epoch,
        )
        .expect("turn with current estop epoch completes");
    assert!(rotated);
    let (phase, content, _) = read_message_state(&db, &assistant);
    assert_eq!(phase, BotMessagePhase::Done.as_str());
    assert_eq!(content, "post-stop answer");
    assert_eq!(
        read_resume_slot(&db, "bot-epoch-current", "conv-epoch-current"),
        (
            Some("post-stop-tok".to_string()),
            Some("post-stop-hash".to_string()),
            lease.resume_epoch
        )
    );
    assert_eq!(count_events(&db), events_before + 1);
}

#[test]
fn g6a_resume_fields_never_appear_in_debug_events_or_message_queries() {
    let db = setup_db_with_bot("bot-g6a");
    let (assistant_1, _, _) = create_turn(&db, "bot-g6a", "conv-g6a", "hello");
    let lease_1 = db
        .consume_bot_conversation_resume_token("bot-g6a", "conv-g6a")
        .expect("preclear");
    let secret_sentinel = "opaque-vendor-session-id-987654321";
    let hash_sentinel = "aabbccddeeff00112233445566778899";

    let rot = BotResumeRotation {
        conversation_id: "conv-g6a",
        expected_epoch: lease_1.resume_epoch,
        resume_token: secret_sentinel,
        resume_binding_hash: hash_sentinel,
    };
    let rot_debug = format!("{rot:?}");
    assert!(!rot_debug.contains(secret_sentinel), "{rot_debug}");
    assert!(!rot_debug.contains(hash_sentinel), "{rot_debug}");

    assert!(
        db.complete_bot_chat_message_and_rotate_resume(
            &assistant_1,
            "done reply",
            &[],
            Some(rot),
            db.get_estop_epoch().expect("estop epoch"),
        )
        .expect("complete")
    );

    let lease_2 = db
        .consume_bot_conversation_resume_token("bot-g6a", "conv-g6a")
        .expect("consume 2");
    let lease_debug = format!("{lease_2:?}");
    assert!(!lease_debug.contains(secret_sentinel), "{lease_debug}");
    assert!(!lease_debug.contains(hash_sentinel), "{lease_debug}");

    let legacy_json = serde_json::to_string(
        &db.list_bot_chat_messages("bot-g6a", Some("conv-g6a"))
            .expect("legacy messages"),
    )
    .expect("serialize legacy");
    let paged_json = serde_json::to_string(
        &db.list_bot_chat_messages_page("bot-g6a", Some("conv-g6a"), None, 20)
            .expect("paged messages"),
    )
    .expect("serialize paged");
    let events: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT payload FROM events")?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("read events");
    let events_blob = Value::Array(events.into_iter().map(Value::String).collect()).to_string();

    for surface in [&legacy_json, &paged_json, &events_blob] {
        assert!(
            !surface.contains(secret_sentinel),
            "leaked token: {surface}"
        );
        assert!(!surface.contains(hash_sentinel), "leaked hash: {surface}");
        assert!(!surface.contains("resume_token"), "leaked key: {surface}");
        assert!(!surface.contains("resumeToken"), "leaked key: {surface}");
        assert!(
            !surface.contains("resume_binding_hash"),
            "leaked key: {surface}"
        );
        assert!(
            !surface.contains("resumeBindingHash"),
            "leaked key: {surface}"
        );
        assert!(!surface.contains("resume_epoch"), "leaked key: {surface}");
        assert!(!surface.contains("resumeEpoch"), "leaked key: {surface}");
    }
}
