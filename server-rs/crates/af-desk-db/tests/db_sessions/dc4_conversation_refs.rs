#![forbid(unsafe_code)]

use af_desk_db::DeskDb;
use af_desk_db::conversation_quotes::{
    MAX_CONVERSATION_SCAN_BYTES, MAX_CONVERSATION_SCAN_MESSAGES, SESSION_ITEM_BEFORE_SQL,
    SESSION_OWNER_MESSAGES_SQL,
};
use af_desk_db::decision_metrics::DecisionCardMetricsRow;
use af_desk_db::rooms::{RoomActionProposalInsert, RoomBotTurnCommit, RoomTurnNext};
use af_desk_db::storage_maintenance::{BOT_BLOCKS_TOMBSTONE_SQL, ROOM_CARDS_TOMBSTONE_SQL};
use af_desk_db::write_sessions::{NEXT_ITEM_POSITION_SQL, TurnOrigin};
use rusqlite::params;
use serde_json::{Value, json};

const TOMBSTONE: &str = "[삭제된 인용]";
const SECRET_QUOTE: &str = "배포 전에 롤백 계획을 꼭 확인해 주세요";

fn open_db() -> DeskDb {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    seed_bot(&db, "bot-a");
    db
}

fn new_session(db: &DeskDb) -> String {
    db.create_session(
        &json!({"provider": "codex", "cwd": "/tmp"}),
        af_desk_db::UsageInitiatorKind::Unknown,
    )
    .expect("create session")
    .0
    .id
}

fn append(db: &DeskDb, sid: &str, text: &str, origin: TurnOrigin) -> Value {
    db.append_session_turn_message(sid, "messages", &json!({ "text": text }), origin)
        .expect("append turn")
}

fn item_input(db: &DeskDb, sid: &str, item_id: &str) -> Value {
    let raw: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT data FROM items WHERE session_id = ?1 AND id = ?2",
                params![sid, item_id],
                |r| r.get(0),
            )?)
        })
        .expect("read item");
    serde_json::from_str::<Value>(&raw).expect("item json")["input"].clone()
}

fn seed_bot(db: &DeskDb, bot_id: &str) {
    db.create_bot(&json!({
        "botId": bot_id,
        "slug": bot_id,
        "displayName": "Quote Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create bot");
}

fn seed_conversation(db: &DeskDb, bot_id: &str, conv: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES (?1, ?2, 't', 1, 1)",
            params![conv, bot_id],
        )?;
        Ok(())
    })
    .expect("seed conversation");
}

fn seed_bot_message(
    db: &DeskDb,
    bot_id: &str,
    conv: &str,
    seq: i64,
    role: &str,
    content: &str,
    (linked_approval, linked_run): (Option<&str>, Option<&str>),
) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_chat_messages
                (message_id, conversation_id, bot_id, seq, role, content, linked_approval_id, linked_run_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1)",
            params![
                format!("{conv}-m{seq}"),
                conv,
                bot_id,
                seq,
                role,
                content,
                linked_approval,
                linked_run
            ],
        )?;
        Ok(())
    })
    .expect("seed bot message");
}

fn seed_room(db: &DeskDb, room_id: &str) -> String {
    let created = db
        .create_or_upsert_p4_room(&json!({
            "roomId": room_id,
            "name": room_id,
            "mode": "coordinator",
            "memberBotIds": ["bot-a"],
            "starterPrompt": "go"
        }))
        .expect("create room");
    created["activeChainId"]
        .as_str()
        .expect("chain id")
        .to_string()
}

fn seed_room_message(
    db: &DeskDb,
    room_id: &str,
    msg_id: &str,
    origin_class: &str,
    taint: i64,
    seq_order: i64,
    body: &str,
) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO p4_room_messages
                (msg_id, room_id, chain_id, origin_class, author_ref, taint, body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order)
             VALUES (?1, ?2, NULL, ?3, 'a', ?4, 'ref', ?5, 'sha', NULL, 1, ?6)",
            params![msg_id, room_id, origin_class, taint, body, seq_order],
        )?;
        Ok(())
    })
    .expect("seed room message");
}

fn ids(messages: &[af_desk_db::conversation_quotes::ConversationMessage]) -> Vec<&str> {
    messages.iter().map(|m| m.message_id.as_str()).collect()
}

fn ref_card_options() -> Value {
    json!([{
        "optionId": "opt-1",
        "label": "Go",
        "impact": [{
            "text": "claim",
            "evidence": [
                { "kind": "conversation_ref", "messageId": "m-1", "quote": SECRET_QUOTE, "note": "n" },
                { "kind": "file_line", "path": "src/a.rs", "line": 3 }
            ]
        }]
    }])
}

fn ref_card_evidence() -> Value {
    json!({
        "triangulation": {
            "votes": [
                { "optionId": "opt-1", "evidenceRefs": ["conv:verified:m-1", "file:src/a.rs:3"] }
            ]
        },
        "recommendation": {
            "evidence": [{ "kind": "conversation_ref", "messageId": "m-1", "quote": SECRET_QUOTE }]
        }
    })
}

fn seed_room_ref_card(db: &DeskDb, room_id: &str, chain_id: &str) -> String {
    let card = db
        .create_p4_room_action_proposal_card(
            room_id,
            Some(chain_id),
            Some("bot-a"),
            &RoomActionProposalInsert {
                reason: "r".to_string(),
                prompt: None,
                options_json: ref_card_options().to_string(),
                evidence_json: Some(ref_card_evidence().to_string()),
                expires_at: None,
            },
        )
        .expect("create ref card");
    card["cardId"].as_str().expect("card id").to_string()
}

