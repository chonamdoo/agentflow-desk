#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::Connection;
use af_desk_db::write::new_uuid;
use af_desk_db::write_bots::ConsumeBotApprovalInput;
use af_desk_db::write_sessions::repair_empty_waiting_sessions_on_conn;
use af_desk_db::{DbError, DeskDb};
use serde_json::{Value, json};

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn writes_sessions_inbox_conflicts_factory_and_enforces_bot_security_guards() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");

    let (session, seq1) = db
        .create_session(
            &json!({
                "role": "orchestrator",
                "title": "Main Orchestrator",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    assert!(seq1 >= 1);

    let (updated, _) = db
        .update_session(
            &session.id,
            &json!({ "title": "Renamed", "planMode": true }),
        )
        .expect("update session");
    assert_eq!(updated.title.as_deref(), Some("Renamed"));
    assert!(updated.plan_mode);

    let (_, queue) = db
        .enqueue_session_message_with_sender(
            &session.id,
            &json!({ "text": "hello" }),
            Some("human"),
            &[],
            None,
            None,
        )
        .expect("enqueue");
    assert_eq!(queue.len(), 1);
    let qid = queue[0].id.clone();
    let queue_after_edit = db
        .update_queued_message_with_publish(
            &session.id,
            &qid,
            &json!({ "text": "edited" }),
            &[],
            true,
            None,
        )
        .expect("edit queue");
    assert_eq!(queue_after_edit[0].input["text"], "edited");
    let (popped, remaining) = db
        .delete_or_send_queued_message_checked(&session.id, &qid, true, true)
        .expect("send now");
    assert!(popped.is_some());
    assert!(remaining.is_empty());

    let (_, _) = db.set_session_archived(&session.id, true).expect("archive");
    let archived_err = db
        .append_session_turn_message(
            &session.id,
            "steer",
            &json!({ "text": "late" }),
            TurnOrigin::Host,
        )
        .expect_err("archived role session must fail");
    assert!(matches!(
        archived_err,
        DbError::Conflict {
            code: "role_session_archived",
            ..
        }
    ));

    let bot = db
        .create_bot(&json!({
            "slug": "ops-bot",
            "displayName": "Ops Bot",
            "kind": "specialist",
            "role": "ops"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    let run = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "custom" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create run");
    let run_id = run["runId"].as_str().expect("runId").to_string();
    let step_id = run["stepId"].as_str().expect("stepId").to_string();

    let email_err = db
        .create_bot_approval(&bot_id, &run_id, &step_id, "send", Some("email"))
        .expect_err("email channel approval must be forbidden");
    assert!(matches!(
        email_err,
        DbError::Forbidden {
            code: "email_approval_channel_forbidden",
            ..
        }
    ));

    let approval = db
        .create_bot_approval(
            &bot_id,
            &run_id,
            &step_id,
            "write_external",
            Some("desktop"),
        )
        .expect("create approval");
    let approval_id = approval["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let approval_sha = approval["payloadSha256"]
        .as_str()
        .expect("payloadSha256")
        .to_string();
    let approval_epoch = approval["policyEpoch"].as_i64().expect("policyEpoch");

    let mismatch_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some("wrong-step"),
            expected_payload_sha256: None,
            expected_policy_epoch: None,
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("step mismatch must conflict");
    assert!(matches!(mismatch_err, DbError::Conflict { .. }));

    let bad_sha_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some("wrong-sha"),
            expected_policy_epoch: Some(approval_epoch),
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("payload sha mismatch must conflict");
    assert!(matches!(bad_sha_err, DbError::Conflict { .. }));

    let bad_epoch_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some(&approval_sha),
            expected_policy_epoch: Some(approval_epoch + 99),
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("policy epoch mismatch must conflict");
    assert!(matches!(bad_epoch_err, DbError::Conflict { .. }));

    let email_consume_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some(&approval_sha),
            expected_policy_epoch: Some(approval_epoch),
            channel: Some("email"),
            actor: "owner",
        })
        .expect_err("email channel must be forbidden on execute");
    assert!(matches!(
        email_consume_err,
        DbError::Forbidden {
            code: "email_approval_channel_forbidden",
            ..
        }
    ));

    let consumed = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: Some(&approval_sha),
            expected_policy_epoch: Some(approval_epoch),
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect("first CAS consume succeeds");
    assert_eq!(consumed["status"], "consumed");

    let double_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some(&step_id),
            expected_payload_sha256: None,
            expected_policy_epoch: None,
            channel: Some("desktop"),
            actor: "owner",
        })
        .expect_err("second CAS consume must conflict");
    assert!(matches!(double_err, DbError::Conflict { .. }));

    let turn1 = db
        .upsert_bot_chat_turn(
            &bot_id,
            &json!({
                "conversationId": "conv-dup",
                "clientMessageId": "cm-1",
                "content": "original text"
            }),
        )
        .expect("first chat turn");
    assert_eq!(turn1["duplicate"], false);
    let turn_dup = db
        .upsert_bot_chat_turn(
            &bot_id,
            &json!({
                "conversationId": "conv-dup",
                "clientMessageId": "cm-1",
                "content": "tampered text"
            }),
        )
        .expect("duplicate chat turn");
    assert_eq!(turn_dup["duplicate"], true);
    assert_eq!(turn_dup["userMessage"]["content"], "original text");
    assert_eq!(
        turn_dup["assistantMessage"]["content"],
        turn1["assistantMessage"]["content"]
    );

    db.set_estop(true).expect("enable estop");
    let estop_err = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "custom" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect_err("estopped bot run must fail");
    assert!(matches!(
        estop_err,
        DbError::Forbidden {
            code: "estop_active",
            ..
        }
    ));
    db.set_estop(false).expect("disable estop");

    let loop_res = db
        .upsert_factory_loop_state("proj-1", "running", &json!({ "concurrency": 2 }))
        .expect("upsert factory loop");
    assert_eq!(loop_res["state"], "running");

    db.with_conn(|conn| {
        let fk_rows: usize = conn
            .prepare("PRAGMA foreign_key_check")?
            .query_map([], |_| Ok(()))?
            .count();
        assert_eq!(fk_rows, 0);
        Ok(())
    })
    .expect("foreign_key_check");
}

#[test]
fn unarchive_keeps_updated_at_so_the_newer_role_session_stays_active() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let tick = || std::thread::sleep(std::time::Duration::from_millis(5));
    let ensure = |force_new: bool| {
        db.ensure_role_session(
            "pm",
            Some("proj-unarchive"),
            force_new,
            &json!({ "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("ensure pm session")
        .0
    };
    let old = ensure(false);
    tick();
    let (archived, _) = db
        .set_session_archived(&old.id, true)
        .expect("archive session");
    assert!(archived.updated_at > old.updated_at);
    tick();
    let new = ensure(true);
    assert_ne!(new.id, old.id);
    tick();

    let before_seq = db.head_seq().expect("head seq before unarchive");
    let err = db
        .set_session_archived(&old.id, false)
        .expect_err("role session unarchive refused");
    assert!(
        matches!(
            err,
            DbError::Conflict {
                code: "role_session_archived",
                ..
            }
        ),
        "{err}"
    );
    let after = db.get_session(&old.id).expect("old session after refusal");
    assert_eq!(after.status, "archived");
    assert_eq!(after.archived_at, archived.archived_at);
    assert_eq!(after.updated_at, archived.updated_at);
    assert_eq!(db.head_seq().expect("head seq after unarchive"), before_seq);
    assert_eq!(
        db.active_role_session_id("pm", Some("proj-unarchive"))
            .expect("active pm session"),
        Some(new.id.clone())
    );
    let (_, pms) = db.role_session_refs().expect("role session refs");
    assert_eq!(pms.get("proj-unarchive"), Some(&new.id));
}

fn pm_chat_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db")
}

fn tick() {
    std::thread::sleep(std::time::Duration::from_millis(5));
}

fn add_pm_chat(db: &DeskDb, project: &str) -> String {
    tick();
    db.create_session(
        &json!({ "projectId": project, "role": "pm", "cwd": "/tmp/ws" }),
        af_desk_db::UsageInitiatorKind::Unknown,
    )
    .expect("create pm chat")
    .0
    .id
}

fn talk_to(db: &DeskDb, session_id: &str) {
    tick();
    db.append_session_turn_message(
        session_id,
        "send",
        &json!({ "text": "hello" }),
        TurnOrigin::Host,
    )
    .expect("send");
    db.append_session_turn_message(session_id, "interrupt", &json!({}), TurnOrigin::Host)
        .expect("interrupt");
}

fn set_archived(db: &DeskDb, session_id: &str, archived: bool) {
    tick();
    if archived {
        db.set_session_archived(session_id, true)
            .expect("set archived");
    } else {
        db.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE sessions SET archived_at = NULL, status = 'idle' WHERE id = ?1",
                [session_id],
            )?;
            assert_eq!(changed, 1);
            Ok(())
        })
        .expect("reopen role session row");
    }
}

fn assert_project_pm(db: &DeskDb, project: &str, expected: &str) {
    assert_eq!(
        db.active_role_session_id("pm", Some(project))
            .expect("receiving pm chat"),
        Some(expected.to_string()),
        "chat that receives project words"
    );
    let (_, pms) = db.role_session_refs().expect("role session refs");
    assert_eq!(
        pms.get(project).map(String::as_str),
        Some(expected),
        "chat that screens show"
    );
}

#[test]
fn newest_created_pm_chat_receives_project_words() {
    let db = pm_chat_db();
    let project = "proj-newest";
    let old = add_pm_chat(&db, project);
    talk_to(&db, &old);
    let new = add_pm_chat(&db, project);
    talk_to(&db, &new);
    assert_project_pm(&db, project, &new);

    talk_to(&db, &old);
    assert_project_pm(&db, project, &new);

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET provider = 'unlisted-local-model' WHERE id = ?1",
            [&new],
        )?;
        Ok(())
    })
    .expect("unlisted provider");
    assert_project_pm(&db, project, &new);

    set_archived(&db, &old, true);
    set_archived(&db, &old, false);
    assert_project_pm(&db, project, &new);

    set_archived(&db, &new, true);
    assert_project_pm(&db, project, &old);
    set_archived(&db, &new, false);
    assert_project_pm(&db, project, &new);

    talk_to(&db, &old);
    let (_, _, archived_primary) = db
        .ensure_role_session_with_archived(
            "pm",
            Some(project),
            true,
            &json!({ "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("start fresh");
    assert_eq!(archived_primary.into_iter().next(), Some(new));
}

#[test]
fn pm_chats_created_at_the_same_time_are_picked_the_same_way_everywhere() {
    let db = pm_chat_db();
    let project = "proj-same-time";
    let mut ids = [add_pm_chat(&db, project), add_pm_chat(&db, project)];
    ids.sort();
    let [low, high] = ids;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET created_at = '2026-12-23T00:00:00+00:00' WHERE id IN (?1, ?2)",
            [&low, &high],
        )?;
        conn.execute(
            "UPDATE sessions SET updated_at = '2999-01-01T00:00:00+00:00' WHERE id = ?1",
            [&low],
        )?;
        Ok(())
    })
    .expect("same creation time");
    assert_project_pm(&db, project, &high);
}

