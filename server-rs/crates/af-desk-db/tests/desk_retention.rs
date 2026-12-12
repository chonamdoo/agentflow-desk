#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use af_desk_db::history_paging::{
    ChainPassReserveOutcome, TOOL_OUTPUT_PREVIEW_MAX_BYTES, TOOL_OUTPUT_STORED_MAX_BYTES,
    parse_decimal_cursor, parse_history_page_limit,
};
use af_desk_db::storage_maintenance::{
    EVENTS_MIN_RETAIN_ROWS, MAINTENANCE_BATCH_ROWS, StagedAutoVacuumOutcome,
    migrate_db_to_incremental_auto_vacuum_staged,
};
use af_desk_db::write::now_millis;
use af_desk_db::{BotMessagePhase, DeskDb};
use af_redact::RedactedText;
use chrono::{Duration as ChronoDuration, Utc};
use rusqlite::{Connection, params};
use serde_json::json;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn open_temp_db(tag: &str) -> (PathBuf, PathBuf, DeskDb) {
    let root = std::env::temp_dir().join(format!("desk-retention-{tag}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("create temp root");
    let db_path = root.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open temp db");
    (root, db_path, db)
}

#[test]
fn room_message_index_used_and_bot_stream_survives_full_vacuum() {
    let (root, db_path, db) = open_temp_db("vacuum-stream");

    let auto_vac: i64 = db
        .with_conn(|conn| Ok(conn.query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))?))
        .expect("check auto_vacuum");
    assert_eq!(
        auto_vac, 2,
        "brand-new DB must initialize with auto_vacuum=INCREMENTAL"
    );

    let bot = db
        .create_bot(&json!({
            "botId": "bot-stream-1",
            "displayName": "Stream Bot",
            "role": "researcher"
        }))
        .expect("create bot");
    assert_eq!(bot["botId"], "bot-stream-1");

    let run = db
        .create_bot_run(
            "bot-stream-1",
            &json!({ "domain": "research", "prompt": "test" }),
        )
        .expect("create bot run");
    let run_id = run["runId"].as_str().expect("runId").to_string();

    db.with_conn(|conn| {
        for seq in 2..=5i64 {
            conn.execute(
                "INSERT INTO bot_run_events (run_id, seq, type, payload_json, at, prev_sha256, sha256)
                 VALUES (?1, ?2, 'bot.progress', '{\"ok\":true}', ?3, ?4, ?5)",
                params![
                    run_id,
                    seq,
                    now_millis(),
                    "0".repeat(64),
                    format!("{seq:064x}"),
                ],
            )?;
        }
        Ok(())
    })
    .expect("seed bot_run_events");

    let before_head = db
        .head_bot_run_event_rowid("bot-stream-1")
        .expect("head before vacuum");
    let before_events = db
        .list_bot_run_events_in_range("bot-stream-1", 0, before_head, 100)
        .expect("list before vacuum");
    let before_ids: Vec<i64> = before_events.iter().map(|e| e.rowid).collect();
    assert!(!before_ids.is_empty());

    db.with_conn(|conn| {
        conn.execute_batch("VACUUM;")?;
        Ok(())
    })
    .expect("run full VACUUM");

    let after_head = db
        .head_bot_run_event_rowid("bot-stream-1")
        .expect("head after vacuum");
    let after_events = db
        .list_bot_run_events_in_range("bot-stream-1", 0, after_head, 100)
        .expect("list after vacuum");
    let after_ids: Vec<i64> = after_events.iter().map(|e| e.rowid).collect();
    assert_eq!(
        before_head, after_head,
        "bot_stream head must survive VACUUM"
    );
    assert_eq!(before_ids, after_ids, "bot_stream IDs must survive VACUUM");

    db.create_or_upsert_p4_room(&json!({
        "roomId": "room-idx-1",
        "name": "Indexed Room",
        "mode": "standup",
        "memberBotIds": ["bot-stream-1"]
    }))
    .expect("create room");

    let plan: String = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "EXPLAIN QUERY PLAN
                 SELECT msg_id FROM p4_room_messages
                 WHERE room_id = 'room-idx-1' AND seq_order < 10
                 ORDER BY seq_order DESC LIMIT 40",
            )?;
            let lines = stmt
                .query_map([], |r| r.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(lines.join("\n"))
        })
        .expect("explain query plan");
    assert!(
        plan.contains("p4_room_messages_room_seq_uniq"),
        "expected unique room_seq index in query plan, got: {plan}"
    );

    drop(db);
    let conn = Connection::open(&db_path).expect("reopen raw sqlite");
    conn.execute_batch("PRAGMA auto_vacuum = NONE; VACUUM;")
        .expect("downgrade to NONE");
    drop(conn);

    let staged = migrate_db_to_incremental_auto_vacuum_staged(&db_path)
        .expect("staged auto_vacuum migration");
    assert!(matches!(staged, StagedAutoVacuumOutcome::Migrated { .. }));
    let reopened = Connection::open(&db_path).expect("reopen migrated");
    let mode_after: i64 = reopened
        .query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))
        .expect("read auto_vacuum");
    assert_eq!(mode_after, 2);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn events_pruning_enforces_watermarks_and_preserves_session_ack_head() {
    let (root, _, db) = open_temp_db("events-prune");
    let old_iso = (Utc::now() - ChronoDuration::days(10)).to_rfc3339();
    let recent_iso = Utc::now().to_rfc3339();
    let cutoff_iso = (Utc::now() - ChronoDuration::days(7)).to_rfc3339();

    let total_rows = (EVENTS_MIN_RETAIN_ROWS + 80) as usize;
    db.with_conn(|conn| {
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        for i in 0..total_rows {
            let ts = if i < 65 { &old_iso } else { &recent_iso };
            let sid = if i == 5 { Some("sess-old-ack") } else { None };
            conn.execute(
                "INSERT INTO events (session_id, type, payload, ts) VALUES (?1, 'test.ev', '{}', ?2)",
                params![sid, ts],
            )?;
            if i == 5 {
                let seq = conn.last_insert_rowid();
                conn.execute(
                    "INSERT OR REPLACE INTO session_event_head (session_id, seq, updated_at) VALUES (?1, ?2, ?3)",
                    params!["sess-old-ack", seq, now_millis()],
                )?;
            }
        }
        conn.execute_batch("COMMIT;")?;
        Ok(())
    })
    .expect("seed events");

    let head = db.head_seq().expect("head_seq");

    let blocked = db
        .prune_events_batch(&cutoff_iso, head, &["realtime_hub"], MAINTENANCE_BATCH_ROWS)
        .expect("prune without consumer mark");
    assert_eq!(
        blocked.deleted_rows, 0,
        "must not prune when required projection_mark consumer is missing"
    );

    db.record_projection_mark("realtime_hub", 40)
        .expect("record consumer mark");
    let capped = db
        .prune_events_batch(&cutoff_iso, head, &["realtime_hub"], MAINTENANCE_BATCH_ROWS)
        .expect("prune up to watermark 40");
    assert!(capped.deleted_rows <= 40 && capped.deleted_rows > 0);

    db.record_projection_mark("realtime_hub", head)
        .expect("advance consumer mark");
    let second = db
        .prune_events_batch(&cutoff_iso, head, &["realtime_hub"], MAINTENANCE_BATCH_ROWS)
        .expect("prune remainder of old rows");
    assert!(second.deleted_rows <= MAINTENANCE_BATCH_ROWS);

    let remaining_events: i64 = db
        .with_conn(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?))
        .expect("count remaining events");
    assert!(
        remaining_events >= EVENTS_MIN_RETAIN_ROWS,
        "must retain at least 10,000 rows, left {remaining_events}"
    );

    let preserved_ack: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT seq FROM session_event_head WHERE session_id = 'sess-old-ack'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("session_event_head preserved");
    assert!(preserved_ack > 0);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn history_purge_temp_blob_ttl_estop_and_tier1_ledger_isolation() {
    let (root, _, db) = open_temp_db("purge-ttl");
    af_desk_db::test_support::seed_room_bots(&db, &["bot-a"]);

    let ledger_dir = root.join("agent-flow").join("runs").join("run-1");
    fs::create_dir_all(&ledger_dir).expect("create fake tier1 dir");
    let ledger_file = ledger_dir.join("ledger.jsonl");
    let ledger_bytes = b"{\"type\":\"run.done\",\"run\":\"run-1\"}\n";
    fs::write(&ledger_file, ledger_bytes).expect("write ledger");

    let attach_dir = root.join("chat-attachments");
    let shot_dir = root.join("bots").join("bot-a").join("screenshots");
    fs::create_dir_all(&attach_dir).expect("create attach dir");
    fs::create_dir_all(&shot_dir).expect("create shot dir");

    let expired_attach = attach_dir.join("old.png");
    let pinned_attach = attach_dir.join("sealed.png");
    let expired_shot = shot_dir.join("shot.png");
    fs::write(&expired_attach, b"expired").expect("write expired attach");
    fs::write(&pinned_attach, b"sealed").expect("write sealed attach");
    fs::write(&expired_shot, b"shot").expect("write shot");

    let past_ms = now_millis() - 10_000;
    db.with_write_tx(|tx| {
        DeskDb::register_temp_blob(
            tx,
            "tb-1",
            "chat-attachments/old.png",
            "chat_attachment",
            past_ms,
        )?;
        DeskDb::register_temp_blob(
            tx,
            "tb-2",
            "chat-attachments/sealed.png",
            "chat_attachment",
            past_ms,
        )?;
        DeskDb::pin_temp_blob(tx, "tb-2", "deliverable.sealed", "deliv-1")?;
        DeskDb::register_temp_blob(
            tx,
            "tb-2",
            "chat-attachments/sealed.png",
            "chat_attachment",
            past_ms + 1,
        )?;
        DeskDb::pin_temp_blob(tx, "tb-2", "deliverable.sealed", "deliv-1")?;
        let ttl: i64 = tx.query_row(
            "SELECT expires_ms FROM temp_blob WHERE id = 'tb-2'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(ttl, past_ms + 1);
        DeskDb::register_temp_blob(
            tx,
            "tb-3",
            "bots/bot-a/screenshots/shot.png",
            "bot_screenshot",
            past_ms,
        )?;
        DeskDb::register_temp_blob(
            tx,
            "tb-bad",
            "agent-flow/runs/run-1/ledger.jsonl",
            "chat_attachment",
            past_ms,
        )
    })
    .expect("register retention fixtures");

    let gc_estop = db
        .reclaim_expired_temp_blobs(&root, now_millis(), true, 50)
        .expect("gc under estop");
    assert_eq!(gc_estop.deleted_files, 1);
    assert_eq!(gc_estop.skipped_estop_screenshots, 1);
    assert_eq!(gc_estop.skipped_pinned, 1);
    assert!(!expired_attach.exists());
    assert!(pinned_attach.exists(), "pinned sealed file must survive");
    assert!(
        expired_shot.exists(),
        "estop=1 must preserve bot_screenshot"
    );
    assert_eq!(
        fs::read(&ledger_file).expect("read tier1 ledger"),
        ledger_bytes,
        "Tier 1 agent-flow ledger must never be touched"
    );

    let gc_normal = db
        .reclaim_expired_temp_blobs(&root, now_millis(), false, 50)
        .expect("gc normal");
    assert_eq!(gc_normal.deleted_files, 1);
    assert!(!expired_shot.exists());
    assert!(pinned_attach.exists());

    db.create_or_upsert_p4_room(&json!({
        "roomId": "room-purge-1",
        "name": "Purge Target",
        "mode": "coordinator",
        "memberBotIds": ["bot-a"]
    }))
    .expect("create room");
    for idx in 0..65 {
        db.send_p4_room_message("room-purge-1", &json!({ "content": format!("msg {idx}") }))
            .expect("send room msg");
    }
    db.enqueue_history_purge("room", "room-purge-1")
        .expect("enqueue purge");
    assert!(db.get_p4_room("room-purge-1").is_err());

    let batch1 = db.run_history_purge_batch(50).expect("purge batch 1");
    assert_eq!(batch1.deleted_rows, 50);
    assert_eq!(batch1.jobs_completed, 0);
    let batch2 = db.run_history_purge_batch(50).expect("purge batch 2");
    assert_eq!(batch2.deleted_rows, 15);
    assert_eq!(batch2.jobs_completed, 1);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn chain_pass_prevents_double_charge_and_tool_blobs_and_paging_work() {
    let (root, _, db) = open_temp_db("chain-pass-paging");
    af_desk_db::test_support::seed_room_bots(&db, &["bot-a"]);

    let created = db
        .create_or_upsert_p4_room(&json!({
            "roomId": "room-pass-1",
            "name": "Budget Room",
            "mode": "pipeline",
            "memberBotIds": ["bot-a"],
            "chainTokenBudget": 1000,
            "starterPrompt": "hello"
        }))
        .expect("create room");
    let chain_id = created["activeChainId"]
        .as_str()
        .expect("chain_id")
        .to_string();

    let r1 = db
        .reserve_chain_pass(&chain_id, "pass-1", 400)
        .expect("reserve 400");
    assert!(matches!(r1, ChainPassReserveOutcome::Reserved { .. }));
    let r1_dup = db
        .reserve_chain_pass(&chain_id, "pass-1", 400)
        .expect("idempotent reserve");
    assert!(matches!(
        r1_dup,
        ChainPassReserveOutcome::Reserved {
            pending_reserved: 400,
            ..
        }
    ));

    let over = db
        .reserve_chain_pass(&chain_id, "pass-2", 700)
        .expect("over budget reserve");
    assert!(matches!(
        over,
        ChainPassReserveOutcome::BudgetExceeded { .. }
    ));

    let s1 = db
        .settle_chain_pass(&chain_id, "pass-1", 350)
        .expect("settle once");
    assert!(!s1.already_settled);
    assert_eq!(s1.tokens_used, 350);

    let s1_dup = db
        .settle_chain_pass(&chain_id, "pass-1", 350)
        .expect("duplicate settle must not double-charge");
    assert!(s1_dup.already_settled);
    assert_eq!(s1_dup.tokens_used, 350);

    let oversized = format!(
        "secret=sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF {}",
        "z".repeat(90_000)
    );
    let stored = db
        .store_tool_output_blob("room_message", "rmsg-1", &oversized)
        .expect("store blob");
    assert_eq!(stored.stored_bytes, TOOL_OUTPUT_STORED_MAX_BYTES);
    assert!(stored.truncated);
    assert_eq!(stored.preview.len(), TOOL_OUTPUT_PREVIEW_MAX_BYTES);
    assert!(stored.preview_truncated);
    assert!(!stored.preview.contains("sk-ant-api03"));

    let fetched = db
        .get_tool_output_blob(&stored.blob_id)
        .expect("fetch blob");
    assert_eq!(fetched["byteLen"], TOOL_OUTPUT_STORED_MAX_BYTES as i64);
    assert_eq!(fetched["truncated"], true);
    assert!(
        !fetched["content"]
            .as_str()
            .unwrap_or("")
            .contains("sk-ant-api03")
    );

    let summary = RedactedText::redact("Clean summary without secrets");
    db.upsert_prompt_checkpoint("chain", &chain_id, 5, "hash123", 1, &summary)
        .expect("save chain checkpoint");
    let cp = db
        .get_prompt_checkpoint("chain", &chain_id)
        .expect("read checkpoint")
        .expect("checkpoint exists");
    assert_eq!(cp.through_seq, 5);
    assert_eq!(cp.summary, "Clean summary without secrets");

    assert_eq!(parse_decimal_cursor("42").expect("cursor"), 42);
    assert!(parse_decimal_cursor("-1").is_err());
    assert!(parse_decimal_cursor("abc").is_err());
    assert_eq!(parse_history_page_limit(None).expect("default"), 40);
    assert!(parse_history_page_limit(Some("0")).is_err());
    assert!(parse_history_page_limit(Some("101")).is_err());

    let bot = db
        .create_bot(&json!({
            "botId": "bot-page-1",
            "displayName": "Page Bot",
            "role": "researcher"
        }))
        .expect("create bot");
    assert_eq!(bot["botId"], "bot-page-1");
    db.with_conn(|conn| {
        for (conv, count) in [("conv-a", 3i64), ("conv-b", 6i64)] {
            conn.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
                 VALUES (?1, 'bot-page-1', ?1, 1000, 1000)",
                [conv],
            )?;
            for seq in 1..=count {
                conn.execute(
                    "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at)
                     VALUES (?1, ?2, 'bot-page-1', ?3, 'user', ?4, ?5)",
                    params![format!("{conv}-m-{seq}"), conv, seq, format!("{conv} msg {seq}"), 1000 + seq],
                )?;
            }
        }
        Ok(())
    })
    .expect("seed two conversations with colliding seq");

    let p1 = db
        .list_bot_chat_messages_page("bot-page-1", None, None, 4)
        .expect("page 1");
    assert_eq!(p1["conversationId"], "conv-b");
    let p1_msgs = p1["messages"].as_array().expect("msgs");
    assert_eq!(p1_msgs.len(), 4);
    assert!(p1_msgs.iter().all(|m| m["conversationId"] == "conv-b"));
    assert_eq!(p1["hasMore"], true);
    let cursor1 = p1["nextBeforeSeq"]
        .as_str()
        .expect("decimal string cursor")
        .parse::<i64>()
        .expect("parse cursor");
    let p2 = db
        .list_bot_chat_messages_page("bot-page-1", None, Some(cursor1), 4)
        .expect("page 2");
    assert_eq!(p2["conversationId"], "conv-b");
    let p2_msgs = p2["messages"].as_array().expect("msgs");
    assert_eq!(p2_msgs.len(), 2);
    assert!(p2_msgs.iter().all(|m| m["conversationId"] == "conv-b"));
    assert_eq!(p2["hasMore"], false);

    let conv_a_page = db
        .list_bot_chat_messages_page("bot-page-1", Some("conv-a"), None, 10)
        .expect("explicit conv-a page");
    assert_eq!(conv_a_page["conversationId"], "conv-a");
    assert_eq!(
        conv_a_page["messages"]
            .as_array()
            .expect("conv-a msgs")
            .len(),
        3
    );

    let _ = fs::remove_dir_all(root);
}

#[test]
fn temp_blob_gc_avoids_starvation_checkpoint_rolls_tail_and_archived_bot_filter_precedes_cap() {
    let root = std::env::temp_dir().join(format!(
        "desk-ret-gc-roll-{}",
        af_desk_db::write::new_uuid()
    ));
    fs::create_dir_all(&root).expect("create root");
    let db_path = root.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");

    let att_dir = root.join("chat-attachments");
    let shot_dir = root.join("bots").join("bot-s").join("screenshots");
    fs::create_dir_all(&att_dir).expect("att dir");
    fs::create_dir_all(&shot_dir).expect("shot dir");

    let old_ts = now_millis() - 100_000;
    for idx in 0..55usize {
        let pinned_rel = format!("chat-attachments/pinned-{idx}.bin");
        fs::write(root.join(&pinned_rel), b"keep").expect("write pinned");
        let pid = format!("tb-pin-{idx}");
        db.with_write_tx(|tx| {
            DeskDb::register_temp_blob(
                tx,
                &pid,
                &pinned_rel,
                "chat_attachment",
                old_ts + idx as i64,
            )?;
            DeskDb::pin_temp_blob(tx, &pid, "deliverable.sealed", &format!("deliv-{idx}"))
        })
        .expect("register and pin blob");
    }
    for idx in 0..55usize {
        let shot_rel = format!("bots/bot-s/screenshots/shot-{idx}.png");
        fs::write(root.join(&shot_rel), b"shot").expect("write shot");
        db.with_write_tx(|tx| {
            DeskDb::register_temp_blob(
                tx,
                &format!("tb-shot-{idx}"),
                &shot_rel,
                "bot_screenshot",
                old_ts + 100 + idx as i64,
            )
        })
        .expect("register shot");
    }
    db.with_write_tx(|tx| {
        DeskDb::register_temp_blob(
            tx,
            "tb-bad-path",
            "../outside/escape.txt",
            "chat_attachment",
            old_ts + 200,
        )
    })
    .expect("register bad path");

    let due_rel = "chat-attachments/reclaim-me.bin";
    let due_file = root.join(due_rel);
    fs::write(&due_file, b"expire").expect("write reclaimable");
    db.with_write_tx(|tx| {
        DeskDb::register_temp_blob(tx, "tb-reclaim-1", due_rel, "chat_attachment", old_ts + 300)
    })
    .expect("register reclaimable");

    let gc = db
        .reclaim_expired_temp_blobs(&root, now_millis(), true, 50)
        .expect("gc with estop");
    assert_eq!(gc.deleted_files, 1);
    assert_eq!(gc.skipped_pinned, 55);
    assert_eq!(gc.skipped_estop_screenshots, 55);
    assert!(!due_file.exists());
    let bad_phase: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT phase FROM temp_blob WHERE id = 'tb-bad-path'",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("query quarantined phase");
    assert_eq!(bad_phase, "quarantined");

    let mut existing_summary = String::new();
    for i in 1..=60usize {
        let line = format!("[user #{i}]: {}", "a".repeat(170));
        let rolled = af_desk_db::history_paging::roll_checkpoint_summary(
            if existing_summary.is_empty() {
                None
            } else {
                Some(existing_summary.as_str())
            },
            &[line],
            af_desk_db::history_paging::CONVERSATION_SUMMARY_MAX_BYTES,
        );
        assert!(rolled.len() <= af_desk_db::history_paging::CONVERSATION_SUMMARY_MAX_BYTES);
        existing_summary = rolled;
    }
    assert!(existing_summary.contains("[user #60]:"));

    let raw_secret = format!(
        "prefix-sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF-{}",
        "x".repeat(20_000)
    );
    let stored = db
        .store_tool_output_blob("room_message", "rmsg-src-bytes", &raw_secret)
        .expect("store blob");
    assert_eq!(stored.source_bytes, raw_secret.len());

    db.create_bot(&json!({
        "botId": "bot-target-arch",
        "displayName": "Target Archived Bot",
        "role": "researcher"
    }))
    .expect("create target bot");
    db.create_bot(&json!({
        "botId": "bot-other-arch",
        "displayName": "Other Archived Bot",
        "role": "researcher"
    }))
    .expect("create other bot");

    let now = now_millis();
    db.create_or_upsert_p4_room(&json!({
        "roomId": "room-target-arch",
        "name": "Target Archived",
        "mode": "pipeline",
        "members": ["bot-target-arch"]
    }))
    .expect("create target room");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE p4_rooms SET state = 'ARCHIVED', archived_at = ?1, updated_at = ?1 WHERE room_id = 'room-target-arch'",
            params![now - 10_000],
        )?;
        Ok(())
    })
    .expect("archive target room");
    for i in 0..105i64 {
        let rid = format!("room-other-arch-{i:03}");
        db.create_or_upsert_p4_room(&json!({
            "roomId": rid,
            "name": format!("Other {i}"),
            "mode": "pipeline",
            "members": ["bot-other-arch"]
        }))
        .expect("create other room");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE p4_rooms SET state = 'ARCHIVED', archived_at = ?1, updated_at = ?1 WHERE room_id = ?2",
                params![now - 100 + i, rid],
            )?;
            Ok(())
        })
        .expect("archive other room");
    }

    let filtered = db
        .list_p4_rooms_filtered(Some("bot-target-arch"), true)
        .expect("list filtered rooms");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0]["roomId"], "room-target-arch");

    db.create_or_upsert_p4_room(&json!({
        "roomId": "room-purge-guard",
        "name": "Purge Guard",
        "mode": "pipeline",
        "members": ["bot-target-arch"]
    }))
    .expect("create purge guard room");
    db.enqueue_history_purge("room", "room-purge-guard")
        .expect("enqueue purge");
    let append_err = db.send_p4_room_message(
        "room-purge-guard",
        &json!({ "content": "should reject during purge" }),
    );
    assert!(append_err.is_err());

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO usage_ledger (
                session_id, turn_id, thread_id, provider, model, role, source,
                input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
                ts, updated_at
             ) VALUES
             ('bot:bot-target-arch', 'turn-big', 'conv-usage-1', 'claude', 'claude-sonnet-4-5', 'researcher', 'bot', 92000, 500, 3000, 0, 0, '2026-12-01T00:00:01Z', '2026-12-01T00:00:01Z'),
             ('bot:bot-target-arch', 'turn-pass1', 'conv-usage-1', 'claude', 'claude-sonnet-4-5', 'researcher', 'bot', 450, 80, 0, 0, 0, '2026-12-01T00:00:02Z', '2026-12-01T00:00:02Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed usage_ledger rows");
    let latest_input = db
        .latest_bot_conversation_input_tokens("bot-target-arch", "conv-usage-1")
        .expect("query latest turn input tokens");
    assert_eq!(latest_input, 450);

    let wal_busy_path = root.join("wal-busy.db");
    {
        let writer = af_desk_db::rusqlite::Connection::open(&wal_busy_path).expect("open wal db");
        writer
            .execute_batch(
                "PRAGMA auto_vacuum = NONE;
                 PRAGMA journal_mode = WAL;
                 CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT);
                 INSERT INTO t VALUES (1, 'v1');",
            )
            .expect("seed wal db");
        let reader = af_desk_db::rusqlite::Connection::open(&wal_busy_path).expect("open reader");
        reader
            .execute_batch("BEGIN DEFERRED; SELECT COUNT(*) FROM t;")
            .expect("hold read txn");
        writer
            .execute("INSERT INTO t VALUES (2, 'v2')", [])
            .expect("write uncheckpointed wal frame");
        let err = migrate_db_to_incremental_auto_vacuum_staged(&wal_busy_path)
            .expect_err("must fail closed when WAL checkpoint cannot truncate");
        assert!(
            err.to_string().contains("wal_checkpoint_incomplete")
                || err.to_string().contains("Incomplete WAL checkpoint"),
            "unexpected error: {err}"
        );
        reader.execute_batch("COMMIT;").expect("release read txn");
        drop(reader);
        drop(writer);
    }
    let after_release = af_desk_db::rusqlite::Connection::open(&wal_busy_path).expect("reopen");
    let rows_intact: i64 = after_release
        .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
        .expect("count intact rows");
    assert_eq!(
        rows_intact, 2,
        "live DB and WAL frames must remain completely intact on abort"
    );

    let _ = fs::remove_dir_all(root);
}

