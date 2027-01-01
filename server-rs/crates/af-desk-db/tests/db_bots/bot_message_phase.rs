#![forbid(unsafe_code)]

use std::path::PathBuf;

use af_desk_db::rusqlite::params;
use af_desk_db::write_bots::HostChatTurnInput;
use af_desk_db::{BotMessagePhase, DbError, DeskDb};
use serde_json::{Value, json};

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn setup_db_with_bot(bot_id: &str) -> DeskDb {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.create_bot(&json!({
        "botId": bot_id,
        "displayName": "Phase Guard Bot",
        "role": "researcher"
    }))
    .expect("create bot");
    db
}

#[test]
fn bot_message_phase_enum_metadata_and_serde_contract() {
    let cases = [
        (BotMessagePhase::Pending, "pending", false, 0u8),
        (BotMessagePhase::Pass1, "pass1", false, 1u8),
        (BotMessagePhase::Pass2, "pass2", false, 2u8),
        (BotMessagePhase::Done, "done", true, 3u8),
        (BotMessagePhase::Failed, "failed", true, 3u8),
    ];
    for (phase, wire, expected_final, expected_rank) in cases {
        assert_eq!(phase.as_str(), wire);
        assert_eq!(phase.is_final(), expected_final);
        assert_eq!(phase.rank(), expected_rank);
        assert_eq!(BotMessagePhase::parse(wire), Some(phase));
        let encoded = serde_json::to_string(&phase).expect("serialize phase");
        assert_eq!(encoded, format!("\"{wire}\""));
        let decoded: BotMessagePhase = serde_json::from_str(&encoded).expect("deserialize phase");
        assert_eq!(decoded, phase);
    }
    assert!(BotMessagePhase::Pending.rank() < BotMessagePhase::Pass1.rank());
    assert!(BotMessagePhase::Pass1.rank() < BotMessagePhase::Pass2.rank());
    assert!(BotMessagePhase::Pass2.rank() < BotMessagePhase::Done.rank());
    assert!(BotMessagePhase::Pass2.rank() < BotMessagePhase::Failed.rank());
    assert_eq!(BotMessagePhase::parse("unknown"), None);
}

#[test]
fn a01_a04_placeholder_is_pending_and_monotonic_lifecycle_updates_phase_and_is_final() {
    let db = setup_db_with_bot("bot-phase-a01");
    let turn = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-phase-a01",
            &json!({
                "conversationId": "conv-a01",
                "clientMessageId": "cmid-a01",
                "content": "Run deep drill"
            }),
            Some("1단계 심화 프롬프트 재작성 중…"),
        )
        .expect("create turn");

    assert_eq!(turn["userMessage"]["phase"], "done");
    assert_eq!(turn["userMessage"]["isFinal"], true);
    assert_eq!(turn["assistantMessage"]["phase"], "pending");
    assert_eq!(turn["assistantMessage"]["isFinal"], false);

    let assistant_id = turn["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant message id")
        .to_string();

    let assert_row_phase = |expected_phase: &str, expected_final: bool, expected_rev: i64| {
        let legacy = db
            .list_bot_chat_messages("bot-phase-a01", Some("conv-a01"))
            .expect("list legacy");
        let legacy_row = legacy
            .iter()
            .find(|m| m["messageId"].as_str() == Some(&assistant_id))
            .expect("legacy assistant row");
        assert_eq!(legacy_row["phase"], expected_phase);
        assert_eq!(legacy_row["isFinal"], expected_final);
        assert_eq!(legacy_row["contentRevision"], expected_rev);

        let paged = db
            .list_bot_chat_messages_page("bot-phase-a01", Some("conv-a01"), None, 10)
            .expect("list paged");
        let paged_row = paged["messages"]
            .as_array()
            .expect("paged array")
            .iter()
            .find(|m| m["messageId"].as_str() == Some(&assistant_id))
            .expect("paged assistant row");
        assert_eq!(paged_row["phase"], expected_phase);
        assert_eq!(paged_row["isFinal"], expected_final);
        assert_eq!(paged_row["contentRevision"], expected_rev);
    };

    assert_row_phase("pending", false, 0);

    db.update_bot_chat_message_content_with_phase(
        &assistant_id,
        "1단계 진행",
        BotMessagePhase::Pass1,
    )
    .expect("pending -> pass1");
    assert_row_phase("pass1", false, 1);

    db.update_bot_chat_message_content_with_phase(
        &assistant_id,
        "2단계 진행",
        BotMessagePhase::Pass2,
    )
    .expect("pass1 -> pass2");
    assert_row_phase("pass2", false, 2);

    db.update_bot_chat_message_content_with_phase(
        &assistant_id,
        "최종 답변",
        BotMessagePhase::Done,
    )
    .expect("pass2 -> done");
    assert_row_phase("done", true, 3);

    let events: Vec<Value> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT payload FROM events WHERE type = 'bot.chat.message' ORDER BY seq ASC",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows
                .into_iter()
                .filter_map(|raw| serde_json::from_str::<Value>(&raw).ok())
                .collect())
        })
        .expect("query bot.chat.message events");
    assert_eq!(events.len(), 4);
    assert_eq!(events[0]["messageId"], turn["userMessage"]["messageId"]);
    assert!(events[0].get("phase").is_none());
    assert!(events[0].get("isFinal").is_none());
    assert_eq!(events[1]["phase"], "pass1");
    assert_eq!(events[1]["isFinal"], false);
    assert_eq!(events[2]["phase"], "pass2");
    assert_eq!(events[2]["isFinal"], false);
    assert_eq!(events[3]["phase"], "done");
    assert_eq!(events[3]["isFinal"], true);
}

#[test]
fn a02_a03_terminal_immutability_and_rank_regression_return_conflict_and_trigger_aborts() {
    let db = setup_db_with_bot("bot-phase-guard");
    let turn = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-phase-guard",
            &json!({
                "conversationId": "conv-guard",
                "content": "Guard check"
            }),
            Some("생각 중…"),
        )
        .expect("create turn");
    let assistant_id = turn["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant id")
        .to_string();

    db.update_bot_chat_message_content_with_phase(&assistant_id, "pass1", BotMessagePhase::Pass1)
        .expect("pending -> pass1");

    let reg_pending = db
        .update_bot_chat_message_content_with_phase(
            &assistant_id,
            "regressed to pending",
            BotMessagePhase::Pending,
        )
        .expect_err("pass1 -> pending must fail");
    assert!(matches!(
        reg_pending,
        DbError::Conflict {
            code: "bot_message_phase_conflict",
            ..
        }
    ));

    db.update_bot_chat_message_content_with_phase(&assistant_id, "pass2", BotMessagePhase::Pass2)
        .expect("pass1 -> pass2");

    let reg_pass1 = db
        .update_bot_chat_message_content_with_phase(
            &assistant_id,
            "regressed to pass1",
            BotMessagePhase::Pass1,
        )
        .expect_err("pass2 -> pass1 must fail");
    assert!(matches!(
        reg_pass1,
        DbError::Conflict {
            code: "bot_message_phase_conflict",
            ..
        }
    ));

    db.update_bot_chat_message_content_with_phase(&assistant_id, "final", BotMessagePhase::Done)
        .expect("pass2 -> done");

    let event_count_before: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'bot.chat.message'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count events before conflict");

    for next_phase in [
        BotMessagePhase::Pending,
        BotMessagePhase::Pass1,
        BotMessagePhase::Pass2,
        BotMessagePhase::Done,
        BotMessagePhase::Failed,
    ] {
        let err = db
            .update_bot_chat_message_content_with_phase(&assistant_id, "overwrite", next_phase)
            .expect_err("terminal done cannot be overwritten");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "bot_message_phase_conflict",
                ..
            }
        ));
    }

    let event_count_after: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'bot.chat.message'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count events after conflict");
    assert_eq!(
        event_count_after, event_count_before,
        "rejected phase conflicts must not emit bot.chat.message events"
    );

    let trigger_err = db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_chat_messages SET phase = 'pending' WHERE message_id = ?1",
                [&assistant_id],
            )?;
            Ok(())
        })
        .expect_err("SQLite trigger must abort direct done -> pending update");
    assert!(
        trigger_err
            .to_string()
            .contains("bot_message_phase_terminal"),
        "expected bot_message_phase_terminal trigger error, got: {trigger_err}"
    );

    let failed_turn = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-phase-guard",
            &json!({
                "conversationId": "conv-guard",
                "content": "Failed branch"
            }),
            Some("생각 중…"),
        )
        .expect("create second turn");
    let failed_id = failed_turn["assistantMessage"]["messageId"]
        .as_str()
        .expect("failed assistant id")
        .to_string();
    db.update_bot_chat_message_content_with_phase(&failed_id, "실행 실패", BotMessagePhase::Failed)
        .expect("pending -> failed");

    for next_phase in [
        BotMessagePhase::Pending,
        BotMessagePhase::Pass1,
        BotMessagePhase::Pass2,
        BotMessagePhase::Done,
        BotMessagePhase::Failed,
    ] {
        let err = db
            .update_bot_chat_message_content_with_phase(&failed_id, "overwrite", next_phase)
            .expect_err("terminal failed cannot be overwritten");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "bot_message_phase_conflict",
                ..
            }
        ));
    }

    let failed_trigger_err = db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_chat_messages SET phase = 'done' WHERE message_id = ?1",
                [&failed_id],
            )?;
            Ok(())
        })
        .expect_err("SQLite trigger must abort direct failed -> done update");
    assert!(
        failed_trigger_err
            .to_string()
            .contains("bot_message_phase_terminal"),
        "expected bot_message_phase_terminal trigger error, got: {failed_trigger_err}"
    );
}

