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