#[test]
fn prompt_checkpoint_cas_is_monotonic_and_rejects_stale_regression() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let sum50 = RedactedText::redact("Authoritative summary at seq 50");
    let advanced_initial = db
        .upsert_prompt_checkpoint("conversation", "conv-cas", 50, "hash-50", 1, &sum50)
        .expect("commit seq 50");
    assert!(advanced_initial);

    let sum30 = RedactedText::redact("Stale summary at seq 30");
    let advanced_stale = db
        .upsert_prompt_checkpoint("conversation", "conv-cas", 30, "hash-30", 1, &sum30)
        .expect("attempt stale seq 30");
    assert!(!advanced_stale);

    let after_stale = db
        .get_prompt_checkpoint("conversation", "conv-cas")
        .expect("read checkpoint")
        .expect("checkpoint present");
    assert_eq!(after_stale.through_seq, 50);
    assert_eq!(after_stale.summary, "Authoritative summary at seq 50");
    assert_eq!(after_stale.source_hash, "hash-50");

    let sum50_dup = RedactedText::redact("Equal seq 50 overwrite attempt");
    let advanced_equal = db
        .upsert_prompt_checkpoint("conversation", "conv-cas", 50, "hash-50-dup", 1, &sum50_dup)
        .expect("attempt equal seq 50");
    assert!(!advanced_equal);
    let after_equal = db
        .get_prompt_checkpoint("conversation", "conv-cas")
        .expect("read checkpoint")
        .expect("checkpoint present");
    assert_eq!(after_equal.summary, "Authoritative summary at seq 50");

    let sum60 = RedactedText::redact("Newer summary at seq 60");
    let advanced_newer = db
        .upsert_prompt_checkpoint("conversation", "conv-cas", 60, "hash-60", 1, &sum60)
        .expect("commit seq 60");
    assert!(advanced_newer);
    let after_newer = db
        .get_prompt_checkpoint("conversation", "conv-cas")
        .expect("read checkpoint")
        .expect("checkpoint present");
    assert_eq!(after_newer.through_seq, 60);
    assert_eq!(after_newer.summary, "Newer summary at seq 60");
}

