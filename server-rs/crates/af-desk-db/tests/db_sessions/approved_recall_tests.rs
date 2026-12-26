use af_desk_db::conversation_recall::{
    ERR_APPROVAL_REVOKED, ERR_CROSS_SCOPE_RECALL_FORBIDDEN, ERR_IDEMPOTENCY_KEY_CONFLICT,
    ERR_RECALL_BUDGET_EXCEEDED, ERR_SOURCE_REVISION_MISMATCH, QuoteRef,
};
use af_desk_db::migrate::DeskDb;
use af_desk_db_core::DbError;
use rusqlite::params;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

use af_desk_db::approved_recall::*;
use af_desk_db::conversation_recall::compute_content_sha256;
use af_desk_db::storage_maintenance::{
    VerifiedOfflineServerLock, restore_offline_verified_backup_staged,
};
use af_desk_db::test_support::migrations_dir;
use af_desk_db::write_sessions::TurnOrigin;

static SEQ: AtomicU64 = AtomicU64::new(1);

fn open_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db")
}

fn temp_dir(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("af-cr2-{label}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn seed_project(db: &DeskDb, slug: &str) -> String {
    let (proj, _) = db
        .create_project(&json!({
            "name": format!("CR2 {slug}"),
            "slug": slug,
            "path": format!("/tmp/af-cr2-{slug}")
        }))
        .expect("create project");
    proj.id
}

fn seed_session(db: &DeskDb, project_id: Option<&str>, extra: serde_json::Value) -> String {
    let mut body = json!({
        "role": "agent",
        "provider": "claude",
        "cwd": "/tmp/af-cr2-session"
    });
    if let Some(pid) = project_id {
        body["projectId"] = json!(pid);
    }
    if let (Some(dst), Some(src)) = (body.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    db.create_session(&body, af_desk_db::write_usage::UsageInitiatorKind::Unknown)
        .expect("create session")
        .0
        .id
}

fn owner_message(db: &DeskDb, sid: &str, text: &str) -> (String, String) {
    let turn = db
        .append_session_turn_message(sid, "messages", &json!({ "text": text }), TurnOrigin::Owner)
        .expect("owner message");
    (
        turn["itemId"].as_str().expect("itemId").to_string(),
        turn["turnId"].as_str().expect("turnId").to_string(),
    )
}

fn quote_ref(sid: &str, iid: &str, text: &str) -> QuoteRef {
    QuoteRef {
        session_id: sid.to_string(),
        item_id: iid.to_string(),
        content_revision: 1,
        content_sha256: compute_content_sha256(text),
    }
}

fn approve(db: &DeskDb, qref: &QuoteRef, pinned: bool) -> ApprovedRecallMemory {
    db.approve_recall_memory(&ApproveRecallMemoryInput {
        actor: "desktop_owner:local-human",
        source: qref,
        pinned,
        supersedes_id: None,
    })
    .expect("approve")
    .memory
}

fn new_session_with_first_turn(
    db: &DeskDb,
    project_id: &str,
    exclude: &[String],
) -> (String, String, NewSessionRecallPlan) {
    let sid = seed_session(db, Some(project_id), json!({}));
    let (_, turn_id) = owner_message(db, &sid, "fresh request");
    let plan = db
        .plan_new_session_recall(&sid, &turn_id, exclude, &[])
        .expect("plan");
    (sid, turn_id, plan)
}

fn recalled_ids(selection: &RecallSelection) -> Vec<String> {
    selection
        .recalled
        .iter()
        .map(|r| r.memory.memory_id.clone())
        .collect()
}

#[test]
fn approved_memory_recalls_once_in_new_session_first_turn_only() {
    let db = open_db();
    let pid = seed_project(&db, "recall-once");
    let src = seed_session(&db, Some(&pid), json!({}));
    let text = "Always run the formatter before committing.";
    let (iid, _) = owner_message(&db, &src, text);
    let memory = approve(&db, &quote_ref(&src, &iid, text), false);

    let (sid, turn_id, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(
        recalled_ids(&plan.selection),
        vec![memory.memory_id.clone()]
    );
    let loaded = db
        .take_turn_recall_memories(&sid, &turn_id, true, &[])
        .expect("load");
    assert_eq!(loaded.recalled.len(), 1);
    assert_eq!(loaded.recalled[0].source.text, text);

    let replan = db
        .plan_new_session_recall(&sid, &turn_id, &[], &[])
        .expect("replan");
    assert!(replan.already_planned);
    assert!(replan.selection.recalled.is_empty());

    let (_, second_turn) = owner_message(&db, &sid, "second request");
    assert!(
        db.plan_new_session_recall(&sid, &second_turn, &[], &[])
            .expect("p")
            .already_planned
    );
    let second = db
        .take_turn_recall_memories(&sid, &second_turn, true, &[])
        .expect("load2");
    assert!(second.recalled.is_empty());

    let resumed = seed_session(&db, Some(&pid), json!({}));
    let (_, t1) = owner_message(&db, &resumed, "first");
    let (_, t2) = owner_message(&db, &resumed, "second");
    let late = db
        .plan_new_session_recall(&resumed, &t2, &[], &[])
        .expect("late plan");
    assert!(late.selection.recalled.is_empty());
    assert!(
        db.take_turn_recall_memories(&resumed, &t1, true, &[])
            .expect("t1")
            .recalled
            .is_empty()
    );
}

#[test]
fn one_shot_quote_alone_never_becomes_memory() {
    let db = open_db();
    let pid = seed_project(&db, "quote-only");
    let src = seed_session(&db, Some(&pid), json!({}));
    owner_message(&db, &src, "Only for this request.");
    let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert!(plan.selection.recalled.is_empty());
    assert!(
        db.list_recall_memories(Some(&pid))
            .expect("list")
            .is_empty()
    );
}

#[test]
fn revoked_memory_is_not_recalled_and_normal_memory_is_kept() {
    let db = open_db();
    let pid = seed_project(&db, "revoke");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (keep_iid, _) = owner_message(&db, &src, "Keep this rule.");
    let (drop_iid, _) = owner_message(&db, &src, "Drop this rule.");
    let keep = approve(&db, &quote_ref(&src, &keep_iid, "Keep this rule."), false);
    let dropped = approve(&db, &quote_ref(&src, &drop_iid, "Drop this rule."), true);

    let (planned_sid, planned_turn, before) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(
        recalled_ids(&before.selection),
        vec![dropped.memory_id.clone(), keep.memory_id.clone()]
    );

    let revoked = db.revoke_recall_memory(&dropped.memory_id).expect("revoke");
    assert_eq!(revoked.memory.status, STATUS_REVOKED);
    assert!(!revoked.already_revoked);
    let again = db
        .revoke_recall_memory(&dropped.memory_id)
        .expect("revoke again");
    assert!(again.already_revoked);

    let cached = db
        .take_turn_recall_memories(&planned_sid, &planned_turn, true, &[])
        .expect("planned before revoke");
    assert_eq!(recalled_ids(&cached), vec![keep.memory_id.clone()]);
    assert!(
        cached
            .skipped
            .iter()
            .any(|s| s.memory_id == dropped.memory_id && s.reason_code == ERR_APPROVAL_REVOKED)
    );

    let (_, _, after) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(recalled_ids(&after.selection), vec![keep.memory_id.clone()]);

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE approved_recall_memories SET status = 'active' WHERE memory_id = ?1",
            params![dropped.memory_id],
        )?;
        Ok(())
    })
    .expect("simulate stale cache row");
    let (_, _, stale) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(recalled_ids(&stale.selection), vec![keep.memory_id.clone()]);
    let healed = db
        .get_recall_memory(&dropped.memory_id)
        .expect("get")
        .expect("row");
    assert_eq!(healed.status, STATUS_REVOKED);
}