#[test]
fn empty_pm_chat_cleanup_keeps_the_newest_created_one() {
    let db = pm_chat_db();
    let project = "proj-empty";
    let old = add_pm_chat(&db, project);
    let new = add_pm_chat(&db, project);
    set_archived(&db, &old, true);
    set_archived(&db, &old, false);

    let (kept, _) = db
        .ensure_role_session(
            "pm",
            Some(project),
            false,
            &json!({ "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("ensure pm chat");
    assert_eq!(kept.id, new);
    assert!(
        db.get_session(&old)
            .expect("old chat")
            .archived_at
            .is_some()
    );
}

#[test]
fn session_lifecycle_statuses_default_and_transition_without_false_waiting() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");

    let (created, _) = db
        .create_session(
            &json!({
                "role": "worker",
                "title": "Fresh Worker",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    assert_eq!(created.status, "idle");

    let (pm_session, _) = db
        .ensure_role_session(
            "pm",
            Some("proj-idle"),
            false,
            &json!({ "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("ensure pm session");
    assert_eq!(pm_session.status, "idle");

    let (forked, _) = db
        .fork_session(
            &created.id,
            &json!({}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("fork session");
    assert_eq!(forked.status, "idle");

    let (archived, _) = db
        .set_session_archived(&created.id, true)
        .expect("archive session");
    assert_eq!(archived.status, "archived");
    let (unarchived, _) = db
        .set_session_archived(&created.id, false)
        .expect("unarchive session");
    assert_eq!(unarchived.status, "idle");

    let send_res = db
        .append_session_turn_message(
            &created.id,
            "send",
            &json!({ "text": "go" }),
            TurnOrigin::Host,
        )
        .expect("send turn");
    assert_eq!(send_res["status"], "running");
    assert_eq!(db.get_session(&created.id).expect("get").status, "running");

    let steer_res = db
        .append_session_turn_message(
            &created.id,
            "steer",
            &json!({ "text": "adjust" }),
            TurnOrigin::Host,
        )
        .expect("steer turn");
    assert_eq!(steer_res["status"], "running");
    assert_eq!(db.get_session(&created.id).expect("get").status, "running");

    let interrupt_res = db
        .append_session_turn_message(&created.id, "interrupt", &json!({}), TurnOrigin::Host)
        .expect("interrupt turn");
    assert_eq!(interrupt_res["status"], "idle");
    assert!(interrupt_res["itemId"].is_null());
    assert_eq!(db.get_session(&created.id).expect("get").status, "idle");
    let turns_after_int = db.list_turns(&created.id).expect("turns");
    assert!(
        turns_after_int
            .iter()
            .all(|t| t.status == "interrupted" && t.completed_at.is_some())
    );
    let items_after_int = db.list_items(&created.id).expect("items");
    assert!(
        items_after_int
            .iter()
            .all(|it| it.item["kind"] == "user_message")
    );

    let stop_res = db
        .append_session_turn_message(&created.id, "stop", &json!({}), TurnOrigin::Host)
        .expect("stop turn");
    assert_eq!(stop_res["status"], "stopped");
    assert_eq!(db.get_session(&created.id).expect("get").status, "stopped");

    let compact_res = db
        .append_session_turn_message(&created.id, "compact", &json!({}), TurnOrigin::Host)
        .expect("compact turn");
    assert_eq!(compact_res["status"], "idle");
    assert_eq!(db.get_session(&created.id).expect("get").status, "idle");
}

#[test]
fn repairs_empty_waiting_sessions_on_ensure_and_db_open() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_dir =
        std::env::temp_dir().join(format!("af-desk-db-repair-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&tmp_dir).expect("create temp dir");
    let db_path = tmp_dir.join("agentflow.db");
    let mig = migrations_dir();

    let db = DeskDb::open(&db_path, Some(&mig)).expect("open file db");
    let (empty_pm, _) = db
        .create_session(
            &json!({
                "projectId": "proj-heal",
                "role": "pm",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create empty waiting pm");
    assert_eq!(empty_pm.status, "waiting");

    let (with_turn, _) = db
        .create_session(
            &json!({
                "projectId": "proj-heal",
                "role": "worker",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create waiting worker with turn");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) \
             VALUES (?1, 't1', 'th1', 'running', '2026-11-29T00:00:00Z')",
            [&with_turn.id],
        )?;
        Ok(())
    })
    .expect("insert turn");

    let (with_inbox, _) = db
        .create_session(
            &json!({
                "projectId": "proj-heal",
                "role": "worker",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create waiting worker with open inbox");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, title, project_id, session_id, created_at, updated_at) \
             VALUES ('in-open', 'approval', 'open', 'Approve', 'proj-heal', ?1, '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
            [&with_inbox.id],
        )?;
        Ok(())
    })
    .expect("insert open inbox item");

    let (with_resolved_inbox, _) = db
        .create_session(
            &json!({
                "projectId": "proj-heal",
                "role": "worker",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create waiting worker with resolved inbox");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, title, project_id, session_id, created_at, updated_at, resolved_at) \
             VALUES ('in-done', 'approval', 'resolved', 'Approved', 'proj-heal', ?1, '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z', '2026-11-29T00:01:00Z')",
            [&with_resolved_inbox.id],
        )?;
        Ok(())
    })
    .expect("insert resolved inbox item");

    let (ensured_pm, seq) = db
        .ensure_role_session(
            "pm",
            Some("proj-heal"),
            false,
            &json!({}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("ensure heals empty pm");
    assert_eq!(seq, 0);
    assert_eq!(ensured_pm.id, empty_pm.id);
    assert_eq!(ensured_pm.status, "idle");
    assert_eq!(
        db.get_session(&with_turn.id).expect("turn").status,
        "waiting"
    );
    assert_eq!(
        db.get_session(&with_inbox.id).expect("inbox").status,
        "waiting"
    );
    assert_eq!(
        db.get_session(&with_resolved_inbox.id)
            .expect("resolved inbox")
            .status,
        "idle"
    );

    let (rebroken, _) = db
        .create_session(
            &json!({
                "projectId": "proj-reopen",
                "role": "pm",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create second empty waiting pm");
    let (with_item, _) = db
        .create_session(
            &json!({
                "projectId": "proj-reopen",
                "role": "worker",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create waiting worker with item");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'it1', 'th1', 't1', 0, 'message', 'completed', '{}', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
            [&with_item.id],
        )?;
        let repaired = repair_empty_waiting_sessions_on_conn(conn)?;
        assert_eq!(repaired, 2);
        Ok(())
    })
    .expect("direct repair call");
    assert_eq!(
        db.get_session(&rebroken.id).expect("rebroken").status,
        "idle"
    );
    assert_eq!(
        db.get_session(&with_item.id).expect("with item").status,
        "idle"
    );

    let (reopen_target, _) = db
        .create_session(
            &json!({
                "projectId": "proj-reopen-2",
                "role": "pm",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create empty waiting before reopen");
    db.close().expect("close db");
    drop(db);

    let reopened = DeskDb::open(&db_path, Some(&mig)).expect("reopen file db");
    assert_eq!(
        reopened
            .get_session(&reopen_target.id)
            .expect("reopened target")
            .status,
        "idle"
    );
    assert_eq!(
        reopened
            .get_session(&with_turn.id)
            .expect("reopened turn")
            .status,
        "waiting"
    );
    assert_eq!(
        reopened
            .get_session(&with_inbox.id)
            .expect("reopened inbox")
            .status,
        "waiting"
    );
    assert_eq!(
        reopened
            .get_session(&with_item.id)
            .expect("reopened item")
            .status,
        "idle"
    );
    reopened.close().expect("close reopened");
    drop(reopened);
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn repairs_waiting_session_with_historical_interrupted_turn_and_zero_open_inbox() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (pm, _) = db
        .create_session(
            &json!({
                "projectId": "proj-hist",
                "role": "pm",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create waiting pm");
    let (still_starting, _) = db
        .create_session(
            &json!({
                "projectId": "proj-hist",
                "role": "worker",
                "status": "waiting",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create waiting worker with starting turn");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) \
             VALUES (?1, 't-int', 'th1', 'interrupted', '2026-11-29T00:00:00Z')",
            [&pm.id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'it-int', 'th1', 't-int', 0, 'interrupt', 'completed', '{}', '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
            [&pm.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) \
             VALUES (?1, 't-start', 'th2', 'starting', '2026-11-29T00:00:00Z')",
            [&still_starting.id],
        )?;
        let repaired = repair_empty_waiting_sessions_on_conn(conn)?;
        assert_eq!(repaired, 1);
        Ok(())
    })
    .expect("repair waiting sessions");

    assert_eq!(db.get_session(&pm.id).expect("pm").status, "idle");
    assert_eq!(
        db.get_session(&still_starting.id).expect("starting").status,
        "waiting"
    );
}

#[test]
fn start_fresh_role_session_replaces_previous_and_repairs_empty_duplicates() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let pid = "proj-pm-dedup";
    db.create_project(&json!({ "id": pid, "name": pid, "path": "/tmp/pm-dedup" }))
        .expect("create project");

    let mut ids = Vec::new();
    for _ in 0..3 {
        let (pm, _) = db
            .ensure_role_session(
                "pm",
                Some(pid),
                true,
                &json!({}),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("start fresh pm");
        assert_eq!(pm.status, "idle");
        ids.push(pm.id);
    }

    let active = db
        .list_sessions(Some(pid), None, None, false)
        .expect("list active");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, ids[2]);
    assert!(
        db.get_session(&ids[0])
            .expect("old 0")
            .archived_at
            .is_some()
    );
    assert!(
        db.get_session(&ids[1])
            .expect("old 1")
            .archived_at
            .is_some()
    );

    for _ in 0..3 {
        db.create_session(
            &json!({
                "projectId": pid,
                "role": "pm",
                "status": "waiting",
                "cwd": "/tmp/pm-dedup"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("inject duplicate empty pm");
    }
    assert_eq!(
        db.list_sessions(Some(pid), None, None, false)
            .expect("before repair")
            .len(),
        4
    );

    let (ensured, _) = db
        .ensure_role_session(
            "pm",
            Some(pid),
            false,
            &json!({}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("ensure deduplicates");
    assert_eq!(ensured.status, "idle");
    let after = db
        .list_sessions(Some(pid), None, None, false)
        .expect("after repair");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, ensured.id);
}

#[test]
fn prior_flag_narrowing_commits_only_when_the_append_adds_a_turn() {
    use af_desk_db::write_sessions::{PriorFlagNarrow, TurnEffortPatch};
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (session, _) = db
        .create_session(
            &json!({ "role": "worker", "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let key = format!("last_turn_prov:{}", session.id);
    let narrow = |previous: &str| Some(format!("{previous}+narrowed"));
    let prior = PriorFlagNarrow {
        key: &key,
        narrow: &narrow,
    };
    let append = |body: &serde_json::Value| {
        db.append_session_turn_with_sender(
            &session.id,
            "messages",
            body,
            (None, &TurnEffortPatch::Unchanged),
            (None, &prior, None, false),
            (TurnOrigin::Owner, true, None),
        )
    };
    let flag = || db.get_policy_flag(&key).expect("read flag");

    let original = json!({ "text": "first", "clientMessageId": "cm-prior" });
    append(&original).expect("first turn");
    assert_eq!(flag(), None);

    db.set_policy_flag(&key, "owner:1").expect("seed flag");
    let rejected = append(&json!({ "text": "busy", "whenBusy": "reject" }))
        .expect_err("reject while a turn is active");
    assert!(matches!(
        rejected,
        DbError::Conflict {
            code: "turn_running",
            ..
        }
    ));
    assert_eq!(flag().as_deref(), Some("owner:1"));

    let conflict = append(&json!({ "text": "again", "clientMessageId": "cm-prior" }))
        .expect_err("same key with different text");
    assert!(matches!(
        conflict,
        DbError::Conflict {
            code: "idempotency_key_conflict",
            ..
        }
    ));
    assert_eq!(flag().as_deref(), Some("owner:1"));

    let duplicate = append(&original).expect("duplicate message");
    assert_eq!(duplicate["duplicate"], true);
    assert_eq!(flag().as_deref(), Some("owner:1"));

    append(&json!({ "text": "accepted" })).expect("accepted turn");
    assert_eq!(flag().as_deref(), Some("owner:1+narrowed"));
}

#[test]
fn prior_flag_narrowing_is_left_unchanged_by_invalid_when_busy_and_rolled_back_with_a_failed_append()
 {
    use af_desk_db::write_sessions::{PriorFlagNarrow, TurnEffortPatch};
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (session, _) = db
        .create_session(
            &json!({ "role": "worker", "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let key = format!("last_turn_prov:{}", session.id);
    let narrow = |previous: &str| Some(format!("{previous}+narrowed"));
    let prior = PriorFlagNarrow {
        key: &key,
        narrow: &narrow,
    };
    let append = |body: serde_json::Value| {
        db.append_session_turn_with_sender(
            &session.id,
            "messages",
            &body,
            (None, &TurnEffortPatch::Unchanged),
            (None, &prior, None, false),
            (TurnOrigin::Owner, true, None),
        )
    };
    let flag = || db.get_policy_flag(&key).expect("read flag");
    db.set_policy_flag(&key, "owner:1").expect("seed flag");

    let invalid = append(json!({ "text": "bad mode", "whenBusy": "sideways" }))
        .expect_err("invalid whenBusy");
    assert!(matches!(
        invalid,
        DbError::InvalidInput {
            code: "invalid_when_busy",
            ..
        }
    ));
    assert_eq!(flag().as_deref(), Some("owner:1"));

    db.with_write_tx(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER block_turn_insert BEFORE INSERT ON turns \
             BEGIN SELECT RAISE(ABORT, 'turn insert blocked'); END;",
        )?;
        Ok(())
    })
    .expect("install trigger");
    let failed = append(json!({ "text": "blocked turn" })).expect_err("turn insert fails");
    assert!(matches!(failed, DbError::Sqlite(_)), "{failed:?}");
    assert_eq!(flag().as_deref(), Some("owner:1"));

    db.with_write_tx(|tx| {
        tx.execute_batch("DROP TRIGGER block_turn_insert;")?;
        Ok(())
    })
    .expect("drop trigger");
    append(json!({ "text": "accepted" })).expect("accepted turn");
    assert_eq!(flag().as_deref(), Some("owner:1+narrowed"));
}

const ROOM_QUEUE_PREFIX: &str = "test_room_queue:r1:";
const ROOM_STEER_KEY: &str = "test_room_steer:r1";

fn room_grant_active_room_db() -> DeskDb {
    let migrations = migrations_dir();
    let db = DeskDb::open_in_memory(Some(&migrations)).expect("open in-memory db");
    af_desk_db::test_support::seed_room_bots(&db, &["bot-a"]);
    db.create_or_upsert_p4_room(&json!({
        "roomId": "r1",
        "name": "Grant Room",
        "mode": "coordinator",
        "memberBotIds": ["bot-a"]
    }))
    .expect("create room");
    let started = db
        .send_p4_room_message("r1", &json!({ "content": "start the round" }))
        .expect("owner starts a round");
    assert_eq!(started["state"], "TURN_ACTIVE");
    db
}

fn room_grant_flags(value: &str) -> af_desk_db::room_summary::RoomGrantFlags {
    let current = value.to_string();
    af_desk_db::room_summary::RoomGrantFlags {
        queue_key_prefix: ROOM_QUEUE_PREFIX.to_string(),
        queue_value: value.to_string(),
        steer_key: ROOM_STEER_KEY.to_string(),
        steer_value: Box::new(move |previous| match previous {
            Some(prev) => format!("{prev}>{current}"),
            None => current.clone(),
        }),
    }
}

fn room_queue_id(out: &serde_json::Value) -> String {
    out.pointer("/queueItem/queueId")
        .and_then(serde_json::Value::as_str)
        .expect("queue id")
        .to_string()
}

fn room_flag(db: &DeskDb, key: &str) -> Option<String> {
    db.get_policy_flag(key).expect("read flag")
}

fn room_test_flag_count(db: &DeskDb) -> i64 {
    db.with_write_tx(|tx| {
        Ok(tx.query_row(
            "SELECT COUNT(*) FROM desk_flags WHERE key LIKE 'test_room_%'",
            [],
            |r| r.get(0),
        )?)
    })
    .expect("count flags")
}

fn block_flag_writes(db: &DeskDb) {
    db.with_write_tx(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER block_test_room_flags BEFORE INSERT ON desk_flags \
             WHEN NEW.key LIKE 'test_room_%' \
             BEGIN SELECT RAISE(ABORT, 'flag write blocked'); END;",
        )?;
        Ok(())
    })
    .expect("install trigger");
}

#[test]
fn room_send_committed_before_runner_shutdown_keeps_receipt_and_reports_interruption() {
    let db = room_grant_active_room_db();
    db.create_or_upsert_p4_room(&json!({"roomId":"restart","memberBotIds":["bot-a"]}))
        .unwrap();
    let mut body = json!({"content":"one request","clientMessageId":"interrupted"});
    assert!(matches!(
        db.send_p4_room_message("restart", &body),
        Err(DbError::InvalidInput {
            code: "invalid_client_message_id",
            ..
        })
    ));
    let key = af_desk_db::rooms::RoomSendKey::from_request("owner", &mut body)
        .unwrap()
        .unwrap();
    let send = || {
        db.send_p4_room_request(
            "restart",
            &body,
            &room_grant_flags("owner"),
            Some(&key),
            None,
        )
        .unwrap()
    };
    let first = send();
    assert_eq!(first["state"], "TURN_ACTIVE");
    db.reconcile_orphaned_rooms_on_boot().unwrap();
    let replay = send();
    assert_eq!(replay["state"], "IDLE");
    assert_eq!(replay["duplicate"], true);
    assert_eq!(
        replay["message"]["messageId"],
        first["message"]["messageId"]
    );
    assert_eq!(replay["messages"].as_array().unwrap().len(), 2);
    assert_eq!(replay["messages"][1]["status"], "failed");
    assert_eq!(db.reconcile_orphaned_rooms_on_boot().unwrap().0, 0);
}

#[test]
fn room_send_receipts_separate_authenticated_actors_and_rooms() {
    let db = room_grant_active_room_db();
    db.create_or_upsert_p4_room(&json!({"roomId":"r2"}))
        .unwrap();
    let send = |room: &str, actor: &str| {
        let mut body = json!({"content":"same","clientMessageId":"k","sendMode":"queue"});
        let key = af_desk_db::rooms::RoomSendKey::from_request(actor, &mut body).unwrap();
        db.send_p4_room_request(room, &body, &room_grant_flags("owner"), key.as_ref(), None)
            .unwrap()
    };
    let a = send("r1", "device-a");
    let b = send("r1", "device-b");
    assert_ne!(room_queue_id(&a), room_queue_id(&b));
    assert_eq!(room_queue_id(&send("r1", "device-a")), room_queue_id(&a));
    let other = send("r2", "device-a");
    assert!(other["message"]["messageId"].is_string());
    assert_eq!(
        send("r2", "device-a")["message"]["messageId"],
        other["message"]["messageId"]
    );
    assert_eq!(db.list_p4_room_queue("r1").unwrap().len(), 2);
}

#[test]
fn room_queue_rejects_stale_and_future_turns_before_recording_grants() {
    for direct in [false, true] {
        let db = room_grant_active_room_db();
        let before = db.get_p4_room("r1").expect("active room");
        let seq = before["turnSeq"].as_i64().expect("turn");
        let send = |body: &serde_json::Value| {
            let flags = room_grant_flags("owner");
            if direct {
                db.enqueue_p4_room_queue_recording("r1", body, &flags)
            } else {
                db.send_p4_room_request("r1", body, &flags, None, None)
            }
        };
        for field in ["turnSeq", "expectedTurnSeq"] {
            for wrong in [seq - 1, seq + 1] {
                let result =
                    send(&json!({"content": "reject", "sendMode": "queue", (field): wrong}));
                assert!(matches!(
                    result,
                    Err(af_desk_db::DbError::Conflict {
                        code: "turn_seq_conflict",
                        ..
                    })
                ));
            }
        }
        assert_eq!(room_test_flag_count(&db), 0);
        assert!(db.list_p4_room_queue("r1").expect("queue").is_empty());
        let after = db.get_p4_room("r1").expect("after conflict");
        assert_eq!(after["messages"], before["messages"]);
        assert_eq!(after["turnSeq"], seq);
        let sent = send(&json!({"content": "accept", "sendMode": "queue", "turnSeq": seq}))
            .expect("current turn");
        let queue = db.list_p4_room_queue("r1").expect("accepted queue");
        assert_eq!(queue, [sent["queueItem"].clone()]);
        assert_eq!(room_test_flag_count(&db), 1);
    }
}

#[test]
fn owner_queue_and_room_queue_endpoint_record_the_grant_with_the_queued_item() {
    let db = room_grant_active_room_db();

    let queued = db
        .send_p4_room_request(
            "r1",
            &json!({ "content": "owner queued", "sendMode": "queue" }),
            &room_grant_flags("owner"),
            None,
            None,
        )
        .expect("owner queue while in flight");
    assert_eq!(queued["queued"], true);
    let first = room_queue_id(&queued);
    assert_eq!(
        room_flag(&db, &format!("{ROOM_QUEUE_PREFIX}{first}")).as_deref(),
        Some("owner")
    );

    let enqueued = db
        .enqueue_p4_room_queue_recording(
            "r1",
            &json!({ "content": "mobile queued" }),
            &room_grant_flags("mobile_standard"),
        )
        .expect("queue endpoint");
    let second = room_queue_id(&enqueued);
    assert_ne!(first, second);
    assert_eq!(
        room_flag(&db, &format!("{ROOM_QUEUE_PREFIX}{second}")).as_deref(),
        Some("mobile_standard")
    );
    assert_eq!(room_flag(&db, ROOM_STEER_KEY), None);
    assert_eq!(db.list_p4_room_queue("r1").expect("queue").len(), 2);
}

#[test]
fn steer_records_and_narrows_the_room_grant_but_a_plain_message_records_nothing() {
    let db = room_grant_active_room_db();

    let steered = db
        .send_p4_room_request(
            "r1",
            &json!({ "content": "owner steer", "sendMode": "steer" }),
            &room_grant_flags("owner"),
            None,
            None,
        )
        .expect("owner steer");
    assert_eq!(steered["steered"], true);
    assert_eq!(room_flag(&db, ROOM_STEER_KEY).as_deref(), Some("owner"));

    let steered_again = db
        .send_p4_room_request(
            "r1",
            &json!({ "content": "mobile steer", "sendMode": "steer" }),
            &room_grant_flags("mobile_standard"),
            None,
            None,
        )
        .expect("mobile steer");
    assert_eq!(steered_again["steered"], true);
    assert_eq!(
        room_flag(&db, ROOM_STEER_KEY).as_deref(),
        Some("owner>mobile_standard")
    );

    let idle_db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open idle db");
    af_desk_db::test_support::seed_room_bots(&idle_db, &["bot-a"]);
    idle_db
        .create_or_upsert_p4_room(&json!({
            "roomId": "r1",
            "name": "Idle Room",
            "mode": "coordinator",
            "memberBotIds": ["bot-a"]
        }))
        .expect("create idle room");
    let plain = idle_db
        .send_p4_room_request(
            "r1",
            &json!({ "content": "plain", "sendMode": "queue" }),
            &room_grant_flags("owner"),
            None,
            None,
        )
        .expect("queue mode on an idle room sends immediately");
    assert_eq!(plain["queued"], false);
    assert_eq!(plain["steered"], false);
    assert_eq!(room_flag(&idle_db, ROOM_STEER_KEY), None);
    assert_eq!(room_test_flag_count(&idle_db), 0);
}

#[test]
fn a_failed_grant_write_rolls_back_the_queued_item_and_the_steer_message() {
    let db = room_grant_active_room_db();
    let before = db.get_p4_room("r1").expect("room before");
    block_flag_writes(&db);

    let queue_err = db
        .send_p4_room_request(
            "r1",
            &json!({ "content": "queued then blocked", "sendMode": "queue" }),
            &room_grant_flags("owner"),
            None,
            None,
        )
        .expect_err("queue must fail with its grant");
    assert!(matches!(queue_err, DbError::Sqlite(_)), "{queue_err:?}");
    let endpoint_err = db
        .enqueue_p4_room_queue_recording(
            "r1",
            &json!({ "content": "endpoint then blocked" }),
            &room_grant_flags("owner"),
        )
        .expect_err("queue endpoint must fail with its grant");
    assert!(
        matches!(endpoint_err, DbError::Sqlite(_)),
        "{endpoint_err:?}"
    );
    assert!(db.list_p4_room_queue("r1").expect("queue").is_empty());
    assert_eq!(room_test_flag_count(&db), 0);

    let steer_err = db
        .send_p4_room_request(
            "r1",
            &json!({ "content": "steer then blocked", "sendMode": "steer" }),
            &room_grant_flags("owner"),
            None,
            None,
        )
        .expect_err("steer must fail with its grant");
    assert!(matches!(steer_err, DbError::Sqlite(_)), "{steer_err:?}");
    let after = db.get_p4_room("r1").expect("room after");
    assert_eq!(after["turnSeq"], before["turnSeq"]);
    assert_eq!(
        after["messages"].as_array().map(Vec::len),
        before["messages"].as_array().map(Vec::len)
    );
}

#[test]
fn room_queue_holds_excluded_bot_on_pop_without_exposing_content() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    af_desk_db::test_support::seed_room_bots(&db, &["bot-a", "bot-b"]);
    db.create_or_upsert_p4_room(&json!({
        "roomId": "r-excl",
        "name": "Excl",
        "mode": "coordinator",
        "memberBotIds": ["bot-a", "bot-b"]
    }))
    .expect("create room");
    let queued = db
        .enqueue_p4_room_queue(
            "r-excl",
            &json!({
                "content": "SECRET_NEXT_B",
                "replyTarget": { "mode": "bot", "botId": "bot-b" }
            }),
        )
        .expect("enqueue");
    assert!(
        queued["queueItem"]["requestId"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    let current = db.get_p4_room("r-excl").expect("room");
    db.update_p4_room(
        "r-excl",
        &json!({ "memberBotIds": ["bot-a"], "turnSeq": current["turnSeq"] }),
    )
    .expect("remove bot-b");
    let popped = db
        .pop_next_p4_room_queued_item_and_open_turn("r-excl")
        .expect("pop");
    assert!(popped.is_none());
    let after = db.get_p4_room("r-excl").expect("after");
    assert_eq!(after["state"], "HALTED_LOOP");
    assert_eq!(after["haltReason"], "room_target_unavailable");
    assert_eq!(after["queuedCount"], 1);
    assert!(!after["messages"].to_string().contains("SECRET_NEXT_B"));
}

#[test]
fn room_queue_busy_contention_across_two_connections_runs_once_with_same_request_id() {
    use af_desk_db::room_summary::QueueLaunchState;

    let dir = std::env::temp_dir().join(format!(
        "af-db-room-busy-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    let db_path = dir.join("desk.sqlite");
    let db1 = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db1");
    let db2 = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db2");
    db1.with_conn(|conn| {
        conn.execute_batch("PRAGMA busy_timeout = 50;")?;
        Ok(())
    })
    .expect("short busy timeout");
    af_desk_db::test_support::seed_room_bots(&db1, &["bot-a", "bot-b"]);
    db1.create_or_upsert_p4_room(&json!({
        "roomId": "r-busy",
        "name": "Busy",
        "mode": "coordinator",
        "memberBotIds": ["bot-a", "bot-b"]
    }))
    .expect("create room");
    let queued = db1
        .enqueue_p4_room_queue(
            "r-busy",
            &json!({
                "content": "BUSY_ONCE",
                "replyTarget": { "mode": "bot", "botId": "bot-b" }
            }),
        )
        .expect("enqueue");
    let qid = queued["queueItem"]["queueId"].as_str().expect("qid");
    let req_id = queued["queueItem"]["requestId"]
        .as_str()
        .expect("req_id")
        .to_owned();
    let (_, claim) = db1
        .pop_next_p4_room_queued_item_and_open_turn("r-busy")
        .expect("pop")
        .expect("claimed");
    let cid = claim["room"]["activeChainId"].as_str().expect("cid");
    assert_eq!(claim["message"]["requestId"], req_id);
    assert_eq!(
        db1.get_room_queue_launch_record("r-busy", qid)
            .expect("record")
            .expect("reserved")
            .state,
        QueueLaunchState::Reserved
    );

    let mut launches = 0usize;
    let busy_res = db2
        .with_conn(|conn2| {
            conn2.execute_batch(
                "BEGIN IMMEDIATE; UPDATE p4_rooms SET updated_at = updated_at WHERE room_id = 'r-busy';",
            )?;
            let attempt = db1.with_room_bot_launch(
                "r-busy",
                Some(cid),
                "bot-b",
                |_| true,
                |_| {
                    launches += 1;
                    Ok(())
                },
            );
            conn2.execute_batch("ROLLBACK;")?;
            Ok(attempt)
        })
        .expect("lock test");
    assert!(
        matches!(busy_res, Err(DbError::Sqlite(_))),
        "expected SQLITE_BUSY error, got {busy_res:?}"
    );
    assert_eq!(launches, 0);

    let after_busy = db1
        .get_room_queue_launch_record("r-busy", qid)
        .expect("record after busy")
        .expect("still reserved");
    assert_eq!(after_busy.state, QueueLaunchState::Reserved);
    assert_eq!(after_busy.request_id, req_id);
    assert_eq!(db1.get_p4_room("r-busy").expect("room")["queuedCount"], 1);

    assert!(
        db1.recover_p4_room_to_idle_on_commit_failure("r-busy", Some(cid), "busy")
            .expect("recover")
    );
    let (_, second_claim) = db1
        .pop_next_p4_room_queued_item_and_open_turn("r-busy")
        .expect("re-pop")
        .expect("re-claimed");
    let cid2 = second_claim["room"]["activeChainId"]
        .as_str()
        .expect("cid2");
    assert_eq!(second_claim["message"]["requestId"], req_id);

    let mut delivered_req = None;
    let ok = db1
        .with_room_bot_launch(
            "r-busy",
            Some(cid2),
            "bot-b",
            |_| true,
            |rid| {
                launches += 1;
                delivered_req = rid.map(ToOwned::to_owned);
                Ok(())
            },
        )
        .expect("launch after lock release");
    assert_eq!(ok, Some(()));
    assert_eq!(launches, 1);
    assert_eq!(delivered_req.as_deref(), Some(req_id.as_str()));

    let dispatched = db1
        .get_room_queue_launch_by_request_id("r-busy", &req_id)
        .expect("by req")
        .expect("dispatched record");
    assert_eq!(dispatched.state, QueueLaunchState::Accepted);
    assert_eq!(
        db1.get_p4_room("r-busy").expect("final room")["queuedCount"],
        0
    );

    drop(db1);
    drop(db2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn room_queue_unknown_blocks_auto_retry_and_requires_recheck_before_retry_with_same_request_id() {
    use af_desk_db::room_summary::{QueueLaunchCheckResult, QueueLaunchState};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let dir = std::env::temp_dir().join(format!(
        "af-db-room-unknown-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    let db_path = dir.join("desk.sqlite");

    for outcome_case in ["confirmed_executed", "confirmed_not_executed"] {
        let room_id = format!("r-{outcome_case}");
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        if outcome_case == "confirmed_executed" {
            af_desk_db::test_support::seed_room_bots(&db, &["bot-a", "bot-b"]);
        }
        db.create_or_upsert_p4_room(&json!({
            "roomId": room_id,
            "name": "Unknown",
            "mode": "coordinator",
            "memberBotIds": ["bot-a", "bot-b"]
        }))
        .expect("create room");
        let queued = db
            .enqueue_p4_room_queue(
                &room_id,
                &json!({
                    "content": "PRIVATE_UNKNOWN",
                    "replyTarget": { "mode": "bot", "botId": "bot-b" }
                }),
            )
            .expect("enqueue");
        let qid = queued["queueItem"]["queueId"]
            .as_str()
            .expect("qid")
            .to_owned();
        let req_id = queued["queueItem"]["requestId"]
            .as_str()
            .expect("req_id")
            .to_owned();
        let (_, claim) = db
            .pop_next_p4_room_queued_item_and_open_turn(&room_id)
            .expect("pop")
            .expect("claim");
        let cid = claim["room"]["activeChainId"]
            .as_str()
            .expect("cid")
            .to_owned();
        let launched = Arc::new(AtomicBool::new(false));
        let armed = Arc::clone(&launched);
        db.with_conn(|conn| {
            let _ = conn.commit_hook(Some(move || armed.load(Ordering::SeqCst)));
            Ok(())
        })
        .expect("install commit hook");

        let mut external_calls = 0usize;
        let err = db.with_room_bot_launch(
            &room_id,
            Some(&cid),
            "bot-b",
            |_| true,
            |rid| {
                assert_eq!(rid, Some(req_id.as_str()));
                external_calls += 1;
                launched.store(true, Ordering::SeqCst);
                Ok(())
            },
        );
        assert!(matches!(err, Err(DbError::Sqlite(_))), "{err:?}");
        assert_eq!(external_calls, 1);
        drop(db);

        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen");
        let unknown_rec = reopened
            .get_room_queue_launch_by_request_id(&room_id, &req_id)
            .expect("get unknown")
            .expect("unknown record");
        assert_eq!(unknown_rec.state, QueueLaunchState::Unknown);

        let direct_retry = reopened.with_room_bot_launch(
            &room_id,
            Some(&cid),
            "bot-b",
            |_| true,
            |_| {
                external_calls += 1;
                Ok(())
            },
        );
        assert!(matches!(
            direct_retry,
            Err(DbError::Conflict {
                code: "room_queue_launch_uncertain",
                ..
            })
        ));
        assert_eq!(external_calls, 1);

        assert!(
            reopened
                .recover_p4_room_to_idle_on_commit_failure(&room_id, Some(&cid), "interrupted")
                .expect("recover")
        );
        assert!(
            reopened
                .pop_next_p4_room_queued_item_and_open_turn(&room_id)
                .expect("auto pop blocked")
                .is_none()
        );
        let held = reopened.get_p4_room(&room_id).expect("held");
        assert_eq!(held["state"], "HALTED_LOOP");
        assert_eq!(held["haltReason"], "room_queue_launch_uncertain");
        assert_eq!(held["queuedCount"], 1);
        assert_eq!(external_calls, 1);

        let wrong_id = reopened.recheck_room_queue_launch_status(
            &room_id,
            &qid,
            "rql_wrong",
            QueueLaunchCheckResult::ConfirmedNotExecuted,
        );
        assert!(matches!(
            wrong_id,
            Err(DbError::Conflict {
                code: "room_queue_request_id_mismatch",
                ..
            })
        ));

        let still = reopened
            .recheck_room_queue_launch_status(
                &room_id,
                &qid,
                &req_id,
                QueueLaunchCheckResult::StillUnknown,
            )
            .expect("still unknown");
        assert_eq!(still.state, QueueLaunchState::Unknown);

        reopened
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE p4_rooms SET state = 'IDLE' WHERE room_id = ?1",
                    [&room_id],
                )?;
                Ok(())
            })
            .expect("idle for still unknown check");
        assert!(
            reopened
                .pop_next_p4_room_queued_item_and_open_turn(&room_id)
                .expect("still blocked")
                .is_none()
        );
        assert_eq!(external_calls, 1);

        if outcome_case == "confirmed_executed" {
            let settled = reopened
                .recheck_room_queue_launch_status(
                    &room_id,
                    &qid,
                    &req_id,
                    QueueLaunchCheckResult::ConfirmedExecuted {
                        external_pid: Some(4242),
                    },
                )
                .expect("confirmed executed");
            assert_eq!(settled.state, QueueLaunchState::Accepted);
            assert_eq!(settled.external_pid, Some(4242));
            let room_after = reopened.get_p4_room(&room_id).expect("after settled");
            assert_eq!(room_after["queuedCount"], 0);
            assert_eq!(external_calls, 1);
        } else {
            let rearmed = reopened
                .recheck_room_queue_launch_status(
                    &room_id,
                    &qid,
                    &req_id,
                    QueueLaunchCheckResult::ConfirmedNotExecuted,
                )
                .expect("confirmed not executed");
            assert_eq!(rearmed.state, QueueLaunchState::Reserved);
            assert_eq!(rearmed.request_id, req_id);
            reopened
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE p4_rooms SET state = 'IDLE' WHERE room_id = ?1",
                        [&room_id],
                    )?;
                    Ok(())
                })
                .expect("idle after confirmed not executed");
            let (_, retry_claim) = reopened
                .pop_next_p4_room_queued_item_and_open_turn(&room_id)
                .expect("pop after confirmed not executed")
                .expect("claimed");
            let retry_cid = retry_claim["room"]["activeChainId"]
                .as_str()
                .expect("retry cid");
            assert_eq!(retry_claim["message"]["requestId"], req_id);
            let mut retried_req = None;
            let retried = reopened
                .with_room_bot_launch(
                    &room_id,
                    Some(retry_cid),
                    "bot-b",
                    |_| true,
                    |rid| {
                        external_calls += 1;
                        retried_req = rid.map(ToOwned::to_owned);
                        Ok(())
                    },
                )
                .expect("retry after confirmed not executed");
            assert_eq!(retried, Some(()));
            assert_eq!(retried_req.as_deref(), Some(req_id.as_str()));
            assert_eq!(external_calls, 2);
            let final_rec = reopened
                .get_room_queue_launch_by_request_id(&room_id, &req_id)
                .expect("final rec")
                .expect("dispatched");
            assert_eq!(final_rec.state, QueueLaunchState::Accepted);
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn room_queue_delete_blocks_unknown_cleans_reserved_and_confirmed_executed_cleans_attachments() {
    use af_desk_db::room_summary::{
        QueueLaunchCheckResult, QueueLaunchState, RoomBotLaunchAdmission,
    };

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    af_desk_db::test_support::seed_room_bots(&db, &["bot-a", "bot-b"]);
    db.create_or_upsert_p4_room(&json!({
        "roomId": "r-del",
        "name": "DeleteGuard",
        "mode": "coordinator",
        "memberBotIds": ["bot-a", "bot-b"]
    }))
    .expect("create room");

    let q_reserved = db
        .enqueue_p4_room_queue(
            "r-del",
            &json!({
                "content": "RESERVED_DEL",
                "replyTarget": { "mode": "bot", "botId": "bot-b" }
            }),
        )
        .expect("enqueue reserved");
    let qid_res = q_reserved["queueItem"]["queueId"]
        .as_str()
        .expect("qid_res")
        .to_owned();
    let req_res = q_reserved["queueItem"]["requestId"]
        .as_str()
        .expect("req_res")
        .to_owned();
    let (_, claim_res) = db
        .pop_next_p4_room_queued_item_and_open_turn("r-del")
        .expect("pop reserved")
        .expect("claimed reserved");
    let cid_res = claim_res["room"]["activeChainId"]
        .as_str()
        .expect("cid_res")
        .to_owned();

    db.delete_p4_room_queued_item("r-del", &qid_res)
        .expect("delete reserved succeeds");
    assert!(
        db.get_room_queue_launch_record("r-del", &qid_res)
            .expect("launch record")
            .is_none()
    );
    assert!(
        db.get_room_queue_launch_by_request_id("r-del", &req_res)
            .expect("request record")
            .is_none()
    );
    let active_after_del: Option<String> = db
        .with_conn(|conn| {
            let v = conn
                .query_row(
                    "SELECT value FROM p4_room_meta WHERE key = 'room:r-del:active_queue_launch'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok();
            Ok(v)
        })
        .expect("query active_queue_launch");
    assert!(active_after_del.is_none());
    let room_after_del = db.get_p4_room("r-del").expect("room");
    assert_eq!(room_after_del["state"], "IDLE");
    assert_eq!(room_after_del["activeChainId"], serde_json::Value::Null);
    let revive_err = db
        .set_p4_room_turn_owner("r-del", Some(&cid_res), "bot-b")
        .expect_err("deleted reserved chain must not be revived");
    assert!(matches!(
        revive_err,
        DbError::Conflict {
            code: "room_not_active" | "room_chain_superseded",
            ..
        }
    ));
    let mut launches = 0usize;
    let denied = db
        .with_room_bot_launch(
            "r-del",
            Some(&cid_res),
            "bot-b",
            |_| true,
            |_| {
                launches += 1;
                Ok(())
            },
        )
        .expect("launch after reserved delete");
    assert!(denied.is_none());
    assert_eq!(launches, 0);

    let q_unknown = db
        .enqueue_p4_room_queue(
            "r-del",
            &json!({
                "content": "UNKNOWN_DEL",
                "replyTarget": { "mode": "bot", "botId": "bot-b" }
            }),
        )
        .expect("enqueue unknown");
    let qid_unk = q_unknown["queueItem"]["queueId"]
        .as_str()
        .expect("qid_unk")
        .to_owned();
    let req_unk = q_unknown["queueItem"]["requestId"]
        .as_str()
        .expect("req_unk")
        .to_owned();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO temp_blob (id, relpath, kind, expires_ms, phase, created_at) VALUES ('blob-orphan-1', 'chat-attachments/rooms/r-del/blob-orphan-1.txt', 'chat_attachment', 9999999999999, 'live', 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO p4_room_meta (key, value) VALUES (?1, ?2)",
            rusqlite::params![
                format!("room:r-del:attachments:{qid_unk}"),
                serde_json::to_string(&vec!["blob-orphan-1"]).expect("json")
            ],
        )?;
        conn.execute(
            "INSERT INTO blob_pin (kind, owner_id, blob_id, created_at) VALUES ('chat_message', 'r-del', 'blob-orphan-1', 1)",
            [],
        )?;
        Ok(())
    })
    .expect("attach blob to queued item");

    let (_, claim_unk) = db
        .pop_next_p4_room_queued_item_and_open_turn("r-del")
        .expect("pop unknown")
        .expect("claimed unknown");
    let cid_unk = claim_unk["room"]["activeChainId"]
        .as_str()
        .expect("cid_unk")
        .to_owned();
    let admission = db
        .begin_room_bot_launch("r-del", Some(&cid_unk), "bot-b", |_| true)
        .expect("enter unknown");
    assert!(matches!(admission, RoomBotLaunchAdmission::Queued(_)));

    let del_err = db
        .delete_p4_room_queued_item("r-del", &qid_unk)
        .expect_err("deleting unknown must fail");
    assert!(matches!(
        del_err,
        DbError::Conflict {
            code: "room_queue_launch_uncertain",
            ..
        }
    ));
    assert_eq!(
        db.get_room_queue_launch_record("r-del", &qid_unk)
            .expect("still unknown")
            .expect("record")
            .state,
        QueueLaunchState::Unknown
    );
    assert_eq!(db.list_p4_room_queue("r-del").expect("queue").len(), 1);

    assert!(
        db.recover_p4_room_to_idle_on_commit_failure("r-del", Some(&cid_unk), "interrupted")
            .expect("recover")
    );
    let settled = db
        .recheck_room_queue_launch_status(
            "r-del",
            &qid_unk,
            &req_unk,
            QueueLaunchCheckResult::ConfirmedExecuted {
                external_pid: Some(8888),
            },
        )
        .expect("confirmed executed");
    assert_eq!(settled.state, QueueLaunchState::Accepted);
    assert!(
        db.room_message_attachment_ids("r-del", &qid_unk)
            .expect("attachment ids")
            .is_empty()
    );
    let pin_count: i64 = db
        .with_conn(|conn| {
            let n = conn.query_row(
                "SELECT COUNT(*) FROM blob_pin WHERE kind='chat_message' AND owner_id='r-del' AND blob_id='blob-orphan-1'",
                [],
                |r| r.get(0),
            )?;
            Ok(n)
        })
        .expect("pin count");
    assert_eq!(pin_count, 0);
}

const OVERLAP_BOT_ID: &str = "bot-lost-update";

type WriteLockWait = (Sender<()>, Receiver<()>);

thread_local! {
    static WRITE_LOCK_WAIT: Cell<Option<WriteLockWait>> = const { Cell::new(None) };
}

fn pause_until_resumed(_attempt: i32) -> bool {
    WRITE_LOCK_WAIT
        .take()
        .is_some_and(|(waiting, resume)| waiting.send(()).is_ok() && resume.recv().is_ok())
}

fn rename_overlapping(prepare: impl FnOnce(&DeskDb), concurrent: impl FnOnce(&DeskDb)) -> Value {
    let dir = std::env::temp_dir().join(format!("af-desk-db-overlap-{}", new_uuid()));
    let db_path = dir.join("desk.sqlite");
    let other = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open other desk");
    let renaming = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open renaming desk");
    other
        .create_bot(&json!({
            "botId": OVERLAP_BOT_ID,
            "slug": OVERLAP_BOT_ID,
            "displayName": "Before",
            "autonomyLevel": 3
        }))
        .expect("create bot");
    prepare(&other);

    let writer = Connection::open(&db_path).expect("open writer");
    writer
        .execute_batch("BEGIN IMMEDIATE;")
        .expect("hold the write lock");
    let (waiting_tx, waiting_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let rename = thread::spawn(move || {
        renaming
            .with_conn(|conn| {
                conn.busy_handler(Some(pause_until_resumed))
                    .map_err(Into::into)
            })
            .expect("install busy handler");
        WRITE_LOCK_WAIT.set(Some((waiting_tx, resume_rx)));
        let renamed = renaming.update_bot(OVERLAP_BOT_ID, &json!({ "displayName": "After" }));
        WRITE_LOCK_WAIT.set(None);
        renamed
    });
    waiting_rx
        .recv()
        .expect("rename waits for the write lock after its first read");
    writer
        .execute_batch("ROLLBACK;")
        .expect("release the write lock");
    concurrent(&other);
    resume_tx.send(()).expect("resume rename");
    rename.join().expect("join rename").expect("rename bot");

    let bot = other.get_bot(OVERLAP_BOT_ID).expect("read bot");
    let _ = fs::remove_dir_all(&dir);
    bot
}

#[test]
fn bot_rename_overlapping_pause_and_autonomy_cut_keeps_both_changes() {
    let paused = rename_overlapping(
        |_| {},
        |desk| {
            desk.update_bot(OVERLAP_BOT_ID, &json!({ "state": "paused" }))
                .expect("pause bot");
        },
    );
    assert_eq!(paused["displayName"], "After");
    assert_eq!(paused["state"], "paused");

    let lowered = rename_overlapping(
        |_| {},
        |desk| {
            desk.update_bot(OVERLAP_BOT_ID, &json!({ "autonomyLevel": 1 }))
                .expect("cut autonomy");
        },
    );
    assert_eq!(lowered["displayName"], "After");
    assert_eq!(lowered["autonomyLevel"], 1);
}

#[test]
fn bot_rename_overlapping_estop_release_does_not_write_estopped_back() {
    let bot = rename_overlapping(
        |desk| {
            desk.set_estop(true).expect("engage estop");
            assert_eq!(
                desk.get_bot(OVERLAP_BOT_ID).expect("read bot")["state"],
                "estopped"
            );
        },
        |desk| {
            desk.set_estop(false).expect("release estop");
        },
    );
    assert_eq!(bot["displayName"], "After");
    assert_eq!(bot["state"], "active");
}

#[test]
fn queued_artifact_retry_and_atomic_update_and_id_parsing() {
    use af_desk_db::write_sessions::{RegisterArtifactParams, attachment_artifact_id};

    assert_eq!(
        attachment_artifact_id(&json!({
            "source": { "type": "artifact", "artifactId": " art-1 " }
        })),
        Some("art-1")
    );
    assert_eq!(
        attachment_artifact_id(&json!({ "id": " art-2 " })),
        Some("art-2")
    );
    assert_eq!(
        attachment_artifact_id(&json!({
            "id": "should-not-fallback",
            "source": { "type": "base64", "artifactId": "spoof" }
        })),
        None
    );
    assert_eq!(
        attachment_artifact_id(&json!({
            "id": "should-not-fallback",
            "source": { "type": "artifact", "artifactId": "   " }
        })),
        None
    );

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (session, _) = db
        .create_session(
            &json!({
                "role": "agent",
                "title": "Artifact Retry",
                "cwd": "/tmp/ws"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let sid = session.id.clone();

    for id in [
        "art-kept",
        "art-removed",
        "art-patched",
        "art-absent",
        "art-legacy",
    ] {
        db.register_artifact(&RegisterArtifactParams {
            id,
            kind: "image",
            name: "a.png",
            media_type: "image/png",
            rel_path: "artifacts/a.png",
            size_bytes: 16,
            sha256: None,
            project_id: session.project_id.as_deref(),
            session_id: Some(&sid),
            thread_id: None,
            item_id: None,
        })
        .expect("register artifact");
    }

    let (created, _) = db
        .enqueue_session_message_with_sender(
            &sid,
            &json!({
                "text": "initial queued",
                "clientMessageId": "cmid-retry-1",
                "attachments": [
                    { "source": { "type": "artifact", "artifactId": "art-kept" } },
                    { "source": { "type": "artifact", "artifactId": "art-removed" } },
                    { "source": { "type": "artifact", "artifactId": "art-legacy" } }
                ]
            }),
            None,
            &[
                "art-kept".to_string(),
                "art-removed".to_string(),
                "art-absent".to_string(),
            ],
            None,
            None,
        )
        .expect("enqueue");
    let qid = created.id;

    db.update_queued_message_with_publish(
        &sid,
        &qid,
        &json!({
            "text": "patched queued",
            "attachments": [
                { "source": { "type": "artifact", "artifactId": "art-kept" } },
                { "source": { "type": "artifact", "artifactId": "art-legacy" } },
                { "source": { "type": "artifact", "artifactId": "art-patched" } }
            ]
        }),
        &["art-patched".to_string()],
        true,
        None,
    )
    .expect("patch queued");

    let flag_after_patch: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM desk_flags WHERE key = ?1",
                [format!("queued_msg_artifacts:{sid}:{qid}")],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read tracked flag");
    let tracked: Vec<String> = serde_json::from_str(&flag_after_patch).expect("parse flag");
    assert_eq!(tracked, vec!["art-kept", "art-patched"]);

    let prior = af_desk_db::write_sessions::PriorFlagNarrow {
        key: "last_turn_prov:retry-art",
        narrow: &|prev| Some(prev.to_string()),
    };
    let (dispatched, popped, remaining) = db
        .append_session_turn_sending_queued_message(
            &sid,
            ("steer", &qid),
            &json!({
                "text": "patched queued",
                "attachments": [
                    { "source": { "type": "artifact", "artifactId": "art-kept" } },
                    { "source": { "type": "artifact", "artifactId": "art-patched" } },
                    { "source": { "type": "artifact", "artifactId": "art-removed" } },
                    { "source": { "type": "artifact", "artifactId": "art-legacy" } }
                ]
            }),
            (
                None,
                &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
            ),
            (None, &prior, None, false),
            (TurnOrigin::Owner, true, None),
        )
        .expect("finish send-now retry");
    let tid = dispatched["threadId"].as_str().expect("threadId");
    let iid = dispatched["itemId"].as_str().expect("itemId");
    assert_eq!(popped.as_ref().map(|m| m.id.as_str()), Some(qid.as_str()));
    assert!(remaining.is_empty());

    let kept = db.get_artifact("art-kept").expect("kept");
    assert_eq!(kept.thread_id.as_deref(), Some(tid));
    assert_eq!(kept.item_id.as_deref(), Some(iid));
    let patched = db.get_artifact("art-patched").expect("patched");
    assert_eq!(patched.thread_id.as_deref(), Some(tid));
    assert_eq!(patched.item_id.as_deref(), Some(iid));
    for untouched in ["art-removed", "art-absent", "art-legacy"] {
        let art = db.get_artifact(untouched).expect("untouched");
        assert!(art.thread_id.is_none(), "{untouched}");
        assert!(art.item_id.is_none(), "{untouched}");
    }
    let remaining_flags: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                [format!("queued_msg_artifacts:{sid}:{qid}")],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count flags");
    assert_eq!(remaining_flags, 0);
}

#[test]
fn start_queued_session_turn_with_provenance_rolls_back_atomically_on_flag_write_failure() {
    use af_desk_db::write_sessions::QueuedTurnProvenanceMove;

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let (session, _) = db
        .create_session(
            &json!({ "role": "worker", "cwd": "/tmp/ws" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let sid = session.id.clone();
    let tid = session.root_thread_id.clone().expect("root thread id");
    let trid = "turn-queued-prov-rollback";
    let queued_key = format!("queued_turn_prov:{sid}:{trid}");
    let last_key = format!("last_turn_prov:{sid}");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind)
             VALUES (?1, ?2, ?3, 'queued', '2026-12-01T00:00:00Z', 'messages')",
            af_desk_db::rusqlite::params![sid, trid, tid],
        )?;
        conn.execute_batch(&format!(
            "CREATE TRIGGER fail_last_prov_insert
             BEFORE INSERT ON desk_flags
             WHEN NEW.key = '{last_key}'
             BEGIN
               SELECT RAISE(ABORT, 'simulated provenance insert failure');
             END;
             CREATE TRIGGER fail_last_prov_update
             BEFORE UPDATE ON desk_flags
             WHEN NEW.key = '{last_key}'
             BEGIN
               SELECT RAISE(ABORT, 'simulated provenance update failure');
             END;"
        ))?;
        Ok(())
    })
    .expect("seed queued turn and triggers");
    db.set_policy_flag(&queued_key, "mobile_standard:1")
        .expect("seed queued provenance");

    let resolve_last = |raw: Option<&str>| format!("resolved:{}", raw.unwrap_or("none"));
    let prov_move = QueuedTurnProvenanceMove {
        queued_key: &queued_key,
        last_key: &last_key,
        resolve_last: &resolve_last,
    };

    let err = db
        .start_queued_session_turn_with_provenance(&sid, &tid, trid, &prov_move)
        .expect_err("provenance insert failure must abort transaction");
    assert!(
        err.to_string()
            .contains("simulated provenance insert failure"),
        "{err}"
    );

    let (turn_status, session_status, started_events): (String, String, i64) = db
        .with_conn(|conn| {
            let turn_status = conn.query_row(
                "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![sid, trid],
                |r| r.get(0),
            )?;
            let session_status =
                conn.query_row("SELECT status FROM sessions WHERE id = ?1", [&sid], |r| {
                    r.get(0)
                })?;
            let started_events = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = 'agent.turn.started'",
                [&sid],
                |r| r.get(0),
            )?;
            Ok((turn_status, session_status, started_events))
        })
        .expect("inspect state after failed insert");
    assert_eq!(turn_status, "queued");
    assert_eq!(session_status, "idle");
    assert_eq!(started_events, 0);
    assert_eq!(
        db.get_policy_flag(&queued_key)
            .expect("read queued flag")
            .as_deref(),
        Some("mobile_standard:1")
    );
    assert_eq!(db.get_policy_flag(&last_key).expect("read last flag"), None);

    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_last_prov_insert;")?;
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, 'owner:1', 1)",
            [&last_key],
        )?;
        Ok(())
    })
    .expect("seed existing last_turn_prov");

    let err_update = db
        .start_queued_session_turn_with_provenance(&sid, &tid, trid, &prov_move)
        .expect_err("provenance update failure must abort transaction");
    assert!(
        err_update
            .to_string()
            .contains("simulated provenance update failure"),
        "{err_update}"
    );
    assert_eq!(
        db.get_policy_flag(&last_key)
            .expect("read last flag after update failure")
            .as_deref(),
        Some("owner:1")
    );
    assert_eq!(
        db.get_policy_flag(&queued_key)
            .expect("read queued flag after update failure")
            .as_deref(),
        Some("mobile_standard:1")
    );
    let turn_status_after_update_fail: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2",
                af_desk_db::rusqlite::params![sid, trid],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read turn status");
    assert_eq!(turn_status_after_update_fail, "queued");

    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_last_prov_update;")?;
        Ok(())
    })
    .expect("drop update trigger");
    let started = db
        .start_queued_session_turn_with_provenance(&sid, &tid, trid, &prov_move)
        .expect("start succeeds once flag writes are allowed");
    assert!(started);
    assert_eq!(
        db.get_policy_flag(&queued_key)
            .expect("read queued flag after success"),
        None
    );
    assert_eq!(
        db.get_policy_flag(&last_key)
            .expect("read last flag after success")
            .as_deref(),
        Some("resolved:mobile_standard:1")
    );
}

fn held_phone_open_db() -> Result<DeskDb, DbError> {
    DeskDb::open_in_memory(Some(&migrations_dir()))
}

fn held_phone_session(
    db: &DeskDb,
    project_id: Option<&str>,
    role: &str,
    title: &str,
) -> Result<String, DbError> {
    let (session, _) = db.create_session(
        &json!({
            "projectId": project_id,
            "role": role,
            "title": title,
            "provider": af_protocol::providers::ProviderId::ALL[0].id(),
            "cwd": "/tmp"
        }),
        af_desk_db::UsageInitiatorKind::Unknown,
    )?;
    Ok(session.id)
}

fn held_phone_append_turn(
    db: &DeskDb,
    sid: &str,
    action: &str,
    text: &str,
    is_owner: bool,
    sender: Option<&af_desk_db::VerifiedSenderDevice>,
) -> Result<serde_json::Value, DbError> {
    let prior = af_desk_db::write_sessions::PriorFlagNarrow {
        key: "last_turn_prov:held-test-noop",
        narrow: &|prev| Some(prev.to_string()),
    };
    let body = if text.is_empty() {
        json!({})
    } else {
        json!({ "text": text })
    };
    db.append_session_turn_with_sender(
        sid,
        action,
        &body,
        (
            None,
            &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
        ),
        (None, &prior, None, false),
        (TurnOrigin::Owner, is_owner, sender),
    )
}

fn held_phone_turn_row(
    db: &DeskDb,
    sid: &str,
    tid: &str,
) -> Result<(String, Option<String>, Option<String>), DbError> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT status, held_state, held_reason FROM turns WHERE session_id = ?1 AND id = ?2",
            rusqlite::params![sid, tid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(DbError::from)
    })
}

#[test]
fn held_phone_disconnect_and_hold_is_atomic_and_rolls_back_on_failure() -> Result<(), DbError> {
    let db = held_phone_open_db()?;
    db.create_project(&json!({ "id": "p-held", "name": "Held", "path": "/tmp/p-held" }))?;
    let sid = held_phone_session(&db, Some("p-held"), "agent", "배포 대화")?;
    db.register_mobile_device_state("dev-1")?;
    let phone = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-1".to_string(),
        device_name: Some("내 폰".to_string()),
    };
    let _t0 = held_phone_append_turn(&db, &sid, "messages", "running", true, None)?;
    let t1 = held_phone_append_turn(&db, &sid, "messages", "from phone", false, Some(&phone))?;
    let t1_id = t1["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_held_inbox_insert BEFORE INSERT ON inbox_items
             WHEN NEW.id LIKE 'held:%'
             BEGIN SELECT RAISE(ABORT, 'inject_fail'); END;",
        )?;
        Ok(())
    })?;
    assert!(
        db.disconnect_mobile_devices_and_hold(&["dev-1".to_string()])
            .is_err()
    );
    let device_state: String = db.with_conn(|conn| {
        conn.query_row(
            "SELECT state FROM mobile_device_state WHERE device_id = 'dev-1'",
            [],
            |r| r.get(0),
        )
        .map_err(DbError::from)
    })?;
    assert_eq!(device_state, "active");
    assert_eq!(held_phone_turn_row(&db, &sid, &t1_id)?.1, None);
    assert!(!db.list_revoked_mobile_device_ids()?.contains("dev-1"));

    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_held_inbox_insert;")?;
        Ok(())
    })?;
    let changed = db.disconnect_mobile_devices_and_hold(&["dev-1".to_string()])?;
    assert!(changed);
    let inbox = db.get_inbox_item(&af_desk_db::held_inbox_id(&sid))?;
    assert_eq!(inbox.kind, "message");
    assert_eq!(inbox.notify, "needs_you");
    assert_eq!(inbox.priority, "high");
    assert_eq!(inbox.title, "멈춘 말이 있어요 · 배포 대화");
    assert_eq!(inbox.body, None);
    assert!(db.list_revoked_mobile_device_ids()?.contains("dev-1"));
    assert_eq!(
        held_phone_turn_row(&db, &sid, &t1_id)?,
        (
            "queued".to_string(),
            Some(af_desk_db::HELD_STATE_HELD.to_string()),
            Some(af_desk_db::HELD_REASON_PHONE_ACCESS_CHANGED.to_string()),
        )
    );
    let queued = db.list_queued_messages(&sid)?;
    assert_eq!(queued[0].device_name.as_deref(), Some("내 폰"));
    let serialized = serde_json::to_value(&queued[0])?;
    assert!(serialized.get("deviceName").is_none());
    assert!(serialized.get("deviceId").is_none());
    db.register_mobile_device_state("dev-1")?;
    assert!(db.list_revoked_mobile_device_ids()?.contains("dev-1"));
    assert_eq!(
        held_phone_turn_row(&db, &sid, &t1_id)?.1.as_deref(),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    Ok(())
}

#[test]
fn held_phone_owner_only_send_delete_and_archived_exception() -> Result<(), DbError> {
    let db = held_phone_open_db()?;
    db.create_project(&json!({ "id": "p-own", "name": "Own", "path": "/tmp/p-own" }))?;
    let sid = held_phone_session(&db, Some("p-own"), "pm", "PM")?;
    db.register_mobile_device_state("dev-a")?;
    let phone = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-a".to_string(),
        device_name: Some("폰A".to_string()),
    };
    let _t0 = held_phone_append_turn(&db, &sid, "messages", "run", true, None)?;
    let t1 = held_phone_append_turn(&db, &sid, "messages", "held", false, Some(&phone))?;
    let t1_id = t1["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();
    let t2 = held_phone_append_turn(&db, &sid, "messages", "behind", true, None)?;
    let t2_id = t2["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();
    let (qm, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "qm" }),
        Some("user"),
        &[],
        Some(&phone),
        None,
    )?;
    let (qm_normal, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "qm-normal" }),
        Some("user"),
        &[],
        None,
        None,
    )?;
    db.disconnect_mobile_devices_and_hold(&["dev-a".to_string()])?;

    assert_eq!(
        db.update_queued_message_with_publish(
            &sid,
            &qm_normal.id,
            &json!({ "text": "qm-edited" }),
            &[],
            false,
            None,
        )?
        .iter()
        .find(|m| m.id == qm_normal.id)
        .map(|m| m.input["text"].as_str()),
        Some(Some("qm-edited"))
    );
    let (_, deleted_behind_was_held) =
        db.change_queued_owner_turn_checked(&sid, &t2_id, None, true)?;
    assert!(!deleted_behind_was_held);
    let t2 = held_phone_append_turn(&db, &sid, "messages", "behind", true, None)?;
    let t2_id = t2["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();

    assert!(matches!(
        db.put_queued_owner_turn_first_checked(&sid, &t1_id, false),
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        db.put_queued_owner_turn_first_checked(&sid, &t2_id, false),
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        db.change_queued_owner_turn_checked(&sid, &t1_id, None, false),
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        db.change_queued_owner_turn_checked(&sid, &t1_id, Some("edit"), false),
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        db.delete_or_send_queued_message_checked(&sid, &qm.id, false, false),
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        db.set_session_archived(&sid, true),
        Err(DbError::Conflict {
            code: af_desk_db::HELD_MESSAGES_PENDING_CODE,
            ..
        })
    ));
    assert!(matches!(
        db.archive_project("p-own"),
        Err(DbError::Conflict {
            code: af_desk_db::HELD_MESSAGES_PENDING_CODE,
            ..
        })
    ));
    assert!(matches!(
        db.ensure_role_session_with_archived(
            "pm",
            Some("p-own"),
            true,
            &json!({ "provider": af_protocol::providers::ProviderId::ALL[0].id(), "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown
        ),
        Err(DbError::Conflict {
            code: af_desk_db::HELD_MESSAGES_PENDING_CODE,
            ..
        })
    ));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET archived_at = '2026-12-25T00:00:00Z', status = 'archived' WHERE id = ?1",
            [&sid],
        )?;
        Ok(())
    })?;
    assert!(matches!(
        db.change_queued_owner_turn_checked(&sid, &t1_id, None, false),
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        db.change_queued_owner_turn_checked(&sid, &t1_id, Some("edit"), true),
        Err(DbError::Conflict {
            code: "role_session_archived",
            ..
        })
    ));
    assert!(matches!(
        db.put_queued_owner_turn_first_checked(&sid, &t1_id, true),
        Err(DbError::Conflict {
            code: "role_session_archived",
            ..
        })
    ));
    assert!(matches!(
        db.delete_or_send_queued_message_checked(&sid, &qm.id, true, true),
        Err(DbError::Conflict {
            code: "role_session_archived",
            ..
        })
    ));

    let (_, deleted_t1_was_held) = db.change_queued_owner_turn_checked(&sid, &t1_id, None, true)?;
    assert!(deleted_t1_was_held);
    assert_eq!(db.get_session(&sid)?.status, "archived");
    assert_eq!(
        db.get_inbox_item(&af_desk_db::held_inbox_id(&sid))?.status,
        "open"
    );
    db.delete_or_send_queued_message_checked(&sid, &qm_normal.id, false, false)?;
    db.delete_or_send_queued_message_checked(&sid, &qm.id, false, true)?;
    assert_eq!(
        db.get_inbox_item(&af_desk_db::held_inbox_id(&sid))?.status,
        "resolved"
    );
    assert!(!db.has_held_messages_in_session(&sid)?);
    Ok(())
}

#[test]
fn held_phone_behind_held_waits_unblocks_and_survives_stop_interrupt() -> Result<(), DbError> {
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "순서")?;
    db.register_mobile_device_state("dev-1")?;
    db.register_mobile_device_state("dev-2")?;
    let phone = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-1".to_string(),
        device_name: Some("폰".to_string()),
    };
    let phone2 = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-2".to_string(),
        device_name: Some("폰2".to_string()),
    };
    let t0 = held_phone_append_turn(&db, &sid, "messages", "run", true, None)?;
    let t0_id = t0["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();
    let t0_thread = t0["threadId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();
    let t1 = held_phone_append_turn(&db, &sid, "messages", "held", false, Some(&phone))?;
    let t1_id = t1["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();
    let t2 = held_phone_append_turn(&db, &sid, "messages", "behind", true, None)?;
    let t2_id = t2["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();

    db.disconnect_mobile_devices_and_hold(&["dev-1".to_string()])?;
    assert_eq!(
        db.queued_turn_position(&sid, &t1_id)?,
        af_desk_db::QueuedTurnPosition::Held
    );
    assert_eq!(
        db.queued_turn_position(&sid, &t2_id)?,
        af_desk_db::QueuedTurnPosition::BehindHeld
    );
    db.complete_session_turn(&sid, &t0_thread, &t0_id, "done", None, None)?;
    assert_eq!(db.get_session(&sid)?.status, "idle");
    assert!(
        db.next_queued_session_turn_with_attachments(&sid)?
            .is_none()
    );

    held_phone_append_turn(&db, &sid, "interrupt", "", true, None)?;
    assert_eq!(db.get_session(&sid)?.status, "idle");
    assert_eq!(
        held_phone_turn_row(&db, &sid, &t1_id)?.1.as_deref(),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    assert_eq!(held_phone_turn_row(&db, &sid, &t2_id)?.0, "interrupted");

    let t_resp =
        held_phone_append_turn(&db, &sid, "respond", "phone-respond", false, Some(&phone2))?;
    let t_resp_id = t_resp["turnId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();
    assert_eq!(t_resp["status"], "queued");
    let resp_kind: String = db.with_conn(|conn| {
        conn.query_row(
            "SELECT kind FROM turns WHERE session_id = ?1 AND id = ?2",
            rusqlite::params![sid, t_resp_id],
            |r| r.get(0),
        )
        .map_err(DbError::from)
    })?;
    assert_eq!(resp_kind, "messages");
    assert!(
        db.list_queued_messages(&sid)?
            .iter()
            .any(|m| m.id == format!("turn-{t_resp_id}"))
    );
    assert!(db.disconnect_mobile_devices_and_hold(&["dev-2".to_string()])?);
    assert_eq!(
        held_phone_turn_row(&db, &sid, &t_resp_id)?.1.as_deref(),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    let (_, deleted_resp_was_held) =
        db.change_queued_owner_turn_checked(&sid, &t_resp_id, None, true)?;
    assert!(deleted_resp_was_held);

    let t3 = held_phone_append_turn(&db, &sid, "messages", "after-int", false, None)?;
    let t3_id = t3["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();
    held_phone_append_turn(&db, &sid, "stop", "", true, None)?;
    assert_eq!(db.get_session(&sid)?.status, "stopped");
    assert_eq!(
        held_phone_turn_row(&db, &sid, &t1_id)?.1.as_deref(),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    assert_eq!(held_phone_turn_row(&db, &sid, &t3_id)?.0, "interrupted");

    let t4 = held_phone_append_turn(&db, &sid, "messages", "after-stop", true, None)?;
    let t4_id = t4["turnId"].as_str().ok_or(DbError::Poisoned)?.to_string();
    assert_eq!(
        db.queued_turn_position(&sid, &t4_id)?,
        af_desk_db::QueuedTurnPosition::BehindHeld
    );
    let (_, deleted_t1_was_held) = db.change_queued_owner_turn_checked(&sid, &t1_id, None, true)?;
    assert!(deleted_t1_was_held);
    assert_eq!(
        db.get_inbox_item(&af_desk_db::held_inbox_id(&sid))?.status,
        "resolved"
    );
    let next = db.next_queued_session_turn_with_attachments(&sid)?;
    assert_eq!(
        next.as_ref().map(|(_, id, _, _)| id.as_str()),
        Some(t4_id.as_str())
    );
    Ok(())
}

#[test]
fn held_phone_upgrade_backfill_is_idempotent_and_holds_legacy_queued_messages()
-> Result<(), DbError> {
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "업그레이드")?;
    let _t0 = held_phone_append_turn(&db, &sid, "messages", "run", true, None)?;
    let t_owner = held_phone_append_turn(&db, &sid, "messages", "owner", true, None)?;
    let t_mobile = held_phone_append_turn(&db, &sid, "messages", "mobile", false, None)?;
    let t_missing = held_phone_append_turn(&db, &sid, "messages", "missing", false, None)?;
    let owner_id = t_owner["turnId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();
    let mobile_id = t_mobile["turnId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();
    let missing_id = t_missing["turnId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();

    db.set_policy_flag(&format!("queued_turn_prov:{sid}:{owner_id}"), "owner:1")?;
    db.set_policy_flag(
        &format!("queued_turn_prov:{sid}:{mobile_id}"),
        "mobile_standard:1",
    )?;
    let (legacy_qm_missing, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "legacy qm missing" }),
        Some("user"),
        &[],
        None,
        None,
    )?;
    let (legacy_qm_mobile, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "legacy qm mobile" }),
        Some("user"),
        &[],
        None,
        None,
    )?;
    let (legacy_qm_owner, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "legacy qm owner" }),
        Some("user"),
        &[],
        None,
        None,
    )?;
    db.set_policy_flag(
        &format!("turn_sender:{sid}:{}", legacy_qm_mobile.id),
        "mobile_standard:1",
    )?;
    db.set_policy_flag(
        &format!("turn_sender:{sid}:{}", legacy_qm_owner.id),
        "owner:1",
    )?;

    let first = db.backfill_held_queued_turns_on_startup()?;
    assert!(first);
    assert_eq!(held_phone_turn_row(&db, &sid, &owner_id)?.1, None);
    assert_eq!(
        held_phone_turn_row(&db, &sid, &mobile_id)?.1.as_deref(),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    assert_eq!(
        held_phone_turn_row(&db, &sid, &missing_id)?.1.as_deref(),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    let queued = db.list_queued_messages(&sid)?;
    for held_id in [&legacy_qm_missing.id, &legacy_qm_mobile.id] {
        let qm = queued
            .iter()
            .find(|m| m.id == *held_id)
            .ok_or(DbError::Poisoned)?;
        assert_eq!(qm.state.as_deref(), Some(af_desk_db::HELD_STATE_HELD));
        assert_eq!(qm.device_name, None);
    }
    let owner_qm = queued
        .iter()
        .find(|m| m.id == legacy_qm_owner.id)
        .ok_or(DbError::Poisoned)?;
    assert_eq!(owner_qm.state, None);
    let backfilled = queued
        .iter()
        .find(|m| m.id == format!("turn-{mobile_id}"))
        .ok_or(DbError::Poisoned)?;
    assert_eq!(backfilled.device_name, None);

    let t_after = held_phone_append_turn(&db, &sid, "messages", "after-flag", true, None)?;
    let after_id = t_after["turnId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();
    let second = db.backfill_held_queued_turns_on_startup()?;
    assert!(!second);
    assert_eq!(held_phone_turn_row(&db, &sid, &after_id)?.1, None);
    Ok(())
}

#[test]
fn held_queued_message_blocks_non_owner_send_now_interrupt_and_empty_repair() -> Result<(), DbError>
{
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "대기열 보류")?;
    let dev_a = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-qm-a".to_string(),
        device_name: Some("Phone A".to_string()),
    };
    let dev_b = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-qm-b".to_string(),
        device_name: Some("Phone B".to_string()),
    };
    db.register_mobile_device_state(&dev_a.device_id)?;
    db.register_mobile_device_state(&dev_b.device_id)?;

    let (qm_a, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "held qm a" }),
        Some("user"),
        &[],
        Some(&dev_a),
        None,
    )?;
    let (qm_b, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "behind qm b" }),
        Some("user"),
        &[],
        Some(&dev_b),
        None,
    )?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE queued_messages SET created_at = '2026-12-27T00:00:01Z' WHERE id = ?1",
            [&qm_a.id],
        )?;
        conn.execute(
            "UPDATE queued_messages SET created_at = '2026-12-27T00:00:02Z' WHERE id = ?1",
            [&qm_b.id],
        )?;
        Ok(())
    })?;

    assert!(db.disconnect_mobile_devices_and_hold(std::slice::from_ref(&dev_a.device_id))?);
    assert_eq!(
        db.queued_message_position(&sid, &qm_a.id)?,
        af_desk_db::QueuedTurnPosition::Held
    );
    assert_eq!(
        db.queued_message_position(&sid, &qm_b.id)?,
        af_desk_db::QueuedTurnPosition::BehindHeld
    );

    let prior = af_desk_db::write_sessions::PriorFlagNarrow {
        key: "last_turn_prov:held-qm-guard",
        narrow: &|prev| Some(prev.to_string()),
    };
    for target in [&qm_a.id, &qm_b.id] {
        let denied = db.append_session_turn_sending_queued_message(
            &sid,
            ("steer", target),
            &json!({ "text": "should fail" }),
            (
                None,
                &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
            ),
            (None, &prior, None, false),
            (TurnOrigin::Owner, false, Some(&dev_b)),
        );
        assert!(
            matches!(
                denied,
                Err(DbError::Forbidden {
                    code: "owner_required",
                    ..
                })
            ),
            "expected owner_required for {target}, got {denied:?}"
        );
    }

    let queued_resp = held_phone_append_turn(
        &db,
        &sid,
        "messages",
        "non-owner interrupt",
        false,
        Some(&dev_b),
    )?;
    assert_eq!(queued_resp["status"], "queued");

    let pm_keep = held_phone_session(&db, None, "pm", "pm-keep")?;
    let pm_held = held_phone_session(&db, None, "pm", "pm-held")?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET created_at = '2026-12-27T00:00:01Z' WHERE id = ?1",
            [&pm_held],
        )?;
        conn.execute(
            "UPDATE sessions SET created_at = '2026-12-27T00:00:02Z' WHERE id = ?1",
            [&pm_keep],
        )?;
        Ok(())
    })?;
    let dev_pm = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-qm-pm".to_string(),
        device_name: Some("Phone PM".to_string()),
    };
    db.register_mobile_device_state(&dev_pm.device_id)?;
    db.enqueue_session_message_with_sender(
        &pm_held,
        &json!({ "text": "keep pm" }),
        Some("user"),
        &[],
        Some(&dev_pm),
        None,
    )?;
    db.disconnect_mobile_devices_and_hold(std::slice::from_ref(&dev_pm.device_id))?;
    db.with_conn(|conn| {
        let archived =
            af_desk_db::write_sessions::repair_duplicate_empty_role_sessions_on_conn(conn)?;
        assert_eq!(archived, 1);
        Ok(())
    })?;
    assert!(db.get_session(&pm_held)?.archived_at.is_none());
    assert!(db.get_session(&pm_keep)?.archived_at.is_some());
    Ok(())
}

#[test]
fn revoked_device_cannot_insert_queued_message_or_turn() -> Result<(), DbError> {
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "해제 경합")?;
    let dev = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-rev-race".to_string(),
        device_name: Some("Revoked Phone".to_string()),
    };
    db.register_mobile_device_state(&dev.device_id)?;
    db.disconnect_mobile_devices_and_hold(std::slice::from_ref(&dev.device_id))?;

    let qm_res = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "late qm" }),
        Some("user"),
        &[],
        Some(&dev),
        None,
    );
    assert!(matches!(
        qm_res,
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(db.list_queued_messages(&sid)?.is_empty());

    let turn_res = held_phone_append_turn(&db, &sid, "messages", "late turn", false, Some(&dev));
    assert!(matches!(
        turn_res,
        Err(DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    let turn_count: i64 = db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
            [&sid],
            |r| r.get(0),
        )?)
    })?;
    assert_eq!(turn_count, 0);
    Ok(())
}

#[test]
fn deleting_held_queued_message_recomputes_status_to_queued() -> Result<(), DbError> {
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "대기열 삭제 복귀")?;
    let dev = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-del-qm".to_string(),
        device_name: Some("Phone Del".to_string()),
    };
    db.register_mobile_device_state(&dev.device_id)?;
    let (qm, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "held qm" }),
        Some("user"),
        &[],
        Some(&dev),
        None,
    )?;
    let t_later = held_phone_append_turn(&db, &sid, "messages", "later turn", true, None)?;
    let t_later_id = t_later["turnId"].as_str().ok_or(DbError::Poisoned)?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE queued_messages SET created_at = '2026-12-27T00:00:01Z' WHERE id = ?1",
            [&qm.id],
        )?;
        conn.execute(
            "UPDATE turns SET status = 'queued', started_at = '2026-12-27T00:00:02Z' WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![&sid, t_later_id],
        )?;
        conn.execute(
            "UPDATE sessions SET status = 'idle' WHERE id = ?1",
            [&sid],
        )?;
        Ok(())
    })?;
    assert!(db.disconnect_mobile_devices_and_hold(std::slice::from_ref(&dev.device_id))?);
    assert_eq!(db.get_session(&sid)?.status, "idle");

    let (popped, remaining) =
        db.delete_or_send_queued_message_checked(&sid, &qm.id, false, true)?;
    assert_eq!(
        popped.as_ref().and_then(|m| m.state.as_deref()),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    assert_eq!(remaining.len(), 1);
    assert_eq!(db.get_session(&sid)?.status, "queued");
    assert_eq!(
        db.get_inbox_item(&af_desk_db::held_inbox_id(&sid))?.status,
        "resolved"
    );
    Ok(())
}

#[test]
fn ordering_symmetry_for_held_queued_messages_and_runnable_send_now() -> Result<(), DbError> {
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "순서 대칭")?;
    let dev_a = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-sym-a".to_string(),
        device_name: Some("Phone A".to_string()),
    };
    let dev_b = af_desk_db::VerifiedSenderDevice {
        device_id: "dev-sym-b".to_string(),
        device_name: Some("Phone B".to_string()),
    };
    db.register_mobile_device_state(&dev_a.device_id)?;
    db.register_mobile_device_state(&dev_b.device_id)?;

    let (qm1, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "runnable qm1" }),
        Some("user"),
        &[],
        Some(&dev_b),
        None,
    )?;
    let (qm2, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "later held qm2" }),
        Some("user"),
        &[],
        Some(&dev_a),
        None,
    )?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE queued_messages SET created_at = '2026-12-27T00:00:01Z' WHERE id = ?1",
            [&qm1.id],
        )?;
        conn.execute(
            "UPDATE queued_messages SET created_at = '2026-12-27T00:00:02Z' WHERE id = ?1",
            [&qm2.id],
        )?;
        Ok(())
    })?;
    assert!(db.disconnect_mobile_devices_and_hold(std::slice::from_ref(&dev_a.device_id))?);

    let owner_ordinary =
        held_phone_append_turn(&db, &sid, "messages", "owner ordinary", true, None)?;
    assert_eq!(owner_ordinary["status"], "queued");

    let prior = af_desk_db::write_sessions::PriorFlagNarrow {
        key: "last_turn_prov:sym-send-now",
        narrow: &|prev| Some(prev.to_string()),
    };
    let (dispatched, popped, remaining) = db.append_session_turn_sending_queued_message(
        &sid,
        ("steer", &qm1.id),
        &json!({ "text": "runnable qm1" }),
        (
            None,
            &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
        ),
        (None, &prior, None, false),
        (TurnOrigin::Owner, false, Some(&dev_b)),
    )?;
    assert_eq!(dispatched["status"], "running");
    assert_eq!(
        popped.as_ref().map(|m| m.id.as_str()),
        Some(qm1.id.as_str())
    );
    assert!(remaining.iter().any(|m| m.id == qm2.id));
    Ok(())
}