#[test]
fn a06_boot_reconcile_marks_open_assistant_rows_failed_and_preserves_terminal_rows() {
    let db = setup_db_with_bot("bot-boot-rec");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-rec', 'bot-boot-rec', 'Reconcile', 1000, 1000)",
            [],
        )?;
        let rows = [
            ("m-user", 1, "user", "hello", "done", None),
            ("m-pend", 2, "assistant", "생각 중…", "pending", None),
            ("m-p1", 3, "assistant", "1단계 진행", "pass1", None),
            ("m-p2", 4, "assistant", "1단계 분석 결과\n실행 중…", "pass2", None),
            ("m-done", 5, "assistant", "완료 답변", "done", None),
            (
                "m-fail",
                6,
                "assistant",
                "이전 실패",
                "failed",
                Some("existing_fail"),
            ),
        ];
        for (mid, seq, role, content, phase, reason) in rows {
            conn.execute(
                "INSERT INTO bot_chat_messages
                 (message_id, conversation_id, bot_id, seq, role, content, phase, reason_code, created_at)
                 VALUES (?1, 'conv-rec', 'bot-boot-rec', ?2, ?3, ?4, ?5, ?6, ?7)",
                params![mid, seq, role, content, phase, reason, 1000 + seq],
            )?;
        }
        Ok(())
    })
    .expect("seed reconcile rows");

    let count = db
        .reconcile_orphaned_bot_messages_on_boot()
        .expect("boot reconcile");
    assert_eq!(count, 3);

    let second = db
        .reconcile_orphaned_bot_messages_on_boot()
        .expect("idempotent second reconcile");
    assert_eq!(second, 0);

    let messages = db
        .list_bot_chat_messages("bot-boot-rec", Some("conv-rec"))
        .expect("list after reconcile");
    let find = |id: &str| {
        messages
            .iter()
            .find(|m| m["messageId"].as_str() == Some(id))
            .expect("find message")
    };

    assert_eq!(find("m-user")["phase"], "done");
    assert_eq!(find("m-user")["contentRevision"], 0);

    assert_eq!(find("m-pend")["phase"], "failed");
    assert_eq!(find("m-pend")["isFinal"], true);
    assert_eq!(find("m-pend")["reasonCode"], "orphaned_on_boot");
    assert_eq!(
        find("m-pend")["content"],
        "실행 실패 · 서버 재시작으로 중단됨"
    );
    assert_eq!(find("m-pend")["contentRevision"], 1);

    assert_eq!(find("m-p1")["phase"], "failed");
    assert_eq!(find("m-p1")["reasonCode"], "orphaned_on_boot");
    assert_eq!(find("m-p1")["content"], "1단계 진행");
    assert_eq!(find("m-p1")["contentRevision"], 1);

    assert_eq!(find("m-p2")["phase"], "failed");
    assert_eq!(find("m-p2")["reasonCode"], "orphaned_on_boot");
    assert_eq!(find("m-p2")["content"], "1단계 분석 결과\n실행 중…");
    assert_eq!(find("m-p2")["contentRevision"], 1);

    assert_eq!(find("m-done")["phase"], "done");
    assert_eq!(find("m-done")["reasonCode"], Value::Null);
    assert_eq!(find("m-done")["contentRevision"], 0);

    assert_eq!(find("m-fail")["phase"], "failed");
    assert_eq!(find("m-fail")["reasonCode"], "existing_fail");
    assert_eq!(find("m-fail")["contentRevision"], 0);
}

#[test]
fn a07_a08_host_controlled_turn_sets_done_and_paged_history_always_returns_effective_conversation_id()
 {
    let db = setup_db_with_bot("bot-conv-eff");

    let empty_page = db
        .list_bot_chat_messages_page("bot-conv-eff", None, None, 20)
        .expect("paged empty");
    assert_eq!(empty_page["conversationId"], "conv-bot-conv-eff");

    let host_resp = db
        .persist_host_controlled_chat_turn(HostChatTurnInput {
            bot_id: "bot-conv-eff",
            conversation_id: "conv-custom-88",
            client_message_id: Some("cmid-host-88"),
            title: Some("Host Turn"),
            user_content: "Question",
            assistant_content: "Completed Answer",
            tool_events: &[],
        })
        .expect("persist host turn");
    assert_eq!(host_resp["userMessage"]["conversationId"], "conv-custom-88");
    assert_eq!(host_resp["userMessage"]["botId"], "bot-conv-eff");
    assert!(host_resp["userMessage"]["createdAt"].as_i64().unwrap_or(0) > 0);
    assert_eq!(host_resp["userMessage"]["contentRevision"], 0);
    assert_eq!(host_resp["userMessage"]["phase"], "done");
    assert_eq!(host_resp["userMessage"]["isFinal"], true);
    assert_eq!(
        host_resp["assistantMessage"]["conversationId"],
        "conv-custom-88"
    );
    assert_eq!(host_resp["assistantMessage"]["botId"], "bot-conv-eff");
    assert!(
        host_resp["assistantMessage"]["createdAt"]
            .as_i64()
            .unwrap_or(0)
            > 0
    );
    assert_eq!(host_resp["assistantMessage"]["contentRevision"], 0);
    assert_eq!(host_resp["assistantMessage"]["phase"], "done");
    assert_eq!(host_resp["assistantMessage"]["isFinal"], true);

    let paged_without_filter = db
        .list_bot_chat_messages_page("bot-conv-eff", None, None, 20)
        .expect("paged without filter");
    assert_eq!(paged_without_filter["conversationId"], "conv-custom-88");
    let msgs = paged_without_filter["messages"].as_array().expect("msgs");
    assert_eq!(msgs.len(), 2);
    for msg in msgs {
        assert_eq!(msg["conversationId"], "conv-custom-88");
        assert_eq!(msg["phase"], "done");
        assert_eq!(msg["isFinal"], true);
    }

    db.persist_host_controlled_chat_turn(HostChatTurnInput {
        bot_id: "bot-conv-eff",
        conversation_id: "conv-newer-99",
        client_message_id: Some("cmid-host-99"),
        title: Some("Newer Turn"),
        user_content: "Newer Q",
        assistant_content: "Newer A",
        tool_events: &[],
    })
    .expect("persist newer conversation turn");

    let latest_only = db
        .list_bot_chat_messages_page("bot-conv-eff", None, None, 20)
        .expect("paged without filter selects latest conversation exclusively");
    assert_eq!(latest_only["conversationId"], "conv-newer-99");
    let latest_msgs = latest_only["messages"].as_array().expect("latest msgs");
    assert_eq!(latest_msgs.len(), 2);
    assert!(
        latest_msgs
            .iter()
            .all(|m| m["conversationId"] == "conv-newer-99"),
        "unfiltered paged history must not mix rows from older conversations"
    );

    let dup_lookup = db
        .lookup_bot_chat_turn_duplicate("bot-conv-eff", "cmid-host-88")
        .expect("dup lookup")
        .expect("found dup");
    assert_eq!(
        dup_lookup["userMessage"]["conversationId"],
        "conv-custom-88"
    );
    assert_eq!(dup_lookup["userMessage"]["botId"], "bot-conv-eff");
    assert!(dup_lookup["userMessage"]["createdAt"].as_i64().unwrap_or(0) > 0);
    assert_eq!(dup_lookup["userMessage"]["contentRevision"], 0);
    assert_eq!(dup_lookup["userMessage"]["phase"], "done");
    assert_eq!(dup_lookup["userMessage"]["isFinal"], true);
    assert_eq!(
        dup_lookup["assistantMessage"]["conversationId"],
        "conv-custom-88"
    );
    assert_eq!(dup_lookup["assistantMessage"]["botId"], "bot-conv-eff");
    assert!(
        dup_lookup["assistantMessage"]["createdAt"]
            .as_i64()
            .unwrap_or(0)
            > 0
    );
    assert_eq!(dup_lookup["assistantMessage"]["contentRevision"], 0);
    assert_eq!(dup_lookup["assistantMessage"]["phase"], "done");
    assert_eq!(dup_lookup["assistantMessage"]["isFinal"], true);
}