#[test]
fn source_change_delete_or_project_move_invalidates_and_requires_reapproval() {
    let db = open_db();
    let pid = seed_project(&db, "invalidate");
    let other = seed_project(&db, "invalidate-other");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (edit_iid, _) = owner_message(&db, &src, "Original wording.");
    let (del_iid, _) = owner_message(&db, &src, "Will be deleted.");
    let moved_src = seed_session(&db, Some(&pid), json!({}));
    let (moved_iid, _) = owner_message(&db, &moved_src, "Will move projects.");
    let edited = approve(&db, &quote_ref(&src, &edit_iid, "Original wording."), false);
    let deleted = approve(&db, &quote_ref(&src, &del_iid, "Will be deleted."), false);
    let moved = approve(
        &db,
        &quote_ref(&moved_src, &moved_iid, "Will move projects."),
        false,
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE items SET data = json_set(json_set(data, '$.input.text', 'Changed wording.'), '$.contentRevision', 2) \
             WHERE session_id = ?1 AND id = ?2",
            params![src, edit_iid],
        )?;
        conn.execute(
            "DELETE FROM items WHERE session_id = ?1 AND id = ?2",
            params![src, del_iid],
        )?;
        conn.execute(
            "UPDATE sessions SET project_id = ?1 WHERE id = ?2",
            params![other, moved_src],
        )?;
        Ok(())
    })
    .expect("mutate sources");

    let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert!(plan.selection.recalled.is_empty());
    let reasons: Vec<(String, String)> = plan
        .selection
        .skipped
        .iter()
        .map(|s| (s.memory_id.clone(), s.reason_code.clone()))
        .collect();
    assert!(reasons.contains(&(
        edited.memory_id.clone(),
        ERR_SOURCE_REVISION_MISMATCH.to_string()
    )));
    assert!(reasons.contains(&(
        deleted.memory_id.clone(),
        "source_item_not_found".to_string()
    )));
    assert!(reasons.contains(&(
        moved.memory_id.clone(),
        ERR_CROSS_SCOPE_RECALL_FORBIDDEN.to_string()
    )));
    for id in [&edited.memory_id, &deleted.memory_id, &moved.memory_id] {
        assert_eq!(
            db.get_recall_memory(id).expect("get").expect("row").status,
            STATUS_INVALIDATED
        );
    }

    let stale_ref = quote_ref(&src, &edit_iid, "Original wording.");
    let err = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &stale_ref,
            pinned: false,
            supersedes_id: None,
        })
        .expect_err("stale revision");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: ERR_SOURCE_REVISION_MISMATCH,
            ..
        }
    ));
    let fresh_ref = QuoteRef {
        content_revision: 2,
        content_sha256: compute_content_sha256("Changed wording."),
        ..stale_ref
    };
    let reapproved = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &fresh_ref,
            pinned: false,
            supersedes_id: Some(&edited.memory_id),
        })
        .expect("re-approve");
    assert_eq!(
        reapproved.superseded.as_deref(),
        Some(edited.memory_id.as_str())
    );
    let (_, _, replan) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(
        recalled_ids(&replan.selection),
        vec![reapproved.memory.memory_id]
    );
    assert_eq!(replan.selection.recalled[0].source.text, "Changed wording.");
}