#[test]
fn list_prior_bot_chat_messages_enforces_dc1_filter_and_revisions_emitted_consistently() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    db.create_bot(&json!({
        "botId": "bot-dc1-rev",
        "displayName": "DC1 Bot",
        "role": "researcher"
    }))
    .expect("create bot");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
             VALUES ('conv-dc1', 'bot-dc1-rev', 'DC1 Conv', 1000, 1000)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at)
             VALUES ('m-normal-1', 'conv-dc1', 'bot-dc1-rev', 1, 'user', 'Normal user message', 1001)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_approval_id, created_at)
             VALUES ('m-apr-2', 'conv-dc1', 'bot-dc1-rev', 2, 'assistant', 'Approval bridge row', 'apr-123', 1002)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_run_id, created_at)
             VALUES ('m-run-3', 'conv-dc1', 'bot-dc1-rev', 3, 'assistant', 'Coding run bridge row', 'run-456', 1003)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, phase, created_at)
             VALUES ('m-normal-4', 'conv-dc1', 'bot-dc1-rev', 4, 'assistant', 'Normal assistant reply', 'pending', 1004)",
            [],
        )?;
        Ok(())
    })
    .expect("seed dc1 rows");

    let prior = db
        .list_prior_bot_chat_messages("bot-dc1-rev", "conv-dc1", 10, 20)
        .expect("list prior messages");
    let seqs: Vec<i64> = prior.iter().filter_map(|m| m["seq"].as_i64()).collect();
    assert_eq!(seqs, vec![4, 1]);

    db.update_bot_chat_message_content_with_phase_and_tool_events(
        "m-normal-4",
        "Updated reply v1",
        BotMessagePhase::Pass1,
        &[],
    )
    .expect("update v1");
    db.update_bot_chat_message_content_with_phase_and_tool_events(
        "m-normal-4",
        "Updated reply v2",
        BotMessagePhase::Done,
        &[],
    )
    .expect("update v2");

    let listed = db
        .list_bot_chat_messages("bot-dc1-rev", Some("conv-dc1"))
        .expect("list legacy bot messages");
    let updated_row = listed
        .iter()
        .find(|m| m["messageId"].as_str() == Some("m-normal-4"))
        .expect("find m-normal-4");
    assert_eq!(updated_row["contentRevision"], 2);
    let user_row = listed
        .iter()
        .find(|m| m["messageId"].as_str() == Some("m-normal-1"))
        .expect("find m-normal-1");
    assert_eq!(user_row["contentRevision"], 0);

    let event_revs: Vec<i64> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT payload FROM events
                 WHERE type = 'bot.chat.message'
                 ORDER BY seq ASC",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows
                .into_iter()
                .filter_map(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .filter(|v| v["messageId"].as_str() == Some("m-normal-4"))
                .filter_map(|v| v["contentRevision"].as_i64())
                .collect())
        })
        .expect("query event revisions");
    assert_eq!(event_revs, vec![1, 2]);
}