fn room_card_raw(db: &DeskDb, card_id: &str) -> (String, String) {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT options_json, evidence_json FROM p4_room_owner_cards WHERE card_id = ?1",
            [card_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .expect("read card")
}

fn seed_bot_ref_block(db: &DeskDb, bot_id: &str, block_id: &str, conv: &str) {
    db.create_bot_genui_block(
        bot_id,
        &json!({
            "blockId": block_id,
            "kind": "choice_list",
            "title": "Pick",
            "conversationId": conv,
            "options": ref_card_options(),
            "triangulation": ref_card_evidence()["triangulation"].clone(),
            "unverified": [{
                "text": "u",
                "code": "no_evidence",
                "evidence": [{ "kind": "conversation_ref", "messageId": "m-9", "quote": SECRET_QUOTE }]
            }]
        }),
    )
    .expect("create ref block");
}

fn bot_block_raw(db: &DeskDb, bot_id: &str, block_id: &str) -> String {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT block_json FROM bot_genui_blocks WHERE bot_id = ?1 AND block_id = ?2",
            params![bot_id, block_id],
            |r| r.get(0),
        )?)
    })
    .expect("read block")
}

fn assert_tombstoned(raw: &str) {
    assert!(
        !raw.contains(SECRET_QUOTE),
        "original quote must be gone: {raw}"
    );
    assert!(
        !raw.contains("conv:verified"),
        "conv ref must be purged: {raw}"
    );
    assert!(
        !raw.contains("\"note\":\"n\""),
        "note must be removed: {raw}"
    );
    assert!(!raw.contains("m-1"), "messageId must be removed: {raw}");
    assert!(raw.contains(TOMBSTONE));
}

fn assert_untouched(raw: &str) {
    assert!(raw.contains(SECRET_QUOTE), "other scope changed: {raw}");
    assert!(!raw.contains(TOMBSTONE));
}

#[test]
fn session_origin_marker_is_written_only_for_owner_and_corpus_reads_only_owner_items() {
    let db = open_db();
    let sid = new_session(&db);
    let owner = append(&db, &sid, "owner first sentence", TurnOrigin::Owner);
    let host = append(&db, &sid, "host brief with owner text", TurnOrigin::Host);
    let forged = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": "forged", "origin": "owner", "input": { "origin": "owner" } }),
            TurnOrigin::Host,
        )
        .expect("append forged");
    let owner2 = append(&db, &sid, "owner second sentence", TurnOrigin::Owner);

    let owner_id = owner["itemId"].as_str().expect("item id");
    assert_eq!(item_input(&db, &sid, owner_id)["origin"], "owner");
    let host_id = host["itemId"].as_str().expect("item id");
    assert!(item_input(&db, &sid, host_id).get("origin").is_none());
    let forged_id = forged["itemId"].as_str().expect("item id");
    assert!(item_input(&db, &sid, forged_id).get("origin").is_none());

    let corpus = db.session_owner_messages(&sid).expect("corpus");
    assert_eq!(
        ids(&corpus),
        vec![owner2["itemId"].as_str().expect("id"), owner_id]
    );
    assert_eq!(corpus[0].text, "owner second sentence");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE items SET data = json_remove(data, '$.input.origin') WHERE id = ?1",
            [owner_id],
        )?;
        Ok(())
    })
    .expect("strip marker");
    let legacy = db.session_owner_messages(&sid).expect("corpus");
    assert_eq!(
        ids(&legacy),
        vec![owner2["itemId"].as_str().expect("id")],
        "legacy items without a marker are not quotable"
    );
}

#[test]
fn session_corpus_stops_at_message_and_byte_windows_newest_first() {
    let db = open_db();
    let sid = new_session(&db);
    let total = MAX_CONVERSATION_SCAN_MESSAGES + 1;
    for i in 1..=total {
        append(&db, &sid, &format!("owner message {i}"), TurnOrigin::Owner);
    }
    let corpus = db.session_owner_messages(&sid).expect("corpus");
    assert_eq!(corpus.len(), MAX_CONVERSATION_SCAN_MESSAGES);
    let latest = db.recent_session_owner_messages(&sid, 8).expect("latest");
    assert!(latest.omitted);
    assert_eq!(latest.messages, corpus[..8]);
    assert_eq!(corpus[0].text, format!("owner message {total}"));
    assert_eq!(
        corpus[MAX_CONVERSATION_SCAN_MESSAGES - 1].text,
        "owner message 2",
        "the oldest message falls outside the 200 message window"
    );

    let big = open_db();
    let bsid = new_session(&big);
    let chunk = "가".repeat(MAX_CONVERSATION_SCAN_BYTES / 3 / 2 + 10);
    append(&big, &bsid, "tiny oldest", TurnOrigin::Owner);
    append(&big, &bsid, &chunk, TurnOrigin::Owner);
    append(&big, &bsid, &chunk, TurnOrigin::Owner);
    append(&big, &bsid, "tiny newest", TurnOrigin::Owner);
    let windowed = big.session_owner_messages(&bsid).expect("corpus");
    assert!(
        big.recent_session_owner_messages(&bsid, 8)
            .expect("byte limit")
            .omitted
    );
    assert_eq!(
        windowed.iter().map(|m| m.text.len()).collect::<Vec<_>>(),
        vec!["tiny newest".len(), chunk.len()],
        "a message that would pass 1 MiB stops the scan before it is read, and older ones are not read past it"
    );

    let oversize = open_db();
    let osid = new_session(&oversize);
    append(&oversize, &osid, "older small", TurnOrigin::Owner);
    append(
        &oversize,
        &osid,
        &"x".repeat(MAX_CONVERSATION_SCAN_BYTES + 1),
        TurnOrigin::Owner,
    );
    assert!(
        oversize
            .session_owner_messages(&osid)
            .expect("corpus")
            .is_empty(),
        "an oversize newest message ends the scan even when it is the first"
    );
}