#[test]
fn bot_delete_conversation_advances_default_and_preserves_tombstone() {
    let db = setup_db_with_bot("bot-del-unit");
    db.create_bot(&json!({
        "botId": "bot-del-other",
        "slug": "bot-del-other",
        "displayName": "Other Bot",
        "role": "assistant"
    }))
    .expect("create other bot");

    assert_eq!(
        db.resolve_default_bot_conversation_id("bot-del-unit")
            .expect("initial default"),
        "conv-bot-del-unit"
    );

    let first = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-del-unit",
            &json!({ "content": "turn 1" }),
            Some("pending 1"),
        )
        .expect("send turn 1");
    assert_eq!(first["conversationId"], "conv-bot-del-unit");

    db.enqueue_bot_conversation_purge("bot-del-unit", "conv-bot-del-unit")
        .expect("delete default conversation");

    let explicit_deleted_err = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-del-unit",
            &json!({
                "conversationId": "conv-bot-del-unit",
                "content": "reuse deleted"
            }),
            None,
        )
        .expect_err("explicit reuse of deleted conv must fail");
    assert!(matches!(
        explicit_deleted_err,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));

    let notice_deleted_err = db
        .append_bot_chat_notice_message(
            "bot-del-unit",
            Some("conv-bot-del-unit"),
            "explicit notice",
            None,
            None,
        )
        .expect_err("explicit notice to deleted conv must fail");
    assert!(matches!(
        notice_deleted_err,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));

    assert_eq!(
        db.resolve_default_bot_conversation_id("bot-del-unit")
            .expect("post-delete default"),
        "conv-bot-del-unit-2"
    );
    assert!(
        db.bot_owns_conversation("bot-del-unit", "conv-bot-del-unit-2")
            .expect("owns next default conv")
    );

    let eff_before_resend = db
        .list_bot_chat_messages_effective("bot-del-unit", None)
        .expect("effective before resend");
    assert_eq!(eff_before_resend["conversationId"], "conv-bot-del-unit-2");
    assert_eq!(
        eff_before_resend["messages"]
            .as_array()
            .expect("messages")
            .len(),
        0
    );

    let page_before_resend = db
        .list_bot_chat_messages_page("bot-del-unit", None, None, 20)
        .expect("page before resend");
    assert_eq!(page_before_resend["conversationId"], "conv-bot-del-unit-2");
    assert_eq!(
        page_before_resend["messages"]
            .as_array()
            .expect("messages")
            .len(),
        0
    );

    let second = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-del-unit",
            &json!({ "content": "turn 2" }),
            Some("pending 2"),
        )
        .expect("resend without conversationId succeeds");
    assert_eq!(second["conversationId"], "conv-bot-del-unit-2");

    let third = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-del-unit",
            &json!({ "content": "turn 3" }),
            Some("pending 3"),
        )
        .expect("follow-up without conversationId continues active default");
    assert_eq!(third["conversationId"], "conv-bot-del-unit-2");

    loop {
        let out = db.run_history_purge_batch(50).expect("purge batch");
        if out.deleted_rows == 0 && out.jobs_completed == 0 {
            break;
        }
    }
    let purge_done: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT done FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = 'conv-bot-del-unit'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("history_purge done flag");
    assert_eq!(purge_done, 1);

    let explicit_after_purge_done = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-del-unit",
            &json!({
                "conversationId": "conv-bot-del-unit",
                "content": "reuse after done=1"
            }),
            None,
        )
        .expect_err("explicit reuse after purge done=1 must still fail");
    assert!(matches!(
        explicit_after_purge_done,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));

    db.upsert_bot_chat_turn_with_initial_content(
        "bot-del-other",
        &json!({
            "conversationId": "conv-bot-del-unit-3",
            "content": "foreign bot occupies slot 3"
        }),
        None,
    )
    .expect("foreign bot claims conv-bot-del-unit-3");

    db.enqueue_bot_conversation_purge("bot-del-unit", "conv-bot-del-unit-2")
        .expect("delete second conversation");

    let fourth = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-del-unit",
            &json!({ "content": "turn 4" }),
            Some("pending 4"),
        )
        .expect("skips purged slot 2 and foreign slot 3");
    assert_eq!(fourth["conversationId"], "conv-bot-del-unit-4");

    let implicit_notice = db
        .append_bot_chat_notice_message("bot-del-unit", None, "implicit notice", None, None)
        .expect("implicit delegation notice lands in active default");
    assert_eq!(implicit_notice["conversationId"], "conv-bot-del-unit-4");

    let page_after = db
        .list_bot_chat_messages_page("bot-del-unit", None, None, 20)
        .expect("page after second delete");
    assert_eq!(page_after["conversationId"], "conv-bot-del-unit-4");
    assert_eq!(
        page_after["messages"].as_array().expect("messages").len(),
        3
    );
}

fn open_test_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open test db")
}

fn seed_bot_with_provider(db: &DeskDb, bot_id: &str, provider: &str) {
    db.create_bot(&json!({
        "botId": bot_id,
        "displayName": bot_id,
        "role": "researcher",
        "harness": provider,
    }))
    .expect("create bot");
}

fn seed_direct_api_reservation(db: &DeskDb, bot_id: &str, turn_id: &str, status: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO direct_api_budgets (bot_id, cap_micro_usd, active, budget_locked, revision, updated_at)
             VALUES (?1, 100000, 1, 0, 1, '2027-01-02T00:00:00Z')",
            [bot_id],
        )?;
        let (release_reason, actual_micro_usd, tokens): (Option<&str>, Option<i64>, Option<i64>) =
            match status {
                "RELEASED" => (Some("never_attempted"), None, None),
                "SETTLED" => (None, Some(10), Some(1)),
                _ => (None, None, None),
            };
        conn.execute(
            "INSERT INTO direct_api_call_reservations
             (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation,
              estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason,
              input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at)
             VALUES (?1, ?2, 0, 'anthropic-messages', 'test-model', 'acct-1', 1, 1,
                     0, 1, 100, ?3, ?4, ?5,
                     ?6, ?6, ?6, ?6, ?6, '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z')",
            params![bot_id, turn_id, actual_micro_usd, status, release_reason, tokens],
        )?;
        Ok(())
    })
    .expect("seed direct api reservation");
}

#[test]
fn bot_restart_continue_preserves_external_mcp_marker_on_overwrite() {
    let db = open_test_db();
    seed_bot_with_provider(&db, "bot-mcp-preserve", "claude");
    let created = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-mcp-preserve",
            &json!({ "conversationId": "conv-mcp-preserve", "content": "check external" }),
            Some("pending"),
        )
        .expect("create turn");
    let mid = created["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");

    db.record_bot_message_external_mcp_attached(mid, &["github_write".to_string()])
        .expect("record external mcp");
    db.update_bot_chat_message_content_with_phase_and_tool_events(
        mid,
        "updated progress",
        BotMessagePhase::Pass1,
        &[json!({ "type": "tool_call", "name": "read_file" })],
    )
    .expect("overwrite tool events");

    let raw: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT tool_events_json FROM bot_chat_messages WHERE message_id = ?1",
                [mid],
                |r| r.get(0),
            )?)
        })
        .expect("read tool_events_json");
    assert!(
        af_desk_db::bot_restart_continue::tool_events_have_mutating_external_mcp(Some(&raw))
            .expect("parse marker"),
        "external MCP marker must survive overwrite: {raw}"
    );
    let parsed: Value = serde_json::from_str(&raw).expect("valid json");
    let arr = parsed.as_array().expect("array");
    assert!(arr.iter().any(|e| e["name"] == "read_file"), "{raw}");

    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile");
    let (phase, reason): (String, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT phase, reason_code FROM bot_chat_messages WHERE message_id = ?1",
                [mid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("read message");
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("external_effect"));
    assert!(
        db.next_bot_restart_continue_except(&[])
            .expect("next")
            .is_none()
    );
}