#[test]
fn exclusion_budget_duplicates_supersede_and_scope_rules_hold() {
    let db = open_db();
    let pid = seed_project(&db, "budget");
    let other = seed_project(&db, "budget-other");
    let src = seed_session(&db, Some(&pid), json!({}));
    let src2 = seed_session(&db, Some(&pid), json!({}));
    let (a_iid, _) = owner_message(&db, &src, "Same sentence.");
    let (b_iid, _) = owner_message(&db, &src2, "Same sentence.  ");
    let a = approve(&db, &quote_ref(&src, &a_iid, "Same sentence."), false);
    let b = approve(&db, &quote_ref(&src2, &b_iid, "Same sentence.  "), false);
    let dup = approve(&db, &quote_ref(&src, &a_iid, "Same sentence."), false);
    assert_eq!(dup.memory_id, a.memory_id);

    let conflict = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &quote_ref(&src, &a_iid, "Same sentence."),
            pinned: true,
            supersedes_id: None,
        })
        .expect_err("conflicting re-approval");
    assert!(matches!(
        conflict,
        DbError::Conflict {
            code: ERR_IDEMPOTENCY_KEY_CONFLICT,
            ..
        }
    ));

    let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(plan.selection.recalled.len(), 1);
    assert!(
        plan.selection
            .skipped
            .iter()
            .any(|s| s.reason_code == REASON_DUPLICATE_CONTENT)
    );

    let (_, _, excluded) =
        new_session_with_first_turn(&db, &pid, &[a.memory_id.clone(), b.memory_id.clone()]);
    assert!(excluded.selection.recalled.is_empty());
    let (_, _, after_exclusion) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(after_exclusion.selection.recalled.len(), 1);

    let big = "x".repeat(MAX_APPROVED_RECALL_BYTES - 1000);
    let (big_iid, _) = owner_message(&db, &src, &big);
    let big_mem = approve(&db, &quote_ref(&src, &big_iid, &big), true);
    let (_, _, budget) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(
        recalled_ids(&budget.selection),
        vec![big_mem.memory_id.clone()]
    );
    assert!(budget.selection.total_bytes <= MAX_APPROVED_RECALL_BYTES);
    assert_eq!(
        budget.selection.total_bytes,
        format_approved_memory_block(&budget.selection.recalled)
            .expect("block")
            .len()
    );
    assert!(
        budget
            .selection
            .skipped
            .iter()
            .any(|s| s.reason_code == ERR_RECALL_BUDGET_EXCEEDED)
    );

    let other_sid = seed_session(&db, Some(&other), json!({}));
    let (_, other_turn) = owner_message(&db, &other_sid, "other project");
    let foreign = db
        .plan_new_session_recall(&other_sid, &other_turn, &[], &[])
        .expect("other");
    assert!(foreign.selection.recalled.is_empty());

    let child = seed_session(&db, Some(&pid), json!({ "parentSessionId": src }));
    let (_, child_turn) = owner_message(&db, &child, "child");
    assert!(
        db.plan_new_session_recall(&child, &child_turn, &[], &[])
            .expect("child")
            .selection
            .recalled
            .is_empty()
    );

    let no_project = seed_session(&db, None, json!({}));
    let (np_iid, np_turn) = owner_message(&db, &no_project, "No project rule.");
    let err = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &quote_ref(&no_project, &np_iid, "No project rule."),
            pinned: false,
            supersedes_id: None,
        })
        .expect_err("no project");
    assert!(matches!(
        err,
        DbError::Forbidden {
            code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
            ..
        }
    ));
    assert!(
        db.plan_new_session_recall(&no_project, &np_turn, &[], &[])
            .expect("np")
            .selection
            .recalled
            .is_empty()
    );

    db.revoke_recall_memory(&a.memory_id).expect("revoke a");
    let (c_iid, _) = owner_message(&db, &src2, "Replacement sentence.");
    let err = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &quote_ref(&src2, &c_iid, "Replacement sentence."),
            pinned: true,
            supersedes_id: Some(&a.memory_id),
        })
        .expect_err("supersede revoked");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: ERR_APPROVAL_REVOKED,
            ..
        }
    ));
    assert!(matches!(
        db.revoke_recall_memory("missing-memory")
            .expect_err("missing"),
        DbError::NotFound {
            code: ERR_RECALL_MEMORY_NOT_FOUND,
            ..
        }
    ));
}