fn plan_of(db: &DeskDb, sql: &str, arg_count: usize) -> String {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let args: Vec<rusqlite::types::Value> = (0..arg_count)
            .map(|i| {
                if i == 0 {
                    rusqlite::types::Value::Text("s".to_string())
                } else {
                    rusqlite::types::Value::Integer(5)
                }
            })
            .collect();
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                r.get::<_, String>(3)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows.join(" | "))
    })
    .expect("explain")
}

#[test]
fn hot_queries_use_indexes_without_full_scans_or_temp_sorts() {
    let db = open_db();
    for (name, sql, args) in [
        ("owner corpus", SESSION_OWNER_MESSAGES_SQL, 1),
        ("previous item", SESSION_ITEM_BEFORE_SQL, 2),
        ("next position", NEXT_ITEM_POSITION_SQL, 1),
        ("room card tombstone", ROOM_CARDS_TOMBSTONE_SQL, 1),
        ("bot block tombstone", BOT_BLOCKS_TOMBSTONE_SQL, 1),
    ] {
        let plan = plan_of(&db, sql, args);
        assert!(plan.contains("USING"), "{name}: no index in plan: {plan}");
        assert!(!plan.contains("SCAN"), "{name}: full scan: {plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{name}: temp sort: {plan}");
        assert!(
            plan.contains("(session_id=")
                || plan.contains("room_id=")
                || plan.contains("conversation_id="),
            "{name}: {plan}"
        );
    }
}

#[test]
fn session_item_before_returns_the_nearest_earlier_item_across_threads() {
    let db = open_db();
    let sid = new_session(&db);
    let first = append(&db, &sid, "first", TurnOrigin::Owner);
    let second = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": "other thread", "threadId": "thread-b" }),
            TurnOrigin::Owner,
        )
        .expect("append other thread");
    let positions: Vec<(String, i64)> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, position FROM items WHERE session_id = ?1 ORDER BY position",
            )?;
            let rows = stmt
                .query_map([&sid], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("positions");
    assert_eq!(positions.len(), 2);
    let before = db
        .session_item_before(&sid, positions[1].1)
        .expect("before")
        .expect("item");
    assert_eq!(before.item_id, first["itemId"].as_str().expect("id"));
    assert_eq!(before.item["input"]["text"], "first");
    assert_eq!(positions[1].0, second["itemId"].as_str().expect("id"));
    assert!(
        db.session_item_before(&sid, positions[0].1)
            .expect("none")
            .is_none()
    );
    assert!(
        db.session_item_before("other-session", 99)
            .expect("other")
            .is_none()
    );
}

#[test]
fn bot_corpus_keeps_only_plain_user_rows_of_the_active_conversation() {
    let db = open_db();
    seed_bot(&db, "bot-q");
    seed_bot(&db, "bot-other");
    seed_conversation(&db, "bot-q", "conv-1");
    seed_bot_message(
        &db,
        "bot-q",
        "conv-1",
        1,
        "user",
        "first owner line",
        (None, None),
    );
    seed_bot_message(
        &db,
        "bot-q",
        "conv-1",
        2,
        "assistant",
        "assistant line",
        (None, None),
    );
    seed_bot_message(
        &db,
        "bot-q",
        "conv-1",
        3,
        "user",
        "approval reply",
        (Some("ap-1"), None),
    );
    seed_bot_message(
        &db,
        "bot-q",
        "conv-1",
        4,
        "user",
        "coding status",
        (None, Some("run-1")),
    );
    seed_bot_message(
        &db,
        "bot-q",
        "conv-1",
        5,
        "system",
        "system line",
        (None, None),
    );
    seed_bot_message(
        &db,
        "bot-q",
        "conv-1",
        6,
        "user",
        "second owner line",
        (None, None),
    );

    let corpus = db
        .bot_conversation_user_messages("bot-q", "conv-1")
        .expect("corpus");
    assert_eq!(ids(&corpus), vec!["conv-1-m6", "conv-1-m1"]);
    assert_eq!(corpus[0].text, "second owner line");

    assert!(
        db.bot_conversation_user_messages("bot-other", "conv-1")
            .expect("other bot")
            .is_empty(),
        "another bot never reads this conversation"
    );
    assert!(
        db.bot_conversation_user_messages("bot-q", "conv-missing")
            .expect("missing conversation")
            .is_empty()
    );
    assert!(
        db.bot_conversation_user_messages("bot-missing", "conv-1")
            .expect("missing bot")
            .is_empty()
    );
}

#[test]
fn room_corpus_requires_owner_origin_and_zero_taint() {
    let db = open_db();
    seed_room(&db, "room-q");
    seed_room_message(&db, "room-q", "r1", "owner", 0, 100, "owner clean one");
    seed_room_message(&db, "room-q", "r2", "owner", 1, 101, "owner tainted");
    seed_room_message(&db, "room-q", "r3", "bot", 0, 102, "bot clean");
    seed_room_message(&db, "room-q", "r4", "system", 0, 103, "system clean");
    seed_room_message(&db, "room-q", "r5", "guest", 1, 104, "guest tainted");
    seed_room_message(&db, "room-q", "r6", "owner", 0, 105, "owner clean two");

    let corpus = db.room_owner_messages("room-q").expect("corpus");
    assert_eq!(corpus.len(), 3, "two seeded rows and the starter prompt");
    assert_eq!(ids(&corpus)[..2], ["r6", "r1"]);
    assert_eq!(corpus[2].text, "go");
    assert!(
        db.room_owner_messages("room-none")
            .expect("missing")
            .is_empty()
    );
}