#[test]
fn bot_restart_continue_direct_api_and_side_effect_intents_block_resume() {
    let db = open_test_db();
    for (suffix, status, should_resume) in [
        ("settled", "SETTLED", false),
        ("reserved", "RESERVED", false),
        ("unknown", "UNKNOWN_OUTCOME", false),
        ("released", "RELEASED", true),
    ] {
        let bot_id = format!("bot-api-{suffix}");
        seed_bot_with_provider(&db, &bot_id, "codex");
        let created = db
            .upsert_bot_chat_turn_with_initial_content(
                &bot_id,
                &json!({ "conversationId": format!("conv-api-{suffix}"), "content": "hi" }),
                Some("pending"),
            )
            .expect("create turn");
        let mid = created["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid");
        db.save_bot_turn_resume_meta(mid, &json!({ "unsupported": false }))
            .expect("save resume meta");
        seed_direct_api_reservation(&db, &bot_id, mid, status);
        db.reconcile_orphaned_bot_messages_on_boot()
            .expect("reconcile");
        let (state, reason): (String, Option<String>) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT state, reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                    [mid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .expect("read restart row");
        if should_resume {
            assert_eq!(state, "pending", "{status}");
            assert_eq!(reason, None, "{status}");
            db.close_all_bot_restart_continues(
                af_desk_db::bot_restart_continue::BotRestartContinueReason::SettingOff,
            )
            .expect("clear");
        } else {
            assert_eq!(state, "closed", "{status}");
            assert_eq!(reason.as_deref(), Some("external_effect"), "{status}");
        }
    }

    seed_bot_with_provider(&db, "bot-intent-se", "agy");
    let created = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-intent-se",
            &json!({ "conversationId": "conv-intent-se", "content": "send email" }),
            Some("pending"),
        )
        .expect("create turn");
    let mid = created["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    let run = db
        .create_bot_run(
            "bot-intent-se",
            &json!({ "domain": "custom", "state": "RUNNING" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create run");
    let run_id = run["runId"].as_str().expect("run id");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state)
             VALUES ('step-se-1', ?1, 2, 'tool', 'send', 1, 'executing')",
            [run_id],
        )?;
        conn.execute(
            "INSERT INTO bot_tool_intents
             (call_id, bot_id, turn_key, slot, step_id, tool_name, action_class, route,
              schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at)
             VALUES ('call-se-1', 'bot-intent-se', ?1, 0, 'step-se-1', 'mail.send', 'send', 'host',
                     ?2, ?2, 1, 1, 1000)",
            params![mid, "a".repeat(64)],
        )?;
        Ok(())
    })
    .expect("seed side effect intent");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile");
    let reason: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT reason_code FROM bot_chat_messages WHERE message_id = ?1",
                [mid],
                |r| r.get(0),
            )?)
        })
        .expect("read reason");
    assert_eq!(reason, "external_effect");
}

#[test]
fn bot_restart_continue_routine_done_and_preexisting_failed_close_without_resume_or_notice() {
    let db = open_test_db();
    seed_bot_with_provider(&db, "bot-rt-sync", "grok");
    for suffix in ["done", "failed", "wf-cancel"] {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_watch_cursors
                 (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json,
                  consecutive_errors, watch_disabled, updated_at)
                 VALUES (?1, 'bot-rt-sync', ?2, 0, 0, '{}', 0, 0, 1000)",
                params![format!("w-{suffix}"), format!("bot-rt-sync:rt-{suffix}")],
            )?;
            Ok(())
        })
        .expect("seed routine");
    }

    let make_routine_pair = |suffix: &str, msg_phase: &str, msg_reason: Option<&str>| {
        let rid = format!("bot-rt-sync:rt-{suffix}");
        let run = db
            .create_bot_run(
                "bot-rt-sync",
                &json!({ "domain": "custom", "routineId": rid, "state": "RUNNING" }),
                af_desk_db::UsageInitiatorKind::OwnerRoutine,
            )
            .expect("create run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        let created = db
            .upsert_bot_chat_turn_with_initial_content(
                "bot-rt-sync",
                &json!({
                    "conversationId": format!("conv-rt-{suffix}"),
                    "clientMessageId": format!("routine:{rid}:{run_id}"),
                    "content": format!("run {suffix}"),
                }),
                Some("running"),
            )
            .expect("create routine message");
        let mid = created["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid")
            .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_chat_messages SET phase = ?2, reason_code = ?3 WHERE message_id = ?1",
                params![mid, msg_phase, msg_reason],
            )?;
            Ok(())
        })
        .expect("set phase");
        run_id
    };

    let done_run = make_routine_pair("done", "done", None);
    let failed_run = make_routine_pair("failed", "failed", Some("cli_error"));
    let wf_run = make_routine_pair("wf-cancel", "pending", None);
    let sha = "b".repeat(64);
    let wf_state = json!({
        "botRunId": wf_run,
        "routineId": "bot-rt-sync:rt-wf-cancel",
        "workflowId": "wf-c",
    })
    .to_string();
    let wf_state_sha = af_desk_db::write::sha256_lower_hex(wf_state.as_bytes());
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_version, definition_sha256, bot_id, status, step_count, completed_steps, current_step_index, state_seq, state_json, state_sha256, taint, authority_ceiling, policy_epoch, created_at, updated_at)
             VALUES ('wfr-c', 'wf-c', 1, ?1, 'bot-rt-sync', 'CANCELLED', 1, 0, 0, 2, ?2, ?3, 0, 1, 1, 1000, 1000)",
            params![sha, wf_state, wf_state_sha],
        )?;
        let payload = json!({
            "runId": wf_run,
            "botId": "bot-rt-sync",
            "routineId": "bot-rt-sync:rt-wf-cancel",
            "workflowId": "wf-c",
            "workflowRunId": "wfr-c",
            "state": "RUNNING"
        });
        let p_str = payload.to_string();
        let genesis = "0".repeat(64);
        let ev_sha = af_desk_db::write_bots::compute_bot_run_event_sha256(
            &genesis,
            1,
            "bot.run.started",
            &p_str,
            1000,
        );
        conn.execute(
            "UPDATE bot_run_events SET payload_json = ?2, sha256 = ?3, at = 1000 WHERE run_id = ?1 AND seq = 1",
            params![wf_run, p_str, ev_sha],
        )?;
        Ok(())
    })
    .expect("seed cancelled workflow");

    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile routines");
    assert_eq!(
        db.get_bot_run_state(&done_run).unwrap().as_deref(),
        Some("DONE")
    );
    assert_eq!(
        db.get_bot_run_state(&failed_run).unwrap().as_deref(),
        Some("FAILED")
    );
    assert_eq!(
        db.get_bot_run_state(&wf_run).unwrap().as_deref(),
        Some("CANCELLED")
    );
    let resumed_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM bot_runs WHERE resumed_from IN (?1, ?2, ?3)",
                params![done_run, failed_run, wf_run],
                |r| r.get(0),
            )?)
        })
        .expect("resumed count");
    assert_eq!(resumed_count, 0);
    let notice_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM inbox_items WHERE kind = 'run_failed'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("notice count");
    assert_eq!(notice_count, 0);
    let _ = wf_run;
}

#[test]
fn bot_restart_continue_start_limit_prefix_isolation_and_stop_guards() {
    let db = open_test_db();
    seed_bot_with_provider(&db, "bot-lim", "claude");
    let created = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-lim",
            &json!({ "conversationId": "conv-lim", "content": "repeat me" }),
            Some("pending"),
        )
        .expect("create turn");
    let mut current_mid = created["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid")
        .to_string();

    for step in 0..3 {
        db.save_bot_turn_resume_meta(&current_mid, &json!({ "unsupported": false }))
            .expect("save resume meta");
        db.reconcile_orphaned_bot_messages_on_boot()
            .expect("reconcile");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_restart_continues SET created_at_ms = created_at_ms - 600000 WHERE kind = 'bot_message' AND cut_id = ?1",
                [&current_mid],
            )?;
            Ok(())
        })
        .expect("age row past 5 minutes");
        let claimed = db
            .claim_bot_message_continue(&current_mid, "retrying")
            .unwrap_or_else(|e| panic!("step {step} should claim: {e}"));
        current_mid = claimed.new_message_id;
    }

    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("4th reconcile");
    let (state, reason): (String, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state, reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [&current_mid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("read 4th row");
    assert_eq!(state, "closed");
    assert_eq!(reason.as_deref(), Some("start_limit"));

    seed_bot_with_provider(&db, "bot-pfx", "codex");
    let c2 = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-pfx",
            &json!({ "conversationId": "conv-pfx", "content": "hello" }),
            Some("pending"),
        )
        .expect("create turn");
    let mid_cut = c2["assistantMessage"]["messageId"].as_str().expect("mid");
    db.save_bot_turn_resume_meta(mid_cut, &json!({ "unsupported": false }))
        .expect("save resume meta");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, unverified_at, created_at, updated_at)
             VALUES ('conv-pfx', 'other-msg:direct', 99991, 99991, '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed unrelated unverified row");
    assert_eq!(
        db.check_bot_restart_continue(
            af_desk_db::bot_restart_continue::BotRestartKind::BotMessage,
            mid_cut
        )
        .expect("check with unrelated row"),
        af_desk_db::bot_restart_continue::BotRestartContinueCheck::Ready
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, unverified_at, created_at, updated_at)
             VALUES ('conv-pfx', ?1, 99992, 99992, '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z')",
            [format!("{mid_cut}:pass1")],
        )?;
        Ok(())
    })
    .expect("seed matching unverified row");
    assert_eq!(
        db.check_bot_restart_continue(
            af_desk_db::bot_restart_continue::BotRestartKind::BotMessage,
            mid_cut
        )
        .expect("check with matching row"),
        af_desk_db::bot_restart_continue::BotRestartContinueCheck::Held
    );
}