fn offline_lock(dir: &Path) -> VerifiedOfflineServerLock {
    let lock_path = dir.join("desk.server.lock");
    fs::write(&lock_path, format!("{}\n", std::process::id())).expect("lock");
    VerifiedOfflineServerLock::verify_owned_lock_file(&lock_path).expect("verify lock")
}

fn restore(dir: &Path, db_path: &Path, backup: &Path) {
    let lock = offline_lock(dir);
    restore_offline_verified_backup_staged(
        &lock,
        db_path,
        backup,
        Some(&migrations_dir()),
        |_, _| Ok(()),
    )
    .expect("offline restore");
    let _ = fs::remove_file(dir.join("desk.server.lock"));
}

#[test]
fn revoked_memory_stays_revoked_across_multi_step_old_backup_restore_and_reopen() {
    let dir = temp_dir("restore");
    let db_path = dir.join("agentflow.db");
    let oldest = dir.join("backup-oldest.db");
    let middle = dir.join("backup-middle.db");

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open");
    let pid = seed_project(&db, "restore");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (keep_iid, _) = owner_message(&db, &src, "Restore keep.");
    let (gone_iid, _) = owner_message(&db, &src, "Restore revoked.");
    let keep = approve(&db, &quote_ref(&src, &keep_iid, "Restore keep."), false);
    let gone = approve(&db, &quote_ref(&src, &gone_iid, "Restore revoked."), false);
    db.vacuum_into_verified(&oldest).expect("oldest backup");
    let (late_iid, _) = owner_message(&db, &src, "Restore late.");
    approve(&db, &quote_ref(&src, &late_iid, "Restore late."), false);
    db.vacuum_into_verified(&middle).expect("middle backup");
    db.revoke_recall_memory(&gone.memory_id).expect("revoke");
    db.close().expect("close");
    drop(db);

    restore(&dir, &db_path, &middle);
    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen 1");
    let (_, _, plan) = new_session_with_first_turn(&reopened, &pid, &[]);
    let ids = recalled_ids(&plan.selection);
    assert!(!ids.contains(&gone.memory_id));
    assert!(ids.contains(&keep.memory_id));
    assert_eq!(
        reopened
            .get_recall_memory(&gone.memory_id)
            .expect("get")
            .expect("row")
            .status,
        STATUS_REVOKED
    );
    reopened.close().expect("close 1");
    drop(reopened);

    restore(&dir, &db_path, &oldest);
    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen 2");
    let (_, _, plan) = new_session_with_first_turn(&reopened, &pid, &[]);
    assert_eq!(recalled_ids(&plan.selection), vec![keep.memory_id.clone()]);
    assert!(
        plan.selection
            .skipped
            .iter()
            .any(|s| s.memory_id == gone.memory_id && s.reason_code == ERR_APPROVAL_REVOKED)
    );
    assert!(
        reopened
            .list_recall_memories(Some(&pid))
            .expect("list")
            .iter()
            .any(|m| m.memory_id == gone.memory_id && m.status == STATUS_REVOKED)
    );
    reopened.close().expect("close 2");
    drop(reopened);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn exclude_ids_parse_rejects_non_arrays_and_non_strings() {
    assert!(parse_exclude_memory_ids(None).expect("none").is_empty());
    assert_eq!(
        parse_exclude_memory_ids(Some(&json!(["b", "a", "a"]))).expect("ids"),
        vec!["a".to_string(), "b".to_string()]
    );
    assert!(parse_exclude_memory_ids(Some(&json!("a"))).is_err());
    assert!(parse_exclude_memory_ids(Some(&json!([1]))).is_err());
    assert!(parse_exclude_memory_ids(Some(&json!(vec!["x"; MAX_EXCLUDE_MEMORY_IDS + 1]))).is_err());
}

#[test]
fn r1_first_delivery_consumes_injection_so_retry_gets_nothing() {
    let db = open_db();
    let pid = seed_project(&db, "r1-consume");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (iid, _) = owner_message(&db, &src, "Consume once.");
    approve(&db, &quote_ref(&src, &iid, "Consume once."), false);
    let (sid, turn_id, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(plan.selection.recalled.len(), 1);
    let first = db
        .take_turn_recall_memories(&sid, &turn_id, true, &[])
        .expect("first");
    assert_eq!(first.recalled.len(), 1);
    let retry = db
        .take_turn_recall_memories(&sid, &turn_id, true, &[])
        .expect("retry");
    assert!(retry.recalled.is_empty());
}

#[test]
fn r1_superseded_memory_keeps_superseded_status_when_planned_turn_loads() {
    let db = open_db();
    let pid = seed_project(&db, "r1-supersede");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (old_iid, _) = owner_message(&db, &src, "Old rule.");
    let (new_iid, _) = owner_message(&db, &src, "New rule.");
    let old = approve(&db, &quote_ref(&src, &old_iid, "Old rule."), false);
    let (sid, turn_id, _) = new_session_with_first_turn(&db, &pid, &[]);
    db.approve_recall_memory(&ApproveRecallMemoryInput {
        actor: "desktop_owner:local-human",
        source: &quote_ref(&src, &new_iid, "New rule."),
        pinned: false,
        supersedes_id: Some(&old.memory_id),
    })
    .expect("supersede");
    let loaded = db
        .take_turn_recall_memories(&sid, &turn_id, true, &[])
        .expect("load");
    assert!(loaded.recalled.is_empty());
    assert!(
        loaded
            .skipped
            .iter()
            .any(|s| s.memory_id == old.memory_id && s.reason_code == REASON_APPROVAL_SUPERSEDED)
    );
    assert_eq!(
        db.get_recall_memory(&old.memory_id)
            .expect("get")
            .expect("row")
            .status,
        STATUS_SUPERSEDED
    );
}

#[test]
fn r1_non_user_started_session_gets_no_recall() {
    let db = open_db();
    let pid = seed_project(&db, "r1-started-by");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (iid, _) = owner_message(&db, &src, "Human only.");
    approve(&db, &quote_ref(&src, &iid, "Human only."), false);
    for kind in ["automation", "pm", "orchestrator"] {
        let sid = seed_session(&db, Some(&pid), json!({ "startedBy": { "kind": kind } }));
        let (_, turn_id) = owner_message(&db, &sid, "go");
        let plan = db
            .plan_new_session_recall(&sid, &turn_id, &[], &[])
            .expect("plan");
        assert!(plan.selection.recalled.is_empty(), "{kind}");
    }
}

#[test]
fn r1_preview_repairs_agree_with_list_items() {
    let db = open_db();
    let pid = seed_project(&db, "r1-preview");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (iid, _) = owner_message(&db, &src, "Preview me.");
    let memory = approve(&db, &quote_ref(&src, &iid, "Preview me."), false);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE items SET data = json_set(json_set(data, '$.input.text', 'Edited.'), '$.contentRevision', 2) \
             WHERE session_id = ?1 AND id = ?2",
            params![src, iid],
        )?;
        Ok(())
    })
    .expect("edit");
    let preview = db.preview_new_session_recall(&pid, &[]).expect("preview");
    assert!(preview.recalled.is_empty());
    let listed = db.list_recall_memories(Some(&pid)).expect("list");
    let row = listed
        .iter()
        .find(|m| m.memory_id == memory.memory_id)
        .expect("row");
    assert_eq!(row.status, STATUS_INVALIDATED);
}