#[test]
fn queued_purge_or_archive_empties_every_corpus_before_messages_are_deleted() {
    let db = open_db();
    seed_bot(&db, "bot-q");
    seed_conversation(&db, "bot-q", "conv-1");
    seed_conversation(&db, "bot-q", "conv-2");
    seed_bot_message(
        &db,
        "bot-q",
        "conv-1",
        1,
        "user",
        "line in conv one",
        (None, None),
    );
    seed_bot_message(
        &db,
        "bot-q",
        "conv-2",
        1,
        "user",
        "line in conv two",
        (None, None),
    );
    seed_room(&db, "room-1");
    seed_room(&db, "room-2");
    seed_room_message(&db, "room-1", "r1", "owner", 0, 100, "room one line");
    seed_room_message(&db, "room-2", "r2", "owner", 0, 100, "room two line");

    db.enqueue_bot_conversation_purge("bot-q", "conv-1")
        .expect("enqueue bot purge");
    db.enqueue_history_purge("room", "room-1")
        .expect("enqueue room purge");

    assert!(
        db.bot_conversation_user_messages("bot-q", "conv-1")
            .expect("purging conversation")
            .is_empty()
    );
    assert!(
        db.room_owner_messages("room-1")
            .expect("purging room")
            .is_empty()
    );
    let stored: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT COUNT(*) FROM bot_chat_messages WHERE conversation_id = 'conv-1')
                      + (SELECT COUNT(*) FROM p4_room_messages WHERE room_id = 'room-1')",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count");
    assert_eq!(
        stored, 3,
        "messages are still stored while the purge is queued"
    );

    assert_eq!(
        ids(&db
            .bot_conversation_user_messages("bot-q", "conv-2")
            .expect("other conversation")),
        vec!["conv-2-m1"]
    );
    let other_room = db.room_owner_messages("room-2").expect("other room");
    assert_eq!(other_room.len(), 2, "seeded row and the starter prompt");
    assert_eq!(other_room[0].message_id, "r2");

    db.enqueue_history_purge("bot_conversation", "conv-2")
        .expect("enqueue generic bot purge");
    assert!(
        db.bot_conversation_user_messages("bot-q", "conv-2")
            .expect("purging conversation")
            .is_empty()
    );

    db.with_conn(|conn| {
        conn.execute("DELETE FROM history_purge WHERE owner_id = 'room-2'", [])?;
        conn.execute(
            "UPDATE p4_rooms SET state = 'ARCHIVED' WHERE room_id = 'room-2'",
            [],
        )?;
        Ok(())
    })
    .expect("archive room without a purge row");
    assert!(
        db.room_owner_messages("room-2")
            .expect("archived room")
            .is_empty()
    );
}

#[test]
fn purge_start_tombstones_quotes_and_conv_refs_in_both_enqueue_paths() {
    let db = open_db();
    seed_bot(&db, "bot-q");
    for conv in ["conv-a", "conv-b", "conv-keep"] {
        seed_conversation(&db, "bot-q", conv);
        seed_bot_ref_block(&db, "bot-q", &format!("blk-{conv}"), conv);
    }
    let chain_a = seed_room(&db, "room-a");
    let chain_keep = seed_room(&db, "room-keep");
    let card_a = seed_room_ref_card(&db, "room-a", &chain_a);
    let card_keep = seed_room_ref_card(&db, "room-keep", &chain_keep);

    db.enqueue_history_purge("room", "room-a")
        .expect("enqueue room purge");
    db.enqueue_bot_conversation_purge("bot-q", "conv-a")
        .expect("enqueue bot purge");
    db.enqueue_history_purge("bot_conversation", "conv-b")
        .expect("enqueue generic bot purge");

    let (options, evidence) = room_card_raw(&db, &card_a);
    assert_tombstoned(&options);
    assert_tombstoned(&evidence);
    assert!(options.contains("\"file_line\""), "file evidence is kept");
    assert!(evidence.contains("file:src/a.rs:3"), "file refs are kept");
    assert!(evidence.contains("conv:purged"));
    let tombstone: Value = serde_json::from_str(&options).expect("options json");
    assert_eq!(
        tombstone[0]["impact"][0]["evidence"][0],
        json!({ "kind": "conversation_ref", "quote": TOMBSTONE })
    );

    for block in ["blk-conv-a", "blk-conv-b"] {
        let raw = bot_block_raw(&db, "bot-q", block);
        assert_tombstoned(&raw);
        assert!(
            raw.contains("no_evidence"),
            "unrelated fields survive: {raw}"
        );
    }

    let (keep_options, keep_evidence) = room_card_raw(&db, &card_keep);
    assert_untouched(&keep_options);
    assert_untouched(&keep_evidence);
    assert!(keep_evidence.contains("conv:verified:m-1"));
    assert_untouched(&bot_block_raw(&db, "bot-q", "blk-conv-keep"));
}