#[test]
fn bot_restart_continue_round2_guards() {
    let db = open_test_db();
    seed_bot_with_provider(&db, "bot-r2", "claude");

    let created = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r2",
            &json!({ "conversationId": "conv-r2-ev", "content": "emit pending event" }),
            Some("생각 중…"),
        )
        .expect("create turn");
    let mid = created["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid")
        .to_string();
    db.save_bot_turn_resume_meta(&mid, &json!({ "unsupported": false }))
        .expect("save resume meta");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile");
    let claimed = db
        .claim_bot_message_continue(&mid, "생각 중…")
        .expect("claim");
    let is_final: Option<i64> = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT json_extract(payload, '$.isFinal') FROM events \
                 WHERE type = 'bot.chat.message' \
                   AND json_extract(payload, '$.messageId') = ?1 \
                 ORDER BY seq DESC LIMIT 1",
                [&claimed.new_message_id],
                |r| r.get(0),
            )?)
        })
        .expect("read isFinal");
    assert_eq!(
        is_final,
        Some(0),
        "pending resumed bot.chat.message event must set isFinal = false"
    );

    let err = db
        .record_bot_message_external_mcp_attached("missing-msg-id", &["srv".to_string()])
        .expect_err("missing message must fail closed");
    assert!(matches!(
        err,
        af_desk_db::DbError::NotFound {
            code: "bot_chat_message_not_found",
            ..
        }
    ));

    let impr_rev = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r2",
            &json!({
                "conversationId": "conv-r2-impr",
                "clientMessageId": "impr:rev:r1",
                "content": "review",
            }),
            Some("생각 중…"),
        )
        .expect("impr rev");
    let impr_mid = impr_rev["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile impr");
    let impr_rows: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [impr_mid],
                |r| r.get(0),
            )?)
        })
        .expect("impr rows");
    assert_eq!(impr_rows, 0);

    let meta_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r2",
            &json!({ "conversationId": "conv-r2-meta", "content": "with attachment" }),
            Some("생각 중…"),
        )
        .expect("meta msg");
    let meta_mid = meta_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    db.save_bot_turn_resume_meta(meta_mid, &json!({ "unsupported": true }))
        .expect("save unsupported meta");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile meta");
    let meta_reason: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [meta_mid],
                |r| r.get(0),
            )?)
        })
        .expect("meta reason");
    assert_eq!(meta_reason, "unavailable");

    seed_bot_with_provider(&db, "bot-r2-direct", "claude");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref)
             VALUES ('bind-r2-api', 'openai-responses', 'm1', 'vault_ref', 'vault:provider.x.apiKey')",
            [],
        )?;
        conn.execute(
            "UPDATE bots SET binding_id = 'bind-r2-api' WHERE bot_id = 'bot-r2-direct'",
            [],
        )?;
        Ok(())
    })
    .expect("seed direct api binding");
    let d_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r2-direct",
            &json!({ "conversationId": "conv-r2-direct", "content": "api turn" }),
            Some("생각 중…"),
        )
        .expect("direct msg");
    let d_mid = d_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    seed_direct_api_reservation(&db, "bot-r2-direct", d_mid, "RELEASED");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile direct");
    let (d_state, d_reason): (String, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state, reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [d_mid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("read direct row");
    assert_eq!(d_state, "closed");
    assert_eq!(d_reason.as_deref(), Some("unavailable"));

    let stop_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r2",
            &json!({ "conversationId": "conv-r2-stop", "content": "stop with tools" }),
            Some("생각 중…"),
        )
        .expect("stop msg");
    let stop_mid = stop_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    db.record_bot_message_external_mcp_attached(stop_mid, &["ext_s".to_string()])
        .expect("attach marker");
    db.stop_open_bot_conversation_turns("bot-r2", "conv-r2-stop")
        .expect("stop");
    let stop_content: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT content FROM bot_chat_messages WHERE message_id = ?1",
                [stop_mid],
                |r| r.get(0),
            )?)
        })
        .expect("stop content");
    assert_eq!(
        stop_content,
        af_desk_db::bot_restart_continue::USER_STOP_FAILURE_CONTENT
    );
    assert!(
        db.merge_tool_events_into_cancelled_bot_message(
            stop_mid,
            &[json!({ "type": "tool_call", "name": "write_file" })]
        )
        .expect("merge tool events")
    );
    let merged_raw: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT tool_events_json FROM bot_chat_messages WHERE message_id = ?1",
                [stop_mid],
                |r| r.get(0),
            )?)
        })
        .expect("merged raw");
    assert!(
        af_desk_db::bot_restart_continue::tool_events_have_mutating_external_mcp(Some(&merged_raw))
            .expect("marker kept"),
        "{merged_raw}"
    );
    assert!(merged_raw.contains("write_file"), "{merged_raw}");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-r2-pfx', 'bot-r2', 'Pfx', 1000, 1000)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
             VALUES ('u-cut-1', 'conv-r2-pfx', 'bot-r2', 1, 'user', 'hi', 'done', 1001)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
             VALUES ('cut-1', 'conv-r2-pfx', 'bot-r2', 2, 'assistant', '생각 중…', 'pending', 1002)",
            [],
        )?;
        Ok(())
    })
    .expect("seed cut-1");
    db.save_bot_turn_resume_meta("cut-1", &json!({ "unsupported": false }))
        .expect("save resume meta cut-1");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile cut-1");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, unverified_at, created_at, updated_at)
             VALUES ('conv-r2-pfx', 'cut-10:direct', 88881, 88881, NULL, '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed cut-10");
    assert_eq!(
        db.check_bot_restart_continue(
            af_desk_db::bot_restart_continue::BotRestartKind::BotMessage,
            "cut-1"
        )
        .expect("cut-1 must ignore cut-10:"),
        af_desk_db::bot_restart_continue::BotRestartContinueCheck::Ready
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, unverified_at, created_at, updated_at)
             VALUES ('conv-r2-pfx', 'cut-1:direct', 88882, 88882, NULL, '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed cut-1:direct with NULL unverified_at");
    assert_eq!(
        db.check_bot_restart_continue(
            af_desk_db::bot_restart_continue::BotRestartKind::BotMessage,
            "cut-1"
        )
        .expect("cut-1:direct must hold even with NULL unverified_at"),
        af_desk_db::bot_restart_continue::BotRestartContinueCheck::Held
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_watch_cursors
             (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json,
              consecutive_errors, watch_disabled, updated_at)
             VALUES ('w-r2-ov', 'bot-r2', 'bot-r2:rt-ov', 0, 0, '{}', 0, 0, 1000)",
            [],
        )?;
        Ok(())
    })
    .expect("seed routine");
    let run_running = db
        .create_bot_run(
            "bot-r2",
            &json!({
                "domain": "custom",
                "routineId": "bot-r2:rt-ov",
                "state": "RUNNING",
                "prompt": "keep my running prompt",
                "deepDrill": true,
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create running routine");
    let run_running_id = run_running["runId"].as_str().expect("runId");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile running routine");
    let claimed_rt = db
        .claim_routine_run_continue(run_running_id)
        .expect("claim running routine with saved input");
    assert_eq!(claimed_rt.prompt, "keep my running prompt");
    assert!(claimed_rt.deep_drill);
    assert_eq!(claimed_rt.resumed_from, run_running_id);
    db.finish_bot_run(&claimed_rt.run_id, "DONE", None)
        .expect("finish");
    let leftover: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("routine_run_input:{}", claimed_rt.run_id)],
                |r| r.get(0),
            )?)
        })
        .expect("leftover flag");
    assert_eq!(leftover, 0);

    let cut_ov = db
        .create_bot_run(
            "bot-r2",
            &json!({
                "domain": "custom",
                "routineId": "bot-r2:rt-ov",
                "state": "RUNNING",
                "prompt": "overlap check",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create cut ov");
    let cut_ov_id = cut_ov["runId"].as_str().expect("runId");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile ov");
    let _other_active = db
        .create_bot_run(
            "bot-r2",
            &json!({
                "domain": "custom",
                "routineId": "bot-r2:rt-ov",
                "state": "RUNNING",
                "prompt": "concurrent active",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create concurrent active");
    assert_eq!(
        db.check_bot_restart_continue(
            af_desk_db::bot_restart_continue::BotRestartKind::RoutineRun,
            cut_ov_id
        )
        .expect("check overlapping routine"),
        af_desk_db::bot_restart_continue::BotRestartContinueCheck::Refused(
            af_desk_db::bot_restart_continue::BotRestartContinueReason::Replaced
        )
    );

    let _other_active_id = _other_active["runId"].as_str().expect("other runId");
    db.finish_bot_run(_other_active_id, "DONE", None)
        .expect("finish other active");
    let pause_cut = db
        .create_bot_run(
            "bot-r2",
            &json!({
                "domain": "custom",
                "routineId": "bot-r2:rt-ov",
                "state": "RUNNING",
                "prompt": "pause closes",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create pause cut");
    let pause_cut_id = pause_cut["runId"].as_str().expect("runId");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile pause cut");
    db.patch_bot_routine("bot-r2", "bot-r2:rt-ov", &json!({ "paused": true }))
        .expect("pause routine");
    let pause_reason: Option<String> = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT reason FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [pause_cut_id],
                |r| r.get(0),
            )?)
        })
        .expect("pause reason");
    assert_eq!(pause_reason.as_deref(), Some("stopped"));

    db.patch_bot_routine("bot-r2", "bot-r2:rt-ov", &json!({ "paused": false }))
        .expect("unpause routine");
    let wf_cut = db
        .create_bot_run(
            "bot-r2",
            &json!({
                "domain": "custom",
                "routineId": "bot-r2:rt-ov",
                "workflowId": "wf-r2",
                "state": "RUNNING",
                "prompt": "workflow run",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create wf cut");
    let wf_cut_id = wf_cut["runId"].as_str().expect("runId");
    let wf_run_id = wf_cut["workflowRunId"].as_str().expect("wf run id");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile wf cut");
    let resumed_wf_id: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT resumed_id FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [wf_cut_id],
                |r| r.get(0),
            )?)
        })
        .expect("resumed id");
    let _ = wf_run_id;
    let new_wf_run_id: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT json_extract(payload_json, '$.workflowRunId') FROM bot_run_events WHERE run_id = ?1 AND seq = 1",
                [&resumed_wf_id],
                |r| r.get(0),
            )?)
        })
        .expect("new wf run id");
    db.cancel_workflow_run(&new_wf_run_id)
        .expect("cancel workflow run");
    let wf_reason: Option<String> = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT reason FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [wf_cut_id],
                |r| r.get(0),
            )?)
        })
        .expect("wf reason");
    assert_eq!(wf_reason.as_deref(), Some("stopped"));

    let _ = db.enqueue_bot_conversation_purge("bot-r2", "conv-r2-ev");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-r2-purge', 'bot-r2', 'Purge', 1000, 1000)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
             VALUES ('u-p-1', 'conv-r2-purge', 'bot-r2', 1, 'user', 'bye', 'done', 1001)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
             VALUES ('a-p-1', 'conv-r2-purge', 'bot-r2', 2, 'assistant', '생각 중…', 'pending', 1002)",
            [],
        )?;
        Ok(())
    })
    .expect("seed purge conv");
    db.save_bot_turn_resume_meta("a-p-1", &json!({ "unsupported": false }))
        .expect("save resume meta a-p-1");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile purge conv");
    db.enqueue_bot_conversation_purge("bot-r2", "conv-r2-purge")
        .expect("purge conv");
    let purge_reason: Option<String> = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = 'a-p-1'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("purge reason");
    assert_eq!(purge_reason.as_deref(), Some("stopped"));
}