#[test]
fn r1_oversized_source_is_rejected_at_approval() {
    let db = open_db();
    let pid = seed_project(&db, "r1-oversize");
    let src = seed_session(&db, Some(&pid), json!({}));
    let big = "y".repeat(MAX_APPROVED_RECALL_BYTES - 4);
    let (iid, _) = owner_message(&db, &src, &big);
    let err = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &quote_ref(&src, &iid, &big),
            pinned: false,
            supersedes_id: None,
        })
        .expect_err("oversized");
    assert!(matches!(
        err,
        DbError::InvalidInput {
            code: ERR_RECALL_BUDGET_EXCEEDED,
            ..
        }
    ));
}

#[test]
fn r1_invalidated_memory_stays_blocked_after_old_backup_restore() {
    let dir = temp_dir("r1-invalidate-restore");
    let db_path = dir.join("agentflow.db");
    let backup = dir.join("backup.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open");
    let pid = seed_project(&db, "r1-inv-restore");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (iid, _) = owner_message(&db, &src, "Before edit.");
    let memory = approve(&db, &quote_ref(&src, &iid, "Before edit."), false);
    db.vacuum_into_verified(&backup).expect("backup");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE items SET data = json_set(json_set(data, '$.input.text', 'After edit.'), '$.contentRevision', 2) \
             WHERE session_id = ?1 AND id = ?2",
            params![src, iid],
        )?;
        Ok(())
    })
    .expect("edit");
    let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert!(plan.selection.recalled.is_empty());
    db.close().expect("close");
    drop(db);
    restore(&dir, &db_path, &backup);
    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen");
    let (_, _, after) = new_session_with_first_turn(&reopened, &pid, &[]);
    assert!(!recalled_ids(&after.selection).contains(&memory.memory_id));
    reopened.close().expect("close");
    drop(reopened);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r1_client_message_idempotency_compares_exclude_memory_ids() {
    let existing = json!({
        "input": { "text": "same" },
        "excludeMemoryIds": ["mem-a"]
    })
    .to_string();
    let same = af_desk_db::conversation_recall::check_client_message_idempotency(
        &existing,
        "same",
        &json!({ "excludeMemoryIds": ["mem-a"] }),
    );
    assert!(same.is_ok());
    let changed = af_desk_db::conversation_recall::check_client_message_idempotency(
        &existing,
        "same",
        &json!({ "excludeMemoryIds": ["mem-b"] }),
    );
    assert!(matches!(
        changed,
        Err(DbError::Conflict {
            code: af_desk_db::conversation_recall::ERR_IDEMPOTENCY_KEY_CONFLICT,
            ..
        })
    ));
}