#[test]
fn quotes_saved_after_purge_start_are_tombstoned_when_the_purge_completes() {
    let db = open_db();
    seed_bot(&db, "bot-q");
    seed_conversation(&db, "bot-q", "conv-race");
    seed_bot_message(
        &db,
        "bot-q",
        "conv-race",
        1,
        "user",
        SECRET_QUOTE,
        (None, None),
    );
    let chain = seed_room(&db, "room-race");
    seed_room_message(&db, "room-race", "r1", "owner", 0, 100, SECRET_QUOTE);

    db.enqueue_bot_conversation_purge("bot-q", "conv-race")
        .expect("enqueue bot purge");
    db.enqueue_history_purge("room", "room-race")
        .expect("enqueue room purge");

    assert!(
        db.bot_conversation_user_messages("bot-q", "conv-race")
            .expect("corpus")
            .is_empty(),
        "verification after the purge starts finds no original"
    );
    assert!(
        db.room_owner_messages("room-race")
            .expect("corpus")
            .is_empty()
    );

    let late_card = seed_room_ref_card(&db, "room-race", &chain);
    assert_untouched(&room_card_raw(&db, &late_card).0);

    let mut completed = 0;
    for _ in 0..4 {
        completed += db
            .run_history_purge_batch(50)
            .expect("purge batch")
            .jobs_completed;
        if completed == 2 {
            break;
        }
    }
    assert_eq!(completed, 2, "both purge jobs finish");

    let (options, evidence) = room_card_raw(&db, &late_card);
    assert_tombstoned(&options);
    assert_tombstoned(&evidence);
    let left: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT COUNT(*) FROM bot_chat_messages WHERE conversation_id = 'conv-race')
                      + (SELECT COUNT(*) FROM p4_room_messages WHERE room_id = 'room-race')",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count");
    assert_eq!(left, 0);
}

#[test]
fn tombstone_is_idempotent_and_leaves_unparseable_rows_alone() {
    let db = open_db();
    seed_bot(&db, "bot-q");
    seed_conversation(&db, "bot-q", "conv-a");
    seed_bot_ref_block(&db, "bot-q", "blk-1", "conv-a");
    db.enqueue_history_purge("bot_conversation", "conv-a")
        .expect("first purge request");
    let first = bot_block_raw(&db, "bot-q", "blk-1");
    db.enqueue_history_purge("bot_conversation", "conv-a")
        .expect("second purge request");
    assert_eq!(first, bot_block_raw(&db, "bot-q", "blk-1"));
    assert_eq!(first.matches(TOMBSTONE).count(), 2);

    let chain = seed_room(&db, "room-x");
    let card = db
        .create_p4_room_action_proposal_card(
            "room-x",
            Some(&chain),
            Some("bot-a"),
            &RoomActionProposalInsert {
                reason: "r".to_string(),
                prompt: None,
                options_json: "not json conversation_ref".to_string(),
                evidence_json: None,
                expires_at: None,
            },
        )
        .expect("card");
    db.enqueue_history_purge("room", "room-x").expect("purge");
    assert_eq!(
        room_card_raw_options(&db, card["cardId"].as_str().expect("id")),
        "not json conversation_ref"
    );
}

fn room_card_raw_options(db: &DeskDb, card_id: &str) -> String {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT options_json FROM p4_room_owner_cards WHERE card_id = ?1",
            [card_id],
            |r| r.get(0),
        )?)
    })
    .expect("read options")
}

#[test]
fn room_bot_turn_commit_reports_the_proposal_card_it_created() {
    let db = open_db();
    let chain = seed_room(&db, "room-ids");
    let commit = |proposal: Option<RoomActionProposalInsert>| RoomBotTurnCommit {
        room_id: "room-ids".to_string(),
        expected_chain_id: Some(chain.clone()),
        expected_turn_seq: None,
        expected_turn_progress: None,
        bot_id: "bot-a".to_string(),
        content: "reply".to_string(),
        provider: Some("codex".to_string()),
        model: None,
        handoff_summary: None,
        status: "done".to_string(),
        tool_events: Vec::new(),
        tokens_used: 1,
        duration_ms: None,
        action_proposal: proposal,
        next: RoomTurnNext::AwaitingOwner {
            reason: "pick".to_string(),
            prompt: None,
        },
    };
    let without = db.commit_p4_room_bot_turn(&commit(None)).expect("commit");
    assert!(without.created_card_ids.is_empty());

    let with = db
        .commit_p4_room_bot_turn(&commit(Some(RoomActionProposalInsert {
            reason: "r".to_string(),
            prompt: None,
            options_json: "[]".to_string(),
            evidence_json: None,
            expires_at: None,
        })))
        .expect("commit with proposal");
    assert_eq!(with.created_card_ids.len(), 1);
    let stored: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM p4_room_owner_cards
                 WHERE room_id = 'room-ids' AND card_id = ?1 AND kind = 'action_proposal'",
                [&with.created_card_ids[0]],
                |r| r.get(0),
            )?)
        })
        .expect("count");
    assert_eq!(stored, 1);
}

fn metrics_row(key: &str, surface: &str, created_at: i64) -> DecisionCardMetricsRow {
    DecisionCardMetricsRow {
        card_key: key.to_string(),
        surface: surface.to_string(),
        created_at,
        option_count: 2,
        claims_total: 3,
        claims_grounded: 2,
        unverified_count: 1,
        unverified_overflow: 0,
        evidence_dropped: 1,
        grounding_skipped: 0,
        recommendation_state: "kept".to_string(),
        codes: [("quote_not_found".to_string(), 1)].into_iter().collect(),
        kinds: [
            ("conversation_ref".to_string(), 2),
            ("file_line".to_string(), 1),
        ]
        .into_iter()
        .collect(),
    }
}