#[test]
fn bot_restart_continue_round3_guards() {
    let db = open_test_db();
    seed_bot_with_provider(&db, "bot-r3", "claude");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_watch_cursors
             (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json,
              consecutive_errors, watch_disabled, updated_at)
             VALUES ('w-r3', 'bot-r3', 'bot-r3:rt-r3', 0, 0, '{\"name\":\"R3\"}', 0, 0, 1000)",
            [],
        )?;
        Ok(())
    })
    .expect("seed routine r3");

    let done_run = db
        .create_bot_run(
            "bot-r3",
            &json!({
                "domain": "custom",
                "routineId": "bot-r3:rt-r3",
                "workflowId": "wf-r3-done",
                "state": "RUNNING",
                "prompt": "finish workflow",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create done wf run");
    let done_run_id = done_run["runId"].as_str().expect("runId");
    let done_wf_id = done_run["workflowRunId"].as_str().expect("wfRunId");
    let done_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r3",
            &json!({
                "conversationId": "conv-r3-done",
                "clientMessageId": format!("routine:bot-r3:rt-r3:{done_run_id}"),
                "content": "finish workflow",
            }),
            Some("done text"),
        )
        .expect("done msg");
    let done_mid = done_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_chat_messages SET phase = 'done' WHERE message_id = ?1",
            [done_mid],
        )?;
        Ok(())
    })
    .expect("mark msg done");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile done wf routine");
    let (done_wf_status, done_wf_completed, done_wf_steps, done_wf_seq): (String, i64, i64, i64) =
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT status, completed_steps, step_count, state_seq FROM workflow_runs WHERE workflow_run_id = ?1",
                [done_wf_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .expect("read done wf");
    assert_eq!(done_wf_status, "SUCCEEDED");
    assert_eq!(done_wf_completed, done_wf_steps);
    assert!(done_wf_seq >= 2);

    let ext_run = db
        .create_bot_run(
            "bot-r3",
            &json!({
                "domain": "custom",
                "routineId": "bot-r3:rt-r3",
                "workflowId": "wf-r3-ext",
                "state": "RUNNING",
                "prompt": "ext effect wf",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create ext wf run");
    let ext_run_id = ext_run["runId"].as_str().expect("runId");
    let ext_wf_id = ext_run["workflowRunId"].as_str().expect("wfRunId");
    seed_direct_api_reservation(&db, "bot-r3", ext_run_id, "SETTLED");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile ext wf routine");
    let ext_wf_status: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1",
                [ext_wf_id],
                |r| r.get(0),
            )?)
        })
        .expect("read ext wf");
    assert_eq!(ext_wf_status, "NEEDS_YOU");

    let sess_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r3",
            &json!({
                "conversationId": "conv-r3-sess",
                "clientMessageId": "session-s1-t1",
                "content": "@bot-r3 check",
            }),
            Some("생각 중…"),
        )
        .expect("session mention msg");
    let sess_mid = sess_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    db.save_bot_turn_resume_meta(sess_mid, &json!({ "unsupported": false }))
        .expect("save meta even if session");
    let no_meta_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r3",
            &json!({
                "conversationId": "conv-r3-nometa",
                "content": "missing meta",
            }),
            Some("생각 중…"),
        )
        .expect("no meta msg");
    let no_meta_mid = no_meta_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile allowlist");
    let sess_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [sess_mid],
                |r| r.get(0),
            )?)
        })
        .expect("sess count");
    assert_eq!(sess_count, 0, "session-% @bot message must be excluded");
    let (nm_state, nm_reason): (String, Option<String>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state, reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [no_meta_mid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("no meta row");
    assert_eq!(nm_state, "closed");
    assert_eq!(nm_reason.as_deref(), Some("unavailable"));

    let stop_rt = db
        .create_bot_run(
            "bot-r3",
            &json!({
                "domain": "custom",
                "routineId": "bot-r3:rt-r3",
                "workflowId": "wf-r3-stop",
                "state": "RUNNING",
                "prompt": "stop me",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create stop rt");
    let stop_rt_id = stop_rt["runId"].as_str().expect("runId");
    let stop_wf_id = stop_rt["workflowRunId"].as_str().expect("wfRunId");
    db.upsert_bot_chat_turn_with_initial_content(
        "bot-r3",
        &json!({
            "conversationId": "conv-r3-stop-rt",
            "clientMessageId": format!("routine:bot-r3:rt-r3:{stop_rt_id}"),
            "content": "stop me",
        }),
        Some("생각 중…"),
    )
    .expect("stop rt msg");
    db.stop_open_bot_conversation_turns("bot-r3", "conv-r3-stop-rt")
        .expect("stop routine conv");
    let (stop_wf_st, open_steps, stop_flag): (String, i64, i64) = db
        .with_conn(|conn| {
            let wf_st: String = conn.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1",
                [stop_wf_id],
                |r| r.get(0),
            )?;
            let steps: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_run_steps WHERE run_id = ?1 AND ended_at IS NULL",
                [stop_rt_id],
                |r| r.get(0),
            )?;
            let flag: i64 = conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("routine_run_input:{stop_rt_id}")],
                |r| r.get(0),
            )?;
            Ok((wf_st, steps, flag))
        })
        .expect("check stop rt cleanup");
    assert_eq!(stop_wf_st, "CANCELLED");
    assert_eq!(open_steps, 0);
    assert_eq!(stop_flag, 0);

    let promo_cut = db
        .create_bot_run(
            "bot-r3",
            &json!({
                "domain": "custom",
                "routineId": "bot-r3:rt-r3",
                "workflowId": "wf-r3-promo",
                "state": "RUNNING",
                "prompt": "promote check",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create promo cut");
    let promo_cut_id = promo_cut["runId"].as_str().expect("runId");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile promo cut");
    let promo_resumed_id: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT resumed_id FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [promo_cut_id],
                |r| r.get(0),
            )?)
        })
        .expect("promo resumed id");
    assert!(
        !db.try_promote_queued_bot_run("bot-r3", "bot-r3:rt-r3", &promo_resumed_id)
            .expect("try promote pending restart"),
        "pending restart routine must not be promoted by generic scheduler"
    );
    let (step_se, step_cls): (i64, String) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT side_effect, action_class FROM bot_run_steps WHERE run_id = ?1 AND seq = 1",
                [&promo_resumed_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("resumed step metadata");
    assert_eq!(step_se, 1);
    assert_eq!(step_cls, "write_external");
    let claimed_promo = db
        .claim_routine_run_continue(promo_cut_id)
        .expect("claim promo routine");
    let (promo_step_st, promo_step_started, promo_wf_st): (String, Option<i64>, String) = db
        .with_conn(|conn| {
            let (st, started): (String, Option<i64>) = conn.query_row(
                "SELECT state, started_at FROM bot_run_steps WHERE run_id = ?1 AND seq = 1",
                [&claimed_promo.run_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let wf_st: String = conn.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1",
                [claimed_promo.workflow_run_id.as_deref().expect("wf id")],
                |r| r.get(0),
            )?;
            Ok((st, started, wf_st))
        })
        .expect("check promoted state");
    assert_eq!(promo_step_st, "gated");
    assert!(promo_step_started.is_some());
    assert_eq!(promo_wf_st, "RUNNING");
    db.finish_bot_run(&claimed_promo.run_id, "DONE", None)
        .expect("finish promo");

    for _ in 0..2 {
        let f_run = db
            .create_bot_run(
                "bot-r3",
                &json!({
                    "domain": "custom",
                    "routineId": "bot-r3:rt-r3",
                    "state": "RUNNING",
                    "prompt": "fail streak",
                }),
                af_desk_db::UsageInitiatorKind::OwnerRoutine,
            )
            .expect("fail run");
        let f_id = f_run["runId"].as_str().expect("runId");
        db.finish_bot_run(f_id, "FAILED", Some("boom"))
            .expect("finish fail");
    }
    let third_cut = db
        .create_bot_run(
            "bot-r3",
            &json!({
                "domain": "custom",
                "routineId": "bot-r3:rt-r3",
                "workflowId": "wf-r3-close-wait",
                "state": "RUNNING",
                "prompt": "third fail cut",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("third cut");
    let third_cut_id = third_cut["runId"].as_str().expect("runId");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile third cut");
    let third_resumed_id: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT resumed_id FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [third_cut_id],
                |r| r.get(0),
            )?)
        })
        .expect("third resumed id");
    let third_wf_id: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT json_extract(payload_json, '$.workflowRunId') FROM bot_run_events WHERE run_id = ?1 AND seq = 1",
                [&third_resumed_id],
                |r| r.get(0),
            )?)
        })
        .expect("third wf id");
    assert!(
        db.close_bot_restart_continue(
            af_desk_db::bot_restart_continue::BotRestartKind::RoutineRun,
            third_cut_id,
            af_desk_db::bot_restart_continue::BotRestartContinueReason::AccountChanged,
        )
        .expect("close waiting resume with notice")
    );
    let (closed_wf_st, closed_steps, closed_flag, inbox_cnt): (String, i64, i64, i64) = db
        .with_conn(|conn| {
            let wf_st: String = conn.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1",
                [&third_wf_id],
                |r| r.get(0),
            )?;
            let steps: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_run_steps WHERE run_id = ?1 AND ended_at IS NULL",
                [&third_resumed_id],
                |r| r.get(0),
            )?;
            let flag: i64 = conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("routine_run_input:{third_resumed_id}")],
                |r| r.get(0),
            )?;
            let inbox: i64 = conn.query_row(
                "SELECT COUNT(*) FROM inbox_items WHERE id LIKE 'routine-failed:%'",
                [],
                |r| r.get(0),
            )?;
            Ok((wf_st, steps, flag, inbox))
        })
        .expect("check closed waiting run and notice");
    assert_eq!(closed_wf_st, "CANCELLED");
    assert_eq!(closed_steps, 0);
    assert_eq!(closed_flag, 0);
    assert_eq!(
        inbox_cnt, 1,
        "deferred notice must fire when non-user closed"
    );

    let secret_msg = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r3",
            &json!({ "conversationId": "conv-r3-sec", "content": "hi" }),
            Some("생각 중…"),
        )
        .expect("secret msg");
    let secret_mid = secret_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("mid");
    db.stop_open_bot_conversation_turns("bot-r3", "conv-r3-sec")
        .expect("stop secret msg");
    assert!(
        db.merge_tool_events_into_cancelled_bot_message(
            secret_mid,
            &[json!({ "type": "tool_call", "apiKey": "sk-proj-1234567890abcdefghijklmnop" })],
        )
        .is_err(),
        "merge_tool_events_into_cancelled_bot_message must reject secrets"
    );

    let estop_rt = db
        .create_bot_run(
            "bot-r3",
            &json!({
                "domain": "custom",
                "routineId": "bot-r3:rt-r3",
                "state": "RUNNING",
                "prompt": "estop secret prompt",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("estop rt");
    let estop_rt_id = estop_rt["runId"].as_str().expect("runId");
    db.set_estop(true).expect("estop on");
    let estop_flag: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("routine_run_input:{estop_rt_id}")],
                |r| r.get(0),
            )?)
        })
        .expect("estop flag");
    assert_eq!(estop_flag, 0);
}