#[test]
fn r1_budget_skip_does_not_block_later_duplicate_and_quotes_are_excluded_at_plan() {
    let db = open_db();
    let pid = seed_project(&db, "r1-budget-order");
    let src = seed_session(&db, Some(&pid), json!({}));
    let filler = "f".repeat(MAX_APPROVED_RECALL_BYTES - 1300);
    let (filler_iid, _) = owner_message(&db, &src, &filler);
    let padded = format!("Dup rule.{}", " ".repeat(900));
    let (padded_iid, _) = owner_message(&db, &src, &padded);
    let (plain_iid, _) = owner_message(&db, &src, "Dup rule.");
    let (quoted_iid, _) = owner_message(&db, &src, "Quoted rule.");
    approve(&db, &quote_ref(&src, &plain_iid, "Dup rule."), false);
    let padded_mem = approve(&db, &quote_ref(&src, &padded_iid, &padded), false);
    let filler_mem = approve(&db, &quote_ref(&src, &filler_iid, &filler), true);
    let quoted_mem = approve(&db, &quote_ref(&src, &quoted_iid, "Quoted rule."), false);

    let sid = seed_session(&db, Some(&pid), json!({}));
    let (_, turn_id) = owner_message(&db, &sid, "go");
    let plan = db
        .plan_new_session_recall(&sid, &turn_id, &[], &[(src.clone(), quoted_iid.clone())])
        .expect("plan");
    let texts: Vec<&str> = plan
        .selection
        .recalled
        .iter()
        .map(|r| r.source.text.as_str())
        .collect();
    assert_eq!(texts, vec![filler.as_str(), "Dup rule."]);
    assert!(plan.selection.skipped.iter().any(
        |s| s.memory_id == padded_mem.memory_id && s.reason_code == ERR_RECALL_BUDGET_EXCEEDED
    ));
    assert!(plan.selection.skipped.iter().any(
        |s| s.memory_id == quoted_mem.memory_id && s.reason_code == REASON_QUOTED_THIS_REQUEST
    ));
    assert!(!recalled_ids(&plan.selection).contains(&quoted_mem.memory_id));
    assert_eq!(recalled_ids(&plan.selection)[0], filler_mem.memory_id);
    assert!(plan.selection.total_bytes <= MAX_APPROVED_RECALL_BYTES);
}