#[test]
fn decision_metrics_insert_is_idempotent_and_only_the_first_selection_counts() {
    let db = open_db();
    assert!(
        db.insert_decision_card_metrics(&metrics_row("k1", "session", 10))
            .expect("insert")
    );
    let mut dup = metrics_row("k1", "session", 99);
    dup.claims_total = 50;
    assert!(
        !db.insert_decision_card_metrics(&dup).expect("duplicate"),
        "an existing card key is ignored"
    );
    let summary = db.decision_metrics_summary(None, None).expect("summary");
    assert_eq!(summary.card_count, 1);
    assert_eq!(summary.claims_total, 3);

    assert!(
        db.record_decision_card_selection("k1", 100, Some(1), Some(true))
            .expect("first selection")
    );
    assert!(
        !db.record_decision_card_selection("k1", 200, Some(0), Some(false))
            .expect("second selection"),
        "the second selection never overwrites the first"
    );
    assert!(
        !db.record_decision_card_selection("missing", 200, None, None)
            .expect("unknown card")
    );
    let (at, index, rec): (i64, Option<i64>, Option<i64>) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT selected_at, selected_index, selected_is_recommended
                 FROM decision_card_metrics WHERE card_key = 'k1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .expect("row");
    assert_eq!((at, index, rec), (100, Some(1), Some(1)));
}

#[test]
fn decision_metrics_summary_aggregates_filters_and_rejects_bad_input() {
    let db = open_db();
    db.insert_decision_card_metrics(&metrics_row("a", "session", 10))
        .expect("a");
    let mut bot = metrics_row("b", "bot", 20);
    bot.recommendation_state = "none".to_string();
    bot.codes = [
        ("no_evidence".to_string(), 2),
        ("quote_not_found".to_string(), 1),
    ]
    .into_iter()
    .collect();
    db.insert_decision_card_metrics(&bot).expect("b");
    db.insert_decision_card_metrics(&metrics_row("c", "room", 30))
        .expect("c");
    db.record_decision_card_selection("a", 11, Some(0), Some(true))
        .expect("select a");
    db.record_decision_card_selection("b", 21, None, None)
        .expect("select b");
    db.record_decision_card_selection("c", 31, Some(1), Some(false))
        .expect("select c");

    let all = db.decision_metrics_summary(None, None).expect("all");
    assert_eq!(all.card_count, 3);
    assert_eq!(all.option_count_total, 6);
    assert_eq!(all.claims_total, 9);
    assert_eq!(all.claims_grounded, 6);
    assert_eq!(all.unverified_count, 3);
    assert_eq!(all.unverified_overflow_total, 0);
    assert_eq!(all.evidence_dropped, 3);
    assert_eq!(all.grounding_skipped_count, 0);
    assert_eq!(all.recommendation_kept_count, 2);
    assert_eq!(all.recommendation_removed_count, 0);
    assert_eq!(all.codes.get("quote_not_found"), Some(&3));
    assert_eq!(all.codes.get("no_evidence"), Some(&2));
    assert_eq!(all.kinds.get("conversation_ref"), Some(&6));
    assert_eq!(all.kinds.get("file_line"), Some(&3));
    assert_eq!(all.selected_count, 3);
    assert_eq!(all.selected_index_counts.get(&0), Some(&1));
    assert_eq!(all.selected_index_counts.get(&1), Some(&1));
    assert_eq!(all.recommended_selected_count, 2);
    assert_eq!(all.recommended_match_count, 1);

    let recent = db.decision_metrics_summary(Some(20), None).expect("since");
    assert_eq!(recent.card_count, 2);
    let room = db
        .decision_metrics_summary(Some(0), Some("room"))
        .expect("room");
    assert_eq!(room.card_count, 1);
    assert_eq!(room.codes.get("quote_not_found"), Some(&1));
    let empty = db
        .decision_metrics_summary(Some(1_000), None)
        .expect("empty");
    assert_eq!(empty.card_count, 0);
    assert!(empty.codes.is_empty());

    assert!(db.decision_metrics_summary(None, Some("galaxy")).is_err());
    assert!(
        db.insert_decision_card_metrics(&metrics_row("d", "galaxy", 1))
            .is_err()
    );
    let mut bad_state = metrics_row("e", "bot", 1);
    bad_state.recommendation_state = "maybe".to_string();
    assert!(db.insert_decision_card_metrics(&bad_state).is_err());
    let mut negative = metrics_row("f", "bot", 1);
    negative.claims_total = -1;
    assert!(db.insert_decision_card_metrics(&negative).is_err());
    assert!(
        db.record_decision_card_selection("a", 1, Some(-1), None)
            .is_err()
    );
}

#[test]
fn bot_block_saved_or_edited_after_purge_start_is_tombstoned_in_the_same_transaction() {
    let db = open_db();
    seed_bot(&db, "bot-q");
    seed_conversation(&db, "bot-q", "conv-race");
    seed_conversation(&db, "bot-q", "conv-live");

    db.enqueue_bot_conversation_purge("bot-q", "conv-race")
        .expect("enqueue bot purge");
    let created = db
        .create_bot_genui_block(
            "bot-q",
            &json!({
                "blockId": "blk-late",
                "kind": "choice_list",
                "title": "Pick",
                "conversationId": "conv-race",
                "options": ref_card_options(),
                "triangulation": ref_card_evidence()["triangulation"].clone()
            }),
        )
        .expect("create after purge start");
    assert_tombstoned(&created.to_string());
    assert_eq!(created["blockId"], "blk-late");
    assert_tombstoned(&bot_block_raw(&db, "bot-q", "blk-late"));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_conversations SET archived_at = NULL WHERE conversation_id = 'conv-live'",
            [],
        )?;
        Ok(())
    })
    .expect("live conversation");
    seed_bot_ref_block(&db, "bot-q", "blk-edit", "conv-live");
    assert_untouched(&bot_block_raw(&db, "bot-q", "blk-edit"));
    db.enqueue_bot_conversation_purge("bot-q", "conv-live")
        .expect("enqueue second purge");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_genui_blocks SET block_json = replace(block_json, 'no_evidence', 'no_evidence')
             WHERE block_id = 'blk-edit'",
            [],
        )?;
        Ok(())
    })
    .expect("touch");
    let updated = db
        .update_open_bot_genui_block_with("bot-q", "blk-edit", |block| {
            block["options"] = ref_card_options();
            block["subtitle"] = json!("edited");
            true
        })
        .expect("update after purge start");
    assert_tombstoned(&updated.to_string());
    assert_eq!(updated["subtitle"], "edited");
    assert_tombstoned(&bot_block_raw(&db, "bot-q", "blk-edit"));

    seed_conversation(&db, "bot-q", "conv-other");
    seed_bot_ref_block(&db, "bot-q", "blk-other", "conv-other");
    assert_untouched(&bot_block_raw(&db, "bot-q", "blk-other"));
}