#[test]
fn send_now_duplicate_client_message_id_claims_queued_message_and_returns_remaining()
-> Result<(), DbError> {
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "중복 send-now")?;
    let prior = af_desk_db::write_sessions::PriorFlagNarrow {
        key: "last_turn_prov:dup-send-now",
        narrow: &|prev| Some(prev.to_string()),
    };
    let _committed = db.append_session_turn_with_sender(
        &sid,
        "messages",
        &json!({ "text": "dup text", "clientMessageId": "cmid-dup-1" }),
        (
            None,
            &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
        ),
        (None, &prior, None, false),
        (TurnOrigin::Owner, true, None),
    )?;
    let (qm_dup, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "dup text", "clientMessageId": "cmid-dup-1" }),
        Some("user"),
        &[],
        None,
        None,
    )?;
    let (qm_keep, _) = db.enqueue_session_message_with_sender(
        &sid,
        &json!({ "text": "keep me" }),
        Some("user"),
        &[],
        None,
        None,
    )?;
    let (dispatched, popped, remaining) = db.append_session_turn_sending_queued_message(
        &sid,
        ("steer", &qm_dup.id),
        &json!({ "text": "dup text", "clientMessageId": "cmid-dup-1" }),
        (
            None,
            &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
        ),
        (None, &prior, None, false),
        (TurnOrigin::Owner, true, None),
    )?;
    assert_eq!(dispatched["duplicate"], true);
    assert_eq!(
        popped.as_ref().map(|m| m.id.as_str()),
        Some(qm_dup.id.as_str())
    );
    assert_eq!(
        remaining.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        vec![qm_keep.id.as_str()]
    );
    Ok(())
}