#[test]
fn bot_restart_continue_scheduler_and_purge_guards() {
    let db = open_test_db();
    seed_bot_with_provider(&db, "bot-r4", "claude");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_watch_cursors
             (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json,
              consecutive_errors, watch_disabled, updated_at)
             VALUES ('w-r4', 'bot-r4', 'bot-r4:rt-r4', 0, 0, '{\"name\":\"R4\"}', 0, 0, 1000)",
            [],
        )?;
        Ok(())
    })
    .expect("seed routine r4");

    let closed_cut = db
        .create_bot_run(
            "bot-r4",
            &json!({
                "domain": "custom",
                "routineId": "bot-r4:rt-r4",
                "workflowId": "wf-r4-closed",
                "state": "RUNNING",
                "prompt": "do not promote closed resumed run",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create closed cut");
    let closed_cut_id = closed_cut["runId"].as_str().expect("runId");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile closed cut");
    let closed_resumed_id: String = db
        .with_conn(|conn| {
            let rid: String = conn.query_row(
                "SELECT resumed_id FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [closed_cut_id],
                |r| r.get(0),
            )?;
            conn.execute(
                "UPDATE bot_restart_continues SET state = 'closed', reason = 'stopped' \
                 WHERE kind = 'routine_run' AND cut_id = ?1",
                [closed_cut_id],
            )?;
            Ok(rid)
        })
        .expect("mark brc closed while leaving queued run");
    assert!(
        !db.try_promote_queued_bot_run("bot-r4", "bot-r4:rt-r4", &closed_resumed_id)
            .expect("try promote closed resumed run"),
        "generic scheduler must never promote resumed_from IS NOT NULL even when brc is closed"
    );
    let ready_after_closed = db
        .list_ready_queued_routine_runs_excluding(&std::collections::HashSet::new())
        .expect("list ready after closed");
    assert!(
        ready_after_closed
            .iter()
            .all(|v| v["runId"].as_str() != Some(closed_resumed_id.as_str())),
        "generic scheduler must never list resumed_from IS NOT NULL even when brc is closed"
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_runs SET state = 'CANCELLED', finished_at = 2000 WHERE run_id = ?1",
            [&closed_resumed_id],
        )?;
        Ok(())
    })
    .expect("clean closed resumed run");

    let purge_cut = db
        .create_bot_run(
            "bot-r4",
            &json!({
                "domain": "custom",
                "routineId": "bot-r4:rt-r4",
                "workflowId": "wf-r4-purge",
                "state": "RUNNING",
                "prompt": "held routine linked to purged conversation",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create purge cut");
    let purge_cut_id = purge_cut["runId"].as_str().expect("runId");
    db.upsert_bot_chat_turn_with_initial_content(
        "bot-r4",
        &json!({
            "conversationId": "conv-r4-purge",
            "clientMessageId": format!("routine:bot-r4:rt-r4:{purge_cut_id}"),
            "content": "routine message in purged conv",
        }),
        Some("생각 중…"),
    )
    .expect("seed linked routine msg");
    let purge_extra_turn = db
        .upsert_bot_chat_turn_with_initial_content(
            "bot-r4",
            &json!({
                "conversationId": "conv-r4-purge",
                "content": "bot message in purged conv",
            }),
            Some("생각 중…"),
        )
        .expect("seed bot message in purged conv");
    let purge_msg_id = purge_extra_turn["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant messageId");
    db.save_bot_turn_resume_meta(purge_msg_id, &json!({ "unsupported": false }))
        .expect("save resume meta");
    db.reconcile_orphaned_bot_messages_on_boot()
        .expect("reconcile purge bot messages");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile purge routine");
    let (purge_resumed_id, purge_wf_run_id): (String, String) = db
        .with_conn(|conn| {
            let rid: String = conn.query_row(
                "SELECT resumed_id FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [purge_cut_id],
                |r| r.get(0),
            )?;
            let wf_id: String = conn.query_row(
                "SELECT json_extract(payload_json, '$.workflowRunId') FROM bot_run_events WHERE run_id = ?1 AND seq = 1",
                [&rid],
                |r| r.get(0),
            )?;
            Ok((rid, wf_id))
        })
        .expect("load resumed routine ids for purge");

    db.enqueue_bot_conversation_purge("bot-r4", "conv-r4-purge")
        .expect("enqueue conversation purge");

    let (
        msg_brc_state,
        msg_brc_reason,
        rt_brc_state,
        rt_brc_reason,
        rt_run_state,
        rt_run_finished,
        orphan_steps,
        wf_status,
        orphan_flags,
    ): (
        String,
        Option<String>,
        String,
        Option<String>,
        String,
        Option<i64>,
        i64,
        String,
        i64,
    ) = db
        .with_conn(|conn| {
            let (ms, mr) = conn.query_row(
                "SELECT state, reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [purge_msg_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let (rs, rr) = conn.query_row(
                "SELECT state, reason FROM bot_restart_continues WHERE kind = 'routine_run' AND cut_id = ?1",
                [purge_cut_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let (run_st, run_fin) = conn.query_row(
                "SELECT state, finished_at FROM bot_runs WHERE run_id = ?1",
                [&purge_resumed_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let steps: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_run_steps WHERE run_id = ?1 AND ended_at IS NULL",
                [&purge_resumed_id],
                |r| r.get(0),
            )?;
            let wf_st: String = conn.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1",
                [&purge_wf_run_id],
                |r| r.get(0),
            )?;
            let flags: i64 = conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("routine_run_input:{purge_resumed_id}")],
                |r| r.get(0),
            )?;
            Ok((ms, mr, rs, rr, run_st, run_fin, steps, wf_st, flags))
        })
        .expect("check purge cleanup");
    assert_eq!(msg_brc_state, "closed");
    assert_eq!(msg_brc_reason.as_deref(), Some("stopped"));
    assert_eq!(rt_brc_state, "closed");
    assert_eq!(rt_brc_reason.as_deref(), Some("stopped"));
    assert_eq!(rt_run_state, "CANCELLED");
    assert!(rt_run_finished.is_some());
    assert_eq!(orphan_steps, 0);
    assert_eq!(wf_status, "CANCELLED");
    assert_eq!(orphan_flags, 0);
    assert!(
        !db.try_promote_queued_bot_run("bot-r4", "bot-r4:rt-r4", &purge_resumed_id)
            .expect("try promote purged resumed routine"),
    );
    let ready_after_purge = db
        .list_ready_queued_routine_runs_excluding(&std::collections::HashSet::new())
        .expect("list ready after purge");
    assert!(
        ready_after_purge
            .iter()
            .all(|v| v["runId"].as_str() != Some(purge_resumed_id.as_str())),
    );

    let stop_rt = db
        .create_bot_run(
            "bot-r4",
            &json!({
                "domain": "custom",
                "routineId": "bot-r4:rt-r4",
                "state": "RUNNING",
                "prompt": "stop event check",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create stop rt");
    let stop_rt_id = stop_rt["runId"].as_str().expect("runId");
    db.upsert_bot_chat_turn_with_initial_content(
        "bot-r4",
        &json!({
            "conversationId": "conv-r4-stop",
            "clientMessageId": format!("routine:bot-r4:rt-r4:{stop_rt_id}"),
            "content": "stop me",
        }),
        Some("생각 중…"),
    )
    .expect("stop rt msg");
    db.stop_open_bot_conversation_turns("bot-r4", "conv-r4-stop")
        .expect("stop routine conv");
    let stop_sched_events: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM events \
                 WHERE type = 'schedule.updated' \
                   AND json_extract(payload, '$.runId') = ?1 \
                   AND json_extract(payload, '$.action') = 'routine_run_failed'",
                [stop_rt_id],
                |r| r.get(0),
            )?)
        })
        .expect("check stop schedule.updated event");
    assert_eq!(stop_sched_events, 1, "/stop must emit schedule.updated");

    let fb_cut = db
        .create_bot_run(
            "bot-r4",
            &json!({
                "domain": "custom",
                "routineId": "bot-r4:rt-r4",
                "workflowId": "wf-r4-fallback",
                "state": "RUNNING",
                "prompt": "fallback workflowId check",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create fb cut");
    let fb_cut_id = fb_cut["runId"].as_str().expect("runId");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE desk_flags SET value = ?2 WHERE key = ?1",
            rusqlite::params![
                format!("routine_run_input:{fb_cut_id}"),
                json!({
                    "prompt": "fallback workflowId check",
                    "deepDrill": false,
                    "triggerSource": "schedule",
                    "initiatorKind": "owner_routine",
                })
                .to_string()
            ],
        )?;
        Ok(())
    })
    .expect("strip workflowId from saved input");
    db.reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile fb cut");
    let claimed_fb = db
        .claim_routine_run_continue(fb_cut_id)
        .expect("claim fb routine");
    assert_eq!(claimed_fb.workflow_id.as_deref(), Some("wf-r4-fallback"));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_runs SET state = 'CANCELLED', finished_at = 2000 WHERE run_id = ?1",
            [&claimed_fb.run_id],
        )?;
        Ok(())
    })
    .expect("clean fb run");

    let deny_rt = db
        .create_bot_run(
            "bot-r4",
            &json!({
                "domain": "custom",
                "routineId": "bot-r4:rt-r4",
                "state": "RUNNING",
                "prompt": "deny approval cleanup check",
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create deny rt");
    let deny_rt_id = deny_rt["runId"].as_str().expect("runId");
    let appr = db
        .create_bot_approval("bot-r4", deny_rt_id, "step-deny", "write_external", None)
        .expect("create approval");
    let appr_id = appr["approvalId"].as_str().expect("approvalId");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_runs SET state = 'WAITING_APPROVAL' WHERE run_id = ?1",
            [deny_rt_id],
        )?;
        Ok(())
    })
    .expect("mark waiting approval");
    db.deny_bot_approval(&af_desk_db::bot_approvals::DenyBotApprovalInput {
        bot_id: Some("bot-r4"),
        approval_id: appr_id,
        expected_payload_sha256: None,
        expected_policy_epoch: None,
        actor: "desktop_owner:local-human",
        reason: Some("nope"),
    })
    .expect("deny approval");
    let deny_flag: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("routine_run_input:{deny_rt_id}")],
                |r| r.get(0),
            )?)
        })
        .expect("check deny flag cleanup");
    assert_eq!(
        deny_flag, 0,
        "deny_bot_approval must delete routine_run_input"
    );
}