#[test]
fn tombstone_replaces_only_conversation_ref_evidence_items() {
    let db = open_db();
    let chain = seed_room(&db, "room-scope");
    let options = json!([{
        "optionId": "conversation-option",
        "kind": "conversation_ref",
        "label": "keep me",
        "impact": [{
            "text": "claim",
            "evidence": [
                { "kind": "conversation_ref", "messageId": "m-1", "quote": SECRET_QUOTE, "note": "n" },
                { "kind": "link", "url": "https://example.test/a" }
            ]
        }]
    }]);
    let card = db
        .create_p4_room_action_proposal_card(
            "room-scope",
            Some(&chain),
            Some("bot-a"),
            &RoomActionProposalInsert {
                reason: "r".to_string(),
                prompt: None,
                options_json: options.to_string(),
                evidence_json: None,
                expires_at: None,
            },
        )
        .expect("card");
    let card_id = card["cardId"].as_str().expect("id").to_string();
    db.enqueue_history_purge("room", "room-scope")
        .expect("purge");
    let stored: Value =
        serde_json::from_str(&room_card_raw_options(&db, &card_id)).expect("options json");
    assert_eq!(stored[0]["optionId"], "conversation-option");
    assert_eq!(stored[0]["kind"], "conversation_ref");
    assert_eq!(stored[0]["label"], "keep me");
    assert_eq!(
        stored[0]["impact"][0]["evidence"][0],
        json!({ "kind": "conversation_ref", "quote": TOMBSTONE })
    );
    assert_eq!(stored[0]["impact"][0]["evidence"][1]["kind"], "link");
    assert_eq!(
        stored[0]["optionId"], "conversation-option",
        "objects outside evidence arrays are kept"
    );
}

#[test]
fn tombstone_keeps_conversation_ref_objects_inside_non_evidence_arrays() {
    let db = open_db();
    let chain = seed_room(&db, "room-nonev");
    let options = json!([{
        "optionId": "o1",
        "notes": [{ "kind": "conversation_ref", "quote": SECRET_QUOTE, "label": "not evidence" }],
        "impact": [{
            "text": "claim",
            "evidence": [{ "kind": "conversation_ref", "messageId": "m-1", "quote": SECRET_QUOTE }]
        }]
    }]);
    let card = db
        .create_p4_room_action_proposal_card(
            "room-nonev",
            Some(&chain),
            Some("bot-a"),
            &RoomActionProposalInsert {
                reason: "r".to_string(),
                prompt: None,
                options_json: options.to_string(),
                evidence_json: None,
                expires_at: None,
            },
        )
        .expect("card");
    let card_id = card["cardId"].as_str().expect("id").to_string();
    db.enqueue_history_purge("room", "room-nonev")
        .expect("purge");
    let stored: Value =
        serde_json::from_str(&room_card_raw_options(&db, &card_id)).expect("options json");
    assert_eq!(
        stored[0]["notes"][0],
        json!({ "kind": "conversation_ref", "quote": SECRET_QUOTE, "label": "not evidence" })
    );
    assert_eq!(
        stored[0]["impact"][0]["evidence"][0],
        json!({ "kind": "conversation_ref", "quote": TOMBSTONE })
    );
}

#[test]
fn corpus_window_counts_only_rows_that_pass_the_scope_filter() {
    let db = open_db();
    let sid = new_session(&db);
    for i in 1..=MAX_CONVERSATION_SCAN_MESSAGES {
        append(&db, &sid, &format!("owner {i}"), TurnOrigin::Owner);
    }
    for i in 0..5 {
        append(&db, &sid, &format!("host {i}"), TurnOrigin::Host);
    }
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             SELECT session_id, 'big-assistant', thread_id, turn_id, MAX(position) + 1, 'assistant_message', 'completed',
                    json_object('id', 'big-assistant', 'kind', 'assistant_message', 'text', printf('%.*c', ?2, 'x')), created_at, updated_at
             FROM items WHERE session_id = ?1",
            params![sid, MAX_CONVERSATION_SCAN_BYTES as i64 * 2],
        )?;
        Ok(())
    })
    .expect("big assistant item");
    let corpus = db.session_owner_messages(&sid).expect("corpus");
    assert_eq!(corpus.len(), MAX_CONVERSATION_SCAN_MESSAGES);
    assert_eq!(
        corpus[0].text,
        format!("owner {MAX_CONVERSATION_SCAN_MESSAGES}")
    );
    assert_eq!(corpus[MAX_CONVERSATION_SCAN_MESSAGES - 1].text, "owner 1");

    seed_bot(&db, "bot-q");
    seed_conversation(&db, "bot-q", "conv-w");
    seed_bot_message(&db, "bot-q", "conv-w", 1, "user", "bot owner", (None, None));
    seed_bot_message(
        &db,
        "bot-q",
        "conv-w",
        2,
        "assistant",
        &"y".repeat(MAX_CONVERSATION_SCAN_BYTES * 2),
        (None, None),
    );
    assert_eq!(
        ids(&db
            .bot_conversation_user_messages("bot-q", "conv-w")
            .expect("bot")),
        vec!["conv-w-m1"]
    );
    assert_eq!(
        ids(&db
            .bot_conversation_user_messages("bot-q", "  conv-w  ")
            .expect("padded id")),
        vec!["conv-w-m1"],
        "the conversation id is trimmed like storage"
    );

    seed_room(&db, "room-w");
    seed_room_message(&db, "room-w", "rw1", "owner", 0, 100, "room owner");
    seed_room_message(
        &db,
        "room-w",
        "rw2",
        "bot",
        0,
        101,
        &"z".repeat(MAX_CONVERSATION_SCAN_BYTES * 2),
    );
    let room = db.room_owner_messages("room-w").expect("room");
    assert_eq!(room[0].message_id, "rw1");
}