#[test]
fn r1_queued_recovery_consumes_without_delivering() {
    let db = open_db();
    let pid = seed_project(&db, "r1-recovery");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (iid, _) = owner_message(&db, &src, "Recovery rule.");
    let memory = approve(&db, &quote_ref(&src, &iid, "Recovery rule."), false);
    let (sid, turn_id, _) = new_session_with_first_turn(&db, &pid, &[]);
    let recovered = db
        .take_turn_recall_memories(&sid, &turn_id, false, &[])
        .expect("recovery");
    assert!(recovered.recalled.is_empty());
    assert_eq!(recovered.skipped[0].memory_id, memory.memory_id);
    assert_eq!(recovered.skipped[0].reason_code, REASON_NOT_FIRST_DELIVERY);
    assert!(
        db.take_turn_recall_memories(&sid, &turn_id, true, &[])
            .expect("after")
            .recalled
            .is_empty()
    );
}

#[test]
fn r2_restore_of_invalidated_backup_keeps_later_revocation_dominant() {
    let dir = temp_dir("r2-inv-then-revoke");
    let db_path = dir.join("agentflow.db");
    let backup = dir.join("backup.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open");
    let pid = seed_project(&db, "r2-inv-revoke");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (iid, _) = owner_message(&db, &src, "Invalidate then revoke.");
    let memory = approve(
        &db,
        &quote_ref(&src, &iid, "Invalidate then revoke."),
        false,
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE items SET data = json_set(json_set(data, '$.input.text', 'Edited.'), '$.contentRevision', 2) \
             WHERE session_id = ?1 AND id = ?2",
            params![src, iid],
        )?;
        Ok(())
    })
    .expect("edit");
    let (_, _, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert!(plan.selection.recalled.is_empty());
    assert_eq!(
        db.get_recall_memory(&memory.memory_id)
            .expect("get")
            .expect("row")
            .status,
        STATUS_INVALIDATED
    );
    db.vacuum_into_verified(&backup).expect("backup");
    assert!(
        !db.revoke_recall_memory(&memory.memory_id)
            .expect("revoke")
            .already_revoked
    );
    db.close().expect("close");
    drop(db);
    restore(&dir, &db_path, &backup);
    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen");
    let loaded = reopened
        .get_recall_memory(&memory.memory_id)
        .expect("get")
        .expect("row");
    assert_eq!(loaded.status, STATUS_REVOKED);
    assert!(
        reopened
            .revoke_recall_memory(&memory.memory_id)
            .expect("re-revoke")
            .already_revoked
    );
    let (src2_iid, _) = owner_message(&reopened, &src, "Replacement after restore.");
    let err = reopened
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &quote_ref(&src, &src2_iid, "Replacement after restore."),
            pinned: false,
            supersedes_id: Some(&memory.memory_id),
        })
        .expect_err("revoked memory cannot be superseded");
    assert!(matches!(err, DbError::Conflict { .. }), "{err:?}");
    reopened.close().expect("close");
    drop(reopened);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn r2_planned_ids_stay_readable_after_first_delivery_for_duplicate_responses() {
    let db = open_db();
    let pid = seed_project(&db, "r2-planned");
    let src = seed_session(&db, Some(&pid), json!({}));
    let (iid, _) = owner_message(&db, &src, "Planned stays visible.");
    let memory = approve(&db, &quote_ref(&src, &iid, "Planned stays visible."), false);
    let (sid, turn_id, plan) = new_session_with_first_turn(&db, &pid, &[]);
    assert_eq!(
        recalled_ids(&plan.selection),
        vec![memory.memory_id.clone()]
    );
    assert_eq!(
        db.planned_recall_memory_ids(&sid, &turn_id)
            .expect("planned"),
        vec![memory.memory_id.clone()]
    );
    db.take_turn_recall_memories(&sid, &turn_id, true, &[])
        .expect("deliver");
    assert_eq!(
        db.planned_recall_memory_ids(&sid, &turn_id)
            .expect("planned"),
        vec![memory.memory_id.clone()]
    );
    assert!(
        db.planned_recall_memory_ids(&sid, "other-turn")
            .expect("planned")
            .is_empty()
    );
}