#[test]
fn held_phone_upgrade_backfill_skips_host_turns_and_allows_archive_after_delete()
-> Result<(), DbError> {
    let db = held_phone_open_db()?;
    let sid = held_phone_session(&db, None, "agent", "호스트 턴")?;
    let _t0 = held_phone_append_turn(&db, &sid, "messages", "run", true, None)?;
    let t_owner = held_phone_append_turn(&db, &sid, "messages", "owner-no-prov", true, None)?;
    let t_host = db.append_session_turn_message(
        &sid,
        "messages",
        &json!({ "text": "host-msg" }),
        TurnOrigin::Host,
    )?;
    let owner_id = t_owner["turnId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();
    let host_id = t_host["turnId"]
        .as_str()
        .ok_or(DbError::Poisoned)?
        .to_string();

    assert!(db.backfill_held_queued_turns_on_startup()?);
    assert_eq!(
        held_phone_turn_row(&db, &sid, &owner_id)?.1.as_deref(),
        Some(af_desk_db::HELD_STATE_HELD)
    );
    assert_eq!(held_phone_turn_row(&db, &sid, &host_id)?.1, None);

    assert!(matches!(
        db.set_session_archived(&sid, true),
        Err(DbError::Conflict {
            code: af_desk_db::HELD_MESSAGES_PENDING_CODE,
            ..
        })
    ));
    let (_, deleted_was_held) = db.change_queued_owner_turn_checked(&sid, &owner_id, None, true)?;
    assert!(deleted_was_held);
    let (archived, _) = db.set_session_archived(&sid, true)?;
    assert!(archived.archived_at.is_some());
    Ok(())
}