#[test]
fn byte_budget_accepts_exactly_one_mib_and_rejects_one_byte_more() {
    let db = open_db();
    let sid = new_session(&db);
    append(&db, &sid, "older", TurnOrigin::Owner);
    append(
        &db,
        &sid,
        &"x".repeat(MAX_CONVERSATION_SCAN_BYTES - 5),
        TurnOrigin::Owner,
    );
    append(&db, &sid, "tiny!", TurnOrigin::Owner);
    let exact = db.session_owner_messages(&sid).expect("corpus");
    assert_eq!(
        exact.iter().map(|m| m.text.len()).sum::<usize>(),
        MAX_CONVERSATION_SCAN_BYTES
    );
    assert_eq!(
        exact.len(),
        2,
        "5 + (1 MiB - 5) bytes fit, the older one does not"
    );

    let single = open_db();
    let ssid = new_session(&single);
    append(
        &single,
        &ssid,
        &"x".repeat(MAX_CONVERSATION_SCAN_BYTES),
        TurnOrigin::Owner,
    );
    assert_eq!(
        single.session_owner_messages(&ssid).expect("corpus").len(),
        1
    );
}

#[test]
fn queued_purge_without_archive_and_archive_without_purge_both_empty_the_corpus() {
    let db = open_db();
    seed_bot(&db, "bot-q");
    seed_conversation(&db, "bot-q", "conv-p");
    seed_conversation(&db, "bot-q", "conv-a");
    seed_bot_message(
        &db,
        "bot-q",
        "conv-p",
        1,
        "user",
        "purge only",
        (None, None),
    );
    seed_bot_message(
        &db,
        "bot-q",
        "conv-a",
        1,
        "user",
        "archive only",
        (None, None),
    );
    seed_room(&db, "room-p");
    seed_room_message(&db, "room-p", "rp1", "owner", 0, 100, "room purge only");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO history_purge (kind, owner_id, cursor_seq, requested_ms, done, finished_ms)
             VALUES ('bot_conversation', 'conv-p', -1, 1, 0, NULL), ('room', 'room-p', -1, 1, 0, NULL)",
            [],
        )?;
        conn.execute(
            "UPDATE bot_conversations SET archived_at = 5 WHERE conversation_id = 'conv-a'",
            [],
        )?;
        Ok(())
    })
    .expect("seed purge rows");
    assert!(
        db.bot_conversation_user_messages("bot-q", "conv-p")
            .expect("p")
            .is_empty()
    );
    assert!(
        db.bot_conversation_user_messages("bot-q", "conv-a")
            .expect("a")
            .is_empty()
    );
    assert!(db.room_owner_messages("room-p").expect("room").is_empty());
}

#[test]
fn decision_metrics_reject_open_key_sets_and_contradictory_selection() {
    let db = open_db();
    let mut bad_code = metrics_row("k-code", "session", 1);
    bad_code
        .codes
        .insert("a sentence the owner wrote".to_string(), 1);
    assert!(db.insert_decision_card_metrics(&bad_code).is_err());
    let mut bad_kind = metrics_row("k-kind", "session", 1);
    bad_kind.kinds.insert("c:/private/path".to_string(), 1);
    assert!(db.insert_decision_card_metrics(&bad_kind).is_err());
    assert_eq!(
        db.decision_metrics_summary(None, None)
            .expect("summary")
            .card_count,
        0
    );

    db.insert_decision_card_metrics(&metrics_row("k1", "session", 1))
        .expect("insert");
    assert!(
        db.record_decision_card_selection("k1", 5, None, Some(true))
            .is_err(),
        "a recommendation flag needs a known option index"
    );
    assert!(
        db.record_decision_card_selection("k1", 5, None, None)
            .expect("unknown index"),
        "the rejected call must not have consumed the first selection"
    );
}

#[test]
fn interrupt_turns_create_no_user_message_item_even_for_the_owner() {
    let db = open_db();
    let sid = new_session(&db);
    append(&db, &sid, "owner prompt", TurnOrigin::Owner);
    let before = db.session_owner_messages(&sid).expect("corpus").len();
    let count_items = || -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM items WHERE session_id = ?1 AND kind = 'user_message'",
                [&sid],
                |r| r.get(0),
            )?)
        })
        .expect("count")
    };
    let items_before = count_items();
    let reply = db
        .append_session_turn_message(&sid, "interrupt", &json!({}), TurnOrigin::Owner)
        .expect("interrupt");
    assert!(reply["itemId"].is_null());
    assert_eq!(count_items(), items_before);
    assert_eq!(
        db.session_owner_messages(&sid).expect("corpus").len(),
        before
    );
}
