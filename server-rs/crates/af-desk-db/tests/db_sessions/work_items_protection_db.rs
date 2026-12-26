use std::path::PathBuf;

use af_desk_db::work_items::{
    ERR_MCP_TERMINAL_STATUS_LOCKED, ERR_MCP_USER_CONFIRMED_FORBIDDEN, ERR_MCP_USER_ONLY_STATUS,
    ERR_SESSION_ARCHIVED, ERR_WORK_ITEM_HUMAN_PROTECTED, ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT,
    ERR_WORK_ITEM_REVISION_CONFLICT, SessionWorkItemProtectionRecord,
    WORK_ITEM_STATUS_DROPPED_BY_USER, WORK_ITEM_STATUS_IN_PROGRESS, WORK_ITEM_STATUS_OPEN,
    WORK_ITEM_STATUS_VERIFIED_DONE, ensure_work_items_schema,
};
use af_desk_db::{
    DbError, DeskDb, TransitionSessionWorkItemInput, UpsertSessionWorkItemInput, WorkItemActor,
};
use af_redact::sha256_hex;
use serde_json::json;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn open_test_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db")
}

fn seed_session(db: &DeskDb) -> String {
    db.create_session(
        &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
        af_desk_db::UsageInitiatorKind::Unknown,
    )
    .expect("create session")
    .0
    .id
}

fn protection_for(db: &DeskDb, sid: &str, item_id: &str) -> SessionWorkItemProtectionRecord {
    db.list_session_work_items_with_protections(sid)
        .expect("list with protections")
        .1
        .remove(item_id)
        .expect("missing protection")
}

#[test]
fn work_items_protection_migration_backfills_three_branches_idempotently() {
    let dir = std::env::temp_dir().join(format!("af-wi-prot-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("desk.db");

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("first open");
        let sid = seed_session(&db);
        db.with_conn(|conn| {
            conn.execute_batch(
                "DROP TABLE session_work_items;
                 DELETE FROM session_work_item_history;
                 CREATE TABLE session_work_items (
                     id TEXT NOT NULL,
                     session_id TEXT NOT NULL,
                     project_id TEXT,
                     origin_turn_seq INTEGER NOT NULL,
                     title TEXT NOT NULL,
                     assignee TEXT,
                     depends_on_json TEXT NOT NULL DEFAULT '[]',
                     verbatim_constraint TEXT,
                     status TEXT NOT NULL,
                     evidence_ref TEXT,
                     revision INTEGER NOT NULL DEFAULT 1,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL,
                     PRIMARY KEY (session_id, id)
                 );",
            )?;
            conn.execute(
                "INSERT INTO session_work_items
                 (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, revision, created_at, updated_at)
                 VALUES
                 ('wi-human-hist', ?1, NULL, 1, 'Human edited', NULL, '[]', NULL, 'open', NULL, 2, '2026-12-01T00:00:00Z', '2026-12-01T01:00:00Z'),
                 ('wi-agent-hist', ?1, NULL, 2, 'Agent only', NULL, '[]', NULL, 'open', NULL, 2, '2026-12-01T00:00:00Z', '2026-12-01T02:00:00Z'),
                 ('wi-no-hist', ?1, NULL, 3, 'Unknown origin', NULL, '[]', NULL, 'open', NULL, 1, '2026-12-01T00:00:00Z', '2026-12-01T03:00:00Z')",
                [&sid],
            )?;
            conn.execute(
                "INSERT INTO session_work_item_history
                 (session_id, work_item_id, revision, action, actor, from_status, to_status, title, assignee, depends_on_json, verbatim_constraint, evidence_ref, idempotency_key, created_at)
                 VALUES
                 (?1, 'wi-human-hist', 1, 'created', 'user_host', NULL, 'open', 'Human edited', NULL, '[]', NULL, NULL, NULL, '2026-12-01T00:30:00Z'),
                 (?1, 'wi-human-hist', 2, 'updated', 'agent_mcp', 'open', 'open', 'Human edited', NULL, '[]', NULL, NULL, NULL, '2026-12-01T01:00:00Z'),
                 (?1, 'wi-agent-hist', 1, 'created', 'agent_mcp', NULL, 'open', 'Agent only', NULL, '[]', NULL, NULL, NULL, '2026-12-01T00:10:00Z'),
                 (?1, 'wi-agent-hist', 2, 'updated', 'agent_mcp', 'open', 'open', 'Agent only', NULL, '[]', NULL, NULL, NULL, '2026-12-01T02:00:00Z')",
                [&sid],
            )?;
            ensure_work_items_schema(conn)?;
            ensure_work_items_schema(conn)
        })
        .expect("double ensure_work_items_schema");

        let p_human = protection_for(&db, &sid, "wi-human-hist");
        assert!(p_human.human_protected);
        assert!(!p_human.ai_edit_allowed);
        assert_eq!(p_human.last_editor, "agent");
        assert_eq!(
            p_human.last_human_edit_at.as_deref(),
            Some("2026-12-01T00:30:00Z")
        );

        let p_agent = protection_for(&db, &sid, "wi-agent-hist");
        assert!(!p_agent.human_protected);
        assert!(p_agent.ai_edit_allowed);
        assert_eq!(p_agent.last_editor, "agent");
        assert!(p_agent.last_human_edit_at.is_none());

        let p_unknown = protection_for(&db, &sid, "wi-no-hist");
        assert!(p_unknown.human_protected);
        assert!(!p_unknown.ai_edit_allowed);
        assert_eq!(p_unknown.last_editor, "human");
        assert_eq!(
            p_unknown.last_human_edit_at.as_deref(),
            Some("2026-12-01T03:00:00Z")
        );

        let human_blocked = db
            .transition_session_work_item(
                &sid,
                "wi-human-hist",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    expected_revision: Some(2),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("human history row must block agent");
        assert!(matches!(
            human_blocked,
            DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
        ));

        let unknown_blocked = db
            .transition_session_work_item(
                &sid,
                "wi-no-hist",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    expected_revision: Some(1),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("unknown origin row must be conservatively protected");
        assert!(matches!(
            unknown_blocked,
            DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
        ));

        let (pinned, _) = db
            .transition_session_work_item(
                &sid,
                "wi-agent-hist",
                TransitionSessionWorkItemInput {
                    pinned: Some(true),
                    expected_revision: Some(2),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("pin agent row");
        assert_eq!(pinned.revision, 3);
        let pin_block = db
            .transition_session_work_item(
                &sid,
                "wi-agent-hist",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    expected_revision: Some(3),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("pinned agent row must block agent");
        assert!(matches!(
            pin_block,
            DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
        ));

        let (unpinned, _) = db
            .transition_session_work_item(
                &sid,
                "wi-agent-hist",
                TransitionSessionWorkItemInput {
                    pinned: Some(false),
                    expected_revision: Some(3),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("unpin agent row");
        assert_eq!(unpinned.revision, 4);
        let (agent_resumed, _) = db
            .transition_session_work_item(
                &sid,
                "wi-agent-hist",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                    expected_revision: Some(4),
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect("agent edits allowed again after pin->unpin");
        assert_eq!(agent_resumed.revision, 5);

        db.close().expect("close");
    }

    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("second open");
    reopened
        .with_conn(|conn| {
            ensure_work_items_schema(conn)?;
            let count: i64 =
                conn.query_row("SELECT COUNT(*) FROM session_work_items", [], |r| r.get(0))?;
            assert_eq!(count, 3);
            Ok(())
        })
        .expect("verify preserved rows after reopen");
    reopened.close().expect("close reopened");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn expected_revision_required_on_existing_and_caller_chosen_creates() {
    let db = open_test_db();
    let sid = seed_session(&db);

    let missing_caller_create = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-req-rev".to_string()),
                title: "Missing revision on caller create".to_string(),
                expected_revision: None,
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("caller-chosen ID create without expectedRevision must fail");
    assert!(matches!(
        missing_caller_create,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let auto_id_ok = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: None,
                title: "Server assigned ID without rev".to_string(),
                expected_revision: None,
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("server-assigned ID create allows expectedRevision None");
    assert!(auto_id_ok.created);
    assert_eq!(auto_id_ok.item.revision, 1);

    let missing_upsert_update = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some(auto_id_ok.item.id.clone()),
                title: "Missing rev upsert update".to_string(),
                expected_revision: None,
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("existing row upsert without expectedRevision must fail");
    assert!(matches!(
        missing_upsert_update,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let missing_transition = db
        .transition_session_work_item(
            &sid,
            &auto_id_ok.item.id,
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                expected_revision: None,
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("transition without expectedRevision must fail");
    assert!(matches!(
        missing_transition,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let agent_row = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-agent-missing-rev".to_string()),
                title: "Agent owned row".to_string(),
                expected_revision: Some(0),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect("agent creates item with expectedRevision 0");
    let agent_missing_upsert = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some(agent_row.item.id.clone()),
                title: "Agent missing rev upsert".to_string(),
                expected_revision: None,
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent upsert without expectedRevision must fail with revision conflict");
    assert!(matches!(
        agent_missing_upsert,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let zero_on_existing = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some(auto_id_ok.item.id.clone()),
                title: "Reject zero on existing".to_string(),
                expected_revision: Some(0),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("expectedRevision Some(0) must reject existing row");
    assert!(matches!(
        zero_on_existing,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let stale_upsert = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some(auto_id_ok.item.id.clone()),
                title: "Reject stale rev".to_string(),
                expected_revision: Some(2),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("mismatched Some(rev) upsert must fail");
    assert!(matches!(
        stale_upsert,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let stale_transition = db
        .transition_session_work_item(
            &sid,
            &auto_id_ok.item.id,
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(2),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("mismatched Some(rev) transition must fail");
    assert!(matches!(
        stale_transition,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let nonzero_missing = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-does-not-exist".to_string()),
                title: "Reject nonzero missing".to_string(),
                expected_revision: Some(1),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("non-zero Some(rev) must reject missing row");
    assert!(matches!(
        nonzero_missing,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    let auto_id_nonzero = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: None,
                title: "Reject nonzero auto id".to_string(),
                expected_revision: Some(1),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("non-zero expectedRevision on server auto-ID create must fail");
    assert!(matches!(
        auto_id_nonzero,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));
}

#[test]
fn terminal_agent_mutation_checks_revision_before_terminal_lock() {
    let db = open_test_db();
    let sid = seed_session(&db);

    db.upsert_session_work_item(
        &sid,
        UpsertSessionWorkItemInput {
            id: Some("wi-term-order".to_string()),
            title: "Terminal ordering item".to_string(),
            expected_revision: Some(0),
            actor: WorkItemActor::UserHost,
            ..Default::default()
        },
    )
    .expect("create item");
    let (done, _) = db
        .transition_session_work_item(
            &sid,
            "wi-term-order",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some(Some("cargo test PASS".to_string())),
                expected_revision: Some(1),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("mark terminal");
    assert_eq!(done.revision, 2);

    for bad_rev in [None, Some(1)] {
        let upsert_err = db
            .upsert_session_work_item(
                &sid,
                UpsertSessionWorkItemInput {
                    id: Some("wi-term-order".to_string()),
                    title: "Agent stale or missing upsert".to_string(),
                    expected_revision: bad_rev,
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("missing or stale revision must fail before terminal lock on upsert");
        assert!(matches!(
            upsert_err,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
        ));

        let trans_err = db
            .transition_session_work_item(
                &sid,
                "wi-term-order",
                TransitionSessionWorkItemInput {
                    status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                    expected_revision: bad_rev,
                    actor: WorkItemActor::AgentMcp,
                    ..Default::default()
                },
            )
            .expect_err("missing or stale revision must fail before terminal lock on transition");
        assert!(matches!(
            trans_err,
            DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
        ));
    }

    let upsert_locked = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-term-order".to_string()),
                title: "Agent matching revision upsert".to_string(),
                expected_revision: Some(2),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("matching revision must hit terminal lock on upsert");
    assert!(matches!(
        upsert_locked,
        DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
    ));

    let trans_locked = db
        .transition_session_work_item(
            &sid,
            "wi-term-order",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(2),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("matching revision must hit terminal lock on transition");
    assert!(matches!(
        trans_locked,
        DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
    ));
}

#[test]
fn batch_upsert_missing_expected_revision_rolls_back_all_and_records_no_receipt() {
    let db = open_test_db();
    let sid = seed_session(&db);
    let head_before = db.head_seq().expect("head seq before");

    let err = db
        .upsert_session_work_items_batch_with_idempotency(
            &sid,
            vec![
                UpsertSessionWorkItemInput {
                    id: Some("wi-batch-ok".to_string()),
                    title: "Valid leading item".to_string(),
                    expected_revision: Some(0),
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
                UpsertSessionWorkItemInput {
                    id: Some("wi-batch-missing-rev".to_string()),
                    title: "Missing revision item".to_string(),
                    expected_revision: None,
                    actor: WorkItemActor::UserHost,
                    ..Default::default()
                },
            ],
            Some("batch-missing-rev-key"),
        )
        .expect_err("missing expectedRevision mid-batch must fail");
    assert!(matches!(
        err,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_REVISION_CONFLICT
    ));

    assert!(
        db.list_session_work_items(&sid)
            .expect("list after rollback")
            .is_empty()
    );
    assert_eq!(db.head_seq().expect("head seq after"), head_before);
    assert!(
        db.list_session_work_item_history(&sid, None)
            .expect("history after rollback")
            .is_empty()
    );
    let receipt_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM session_work_item_mutations WHERE session_id = ?1",
                [&sid],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("count receipts");
    assert_eq!(receipt_count, 0);
}

#[test]
fn human_created_and_pinned_rows_block_agent_even_with_latest_revision() {
    let db = open_test_db();
    let sid = seed_session(&db);

    let created = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-human".to_string()),
                title: "Human owned requirement".to_string(),
                verbatim_constraint: Some("Never overwrite".to_string()),
                expected_revision: Some(0),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("human creates item");
    assert_eq!(created.item.revision, 1);
    let prot = created.protection.expect("protection snapshot");
    assert!(!prot.pinned);
    assert!(prot.human_protected);
    assert_eq!(prot.last_editor, "human");
    assert!(!prot.ai_edit_allowed);
    assert!(prot.last_human_edit_at.is_some());

    let head_before = db.head_seq().expect("head seq");
    let hist_before = db
        .list_session_work_item_history(&sid, Some("wi-human"))
        .expect("history before")
        .len();

    let agent_upsert_err = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-human".to_string()),
                title: "Agent attempted rename".to_string(),
                expected_revision: Some(1),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent upsert must be blocked");
    assert!(matches!(
        agent_upsert_err,
        DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
    ));

    let agent_noop_err = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-human".to_string()),
                title: "Human owned requirement".to_string(),
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(1),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent noop on protected row must still be blocked");
    assert!(matches!(
        agent_noop_err,
        DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
    ));

    let agent_transition_err = db
        .transition_session_work_item(
            &sid,
            "wi-human",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                expected_revision: Some(1),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent transition must be blocked");
    assert!(matches!(
        agent_transition_err,
        DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
    ));

    let agent_spoof_err = db
        .transition_session_work_item(
            &sid,
            "wi-human",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some(Some("user_confirmed".to_string())),
                expected_revision: Some(1),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent user_confirmed spoof must be blocked");
    assert!(matches!(
        agent_spoof_err,
        DbError::Forbidden { code, .. } if code == ERR_MCP_USER_CONFIRMED_FORBIDDEN
    ));

    let agent_drop_err = db
        .transition_session_work_item(
            &sid,
            "wi-human",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
                expected_revision: Some(1),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent drop must be blocked");
    assert!(matches!(
        agent_drop_err,
        DbError::Forbidden { code, .. } if code == ERR_MCP_USER_ONLY_STATUS
    ));

    assert_eq!(db.head_seq().expect("head unchanged"), head_before);
    assert_eq!(
        db.list_session_work_item_history(&sid, Some("wi-human"))
            .expect("history unchanged")
            .len(),
        hist_before
    );

    let agent_flag_create_err = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-agent-flag".to_string()),
                title: "Try self-pin".to_string(),
                pinned: Some(true),
                expected_revision: Some(0),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent cannot set pinned");
    assert!(matches!(
        agent_flag_create_err,
        DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
    ));
}

#[test]
fn for_create_human_protected_false_matches_for_update_symmetry() {
    let db = open_test_db();
    let sid = seed_session(&db);

    let created = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-delegated-create".to_string()),
                title: "Created unlocked for AI".to_string(),
                expected_revision: Some(0),
                human_protected: Some(false),
                ai_edit_allowed: None,
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("human creates unlocked item");
    let prot = created.protection.expect("protection");
    assert!(!prot.human_protected);
    assert!(prot.ai_edit_allowed);

    let (edited, _) = db
        .transition_session_work_item(
            &sid,
            "wi-delegated-create",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                expected_revision: Some(1),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect("agent edits item created with humanProtected=false");
    assert_eq!(edited.revision, 2);
    assert_eq!(edited.status, WORK_ITEM_STATUS_IN_PROGRESS);
}

#[test]
fn human_grant_pin_unpin_reprotect_and_terminal_lifecycle_invariants() {
    let db = open_test_db();
    let sid = seed_session(&db);

    db.upsert_session_work_item(
        &sid,
        UpsertSessionWorkItemInput {
            id: Some("wi-flow".to_string()),
            title: "Initial human title".to_string(),
            expected_revision: Some(0),
            actor: WorkItemActor::UserHost,
            ..Default::default()
        },
    )
    .expect("create");

    let (granted, _) = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                ai_edit_allowed: Some(true),
                expected_revision: Some(1),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("grant ai edit");
    assert_eq!(granted.revision, 2);
    let prot_granted = protection_for(&db, &sid, "wi-flow");
    assert!(!prot_granted.human_protected);
    assert!(prot_granted.ai_edit_allowed);
    assert!(!prot_granted.pinned);

    let (agent_edited, _) = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                expected_revision: Some(2),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect("agent edit allowed after explicit grant");
    assert_eq!(agent_edited.revision, 3);
    assert_eq!(agent_edited.status, WORK_ITEM_STATUS_IN_PROGRESS);

    let (pinned, _) = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                pinned: Some(true),
                expected_revision: Some(3),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("human pins item");
    assert_eq!(pinned.revision, 4);

    let blocked_by_pin = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(4),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("pin must override ai_edit_allowed");
    assert!(matches!(
        blocked_by_pin,
        DbError::Forbidden { code, .. } if code == ERR_WORK_ITEM_HUMAN_PROTECTED
    ));

    let (unpinned_reprotected, _) = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                pinned: Some(false),
                title: Some("Edited by human again".to_string()),
                expected_revision: Some(4),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("human unpins and edits title");
    assert_eq!(unpinned_reprotected.revision, 5);
    let prot_after = protection_for(&db, &sid, "wi-flow");
    assert!(!prot_after.pinned);
    assert!(prot_after.human_protected);
    assert!(!prot_after.ai_edit_allowed);

    let (done, _) = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some(Some("cargo test PASS".to_string())),
                expected_revision: Some(5),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("human completes with evidence");
    assert_eq!(done.revision, 6);

    let agent_reopen = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(6),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("agent cannot reopen terminal");
    assert!(matches!(
        agent_reopen,
        DbError::Forbidden { code, .. } if code == ERR_MCP_TERMINAL_STATUS_LOCKED
    ));

    let (reopened, _) = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(6),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("human reopens terminal");
    assert_eq!(reopened.revision, 7);

    let (dropped, _) = db
        .transition_session_work_item(
            &sid,
            "wi-flow",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
                expected_revision: Some(7),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("human drops item");
    assert_eq!(dropped.revision, 8);
}

#[test]
fn idempotency_snapshot_and_legacy_fingerprint_compatibility() {
    let db = open_test_db();
    let sid = seed_session(&db);

    let created = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-snap".to_string()),
                title: "Snapshot create".to_string(),
                expected_revision: Some(0),
                idempotency_key: Some("k-snap-1".to_string()),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("create rev 1");
    assert_eq!(created.item.revision, 1);
    assert!(!created.protection.as_ref().expect("prot").pinned);

    let (pinned, _) = db
        .transition_session_work_item(
            &sid,
            "wi-snap",
            TransitionSessionWorkItemInput {
                pinned: Some(true),
                expected_revision: Some(1),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("pin at rev 2");
    assert_eq!(pinned.revision, 2);

    let replay = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-snap".to_string()),
                title: "Snapshot create".to_string(),
                expected_revision: Some(0),
                idempotency_key: Some("k-snap-1".to_string()),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("replay rev 1");
    assert!(replay.deduplicated);
    assert_eq!(replay.item.revision, 1);
    assert!(!replay.protection.expect("snapshot protection").pinned);

    let legacy_fp = sha256_hex(
        json!({
            "id": "wi-snap",
            "projectId": null,
            "originTurnSeq": null,
            "title": "Snapshot create",
            "assignee": { "present": false },
            "dependsOn": null,
            "verbatimConstraint": { "present": false },
            "status": null,
            "evidenceRef": { "present": false },
            "expectedRevision": 0,
            "actor": "user_host",
        })
        .to_string()
        .as_bytes(),
    );
    let stored_fp: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT request_fingerprint FROM session_work_item_mutations WHERE session_id = ?1 AND idempotency_key = 'k-snap-1'",
                [&sid],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("read stored fingerprint");
    assert_eq!(stored_fp, legacy_fp);

    let legacy_response = json!({
        "item": created.item,
        "created": true,
        "seq": created.seq,
        "deduplicated": false
    })
    .to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO session_work_item_mutations
             (session_id, idempotency_key, actor, operation, request_fingerprint, response_json, seq, created_at)
             VALUES (?1, 'k-legacy-no-prot', 'user_host', 'upsert', ?2, ?3, ?4, '2026-12-01T00:00:00Z')",
            af_desk_db::rusqlite::params![sid, legacy_fp, legacy_response, created.seq],
        )
        .map_err(DbError::from)
    })
    .expect("seed legacy receipt without protection field");

    let legacy_replay_stale = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-snap".to_string()),
                title: "Snapshot create".to_string(),
                expected_revision: Some(0),
                idempotency_key: Some("k-legacy-no-prot".to_string()),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("legacy receipt replay after revision advance");
    assert!(legacy_replay_stale.deduplicated);
    assert_eq!(legacy_replay_stale.item.revision, 1);
    assert!(
        legacy_replay_stale.protection.is_none(),
        "must not mix rev 2 protection onto rev 1 legacy receipt"
    );

    let same_rev_item = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-legacy-match".to_string()),
                title: "Legacy match create".to_string(),
                expected_revision: Some(0),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("seed matching rev item");
    let match_fp = sha256_hex(
        json!({
            "id": "wi-legacy-match",
            "projectId": null,
            "originTurnSeq": null,
            "title": "Legacy match create",
            "assignee": { "present": false },
            "dependsOn": null,
            "verbatimConstraint": { "present": false },
            "status": null,
            "evidenceRef": { "present": false },
            "expectedRevision": 0,
            "actor": "user_host",
        })
        .to_string()
        .as_bytes(),
    );
    let match_response = json!({
        "item": same_rev_item.item,
        "created": true,
        "seq": same_rev_item.seq,
        "deduplicated": false
    })
    .to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO session_work_item_mutations
             (session_id, idempotency_key, actor, operation, request_fingerprint, response_json, seq, created_at)
             VALUES (?1, 'k-legacy-match', 'user_host', 'upsert', ?2, ?3, ?4, '2026-12-01T00:00:00Z')",
            af_desk_db::rusqlite::params![sid, match_fp, match_response, same_rev_item.seq],
        )
        .map_err(DbError::from)
    })
    .expect("seed matching rev legacy receipt");

    let legacy_replay_match = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-legacy-match".to_string()),
                title: "Legacy match create".to_string(),
                expected_revision: Some(0),
                idempotency_key: Some("k-legacy-match".to_string()),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("legacy receipt replay at matching revision");
    assert!(legacy_replay_match.deduplicated);
    assert_eq!(legacy_replay_match.item.revision, 1);
    assert!(
        legacy_replay_match
            .protection
            .expect("matching revision fills protection")
            .human_protected
    );
}

#[test]
fn revision_cas_idempotency_archive_and_session_todos_separation() {
    let db = open_test_db();
    let sid = seed_session(&db);

    let missing_nonzero = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-cas".to_string()),
                title: "Bad create revision".to_string(),
                expected_revision: Some(2),
                actor: WorkItemActor::AgentMcp,
                ..Default::default()
            },
        )
        .expect_err("nonzero expectedRevision on missing row must fail");
    match missing_nonzero {
        DbError::Conflict { code, message } => {
            assert_eq!(code, ERR_WORK_ITEM_REVISION_CONFLICT);
            assert!(message.contains("current revision is 0"), "{message}");
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let first = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-cas".to_string()),
                title: "CAS create".to_string(),
                expected_revision: Some(0),
                idempotency_key: Some("k-create-1".to_string()),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("create with expectedRevision 0");
    assert!(first.created);
    assert!(!first.deduplicated);

    let mismatch = db
        .upsert_session_work_item(
            &sid,
            UpsertSessionWorkItemInput {
                id: Some("wi-cas".to_string()),
                title: "CAS create".to_string(),
                expected_revision: Some(0),
                idempotency_key: Some("k-create-1".to_string()),
                pinned: Some(true),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("different protection flag under same key must conflict");
    assert!(matches!(
        mismatch,
        DbError::Conflict { code, .. } if code == ERR_WORK_ITEM_IDEMPOTENCY_CONFLICT
    ));

    let (todos_count, plans_count, history_count): (i64, i64, i64) = db
        .with_conn(|conn| {
            let t = conn.query_row("SELECT COUNT(*) FROM session_todos", [], |r| r.get(0))?;
            let p = conn.query_row("SELECT COUNT(*) FROM session_todo_plans", [], |r| r.get(0))?;
            let h = conn.query_row("SELECT COUNT(*) FROM session_todo_history", [], |r| {
                r.get(0)
            })?;
            Ok((t, p, h))
        })
        .expect("count session_todos tables");
    assert_eq!((todos_count, plans_count, history_count), (0, 0, 0));

    db.set_session_archived(&sid, true).expect("archive");
    let archived_err = db
        .transition_session_work_item(
            &sid,
            "wi-cas",
            TransitionSessionWorkItemInput {
                pinned: Some(true),
                expected_revision: Some(1),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect_err("human edit on archived session must fail");
    assert!(matches!(
        archived_err,
        DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
    ));
}

#[test]
fn legacy_single_pk_rebuild_and_protection_backfill_run_atomically() {
    let db = open_test_db();
    let sid1 = seed_session(&db);
    let sid2 = seed_session(&db);

    db.with_conn(|conn| {
        conn.execute_batch(
            "DROP TABLE session_work_items;
             DELETE FROM session_work_item_history;
             CREATE TABLE session_work_items (
                 id TEXT PRIMARY KEY,
                 session_id TEXT NOT NULL,
                 project_id TEXT,
                 origin_turn_seq INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 verbatim_constraint TEXT,
                 status TEXT NOT NULL,
                 evidence_ref TEXT,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );",
        )?;
        conn.execute(
            "INSERT INTO session_work_items
             (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
             VALUES
             ('wi-legacy-human', ?1, NULL, 1, 'Legacy human', NULL, 'open', NULL, '2026-12-01T00:00:00Z', '2026-12-01T01:00:00Z'),
             ('wi-legacy-agent', ?1, NULL, 2, 'Legacy agent', NULL, 'open', NULL, '2026-12-01T00:00:00Z', '2026-12-01T02:00:00Z')",
            [&sid1],
        )?;
        conn.execute(
            "INSERT INTO session_work_item_history
             (session_id, work_item_id, revision, action, actor, from_status, to_status, title, assignee, depends_on_json, verbatim_constraint, evidence_ref, idempotency_key, created_at)
             VALUES
             (?1, 'wi-legacy-human', 1, 'created', 'user_host', NULL, 'open', 'Legacy human', NULL, '[]', NULL, NULL, NULL, '2026-12-01T00:30:00Z'),
             (?1, 'wi-legacy-agent', 1, 'created', 'agent_mcp', NULL, 'open', 'Legacy agent', NULL, '[]', NULL, NULL, NULL, '2026-12-01T00:40:00Z')",
            [&sid1],
        )?;
        ensure_work_items_schema(conn)
    })
    .expect("legacy single-PK rebuild and backfill");

    let p_human = protection_for(&db, &sid1, "wi-legacy-human");
    assert!(p_human.human_protected);
    assert!(!p_human.ai_edit_allowed);
    assert_eq!(p_human.last_editor, "human");

    let p_agent = protection_for(&db, &sid1, "wi-legacy-agent");
    assert!(!p_agent.human_protected);
    assert!(p_agent.ai_edit_allowed);
    assert_eq!(p_agent.last_editor, "agent");

    let dup_in_other_session = db
        .upsert_session_work_item(
            &sid2,
            UpsertSessionWorkItemInput {
                id: Some("wi-legacy-human".to_string()),
                title: "Same ID in session 2".to_string(),
                expected_revision: Some(0),
                actor: WorkItemActor::UserHost,
                ..Default::default()
            },
        )
        .expect("composite PK must allow same item ID in second session");
    assert!(dup_in_other_session.created);

    db.with_conn(|conn| {
        conn.execute_batch(
            "DROP TABLE session_work_items;
             CREATE TABLE session_work_items (
                 id TEXT PRIMARY KEY,
                 session_id TEXT NOT NULL,
                 project_id TEXT,
                 origin_turn_seq INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 verbatim_constraint TEXT,
                 status TEXT NOT NULL,
                 evidence_ref TEXT,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );
             DROP TABLE session_work_item_history;
             CREATE TABLE session_work_item_history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 session_id TEXT NOT NULL,
                 work_item_id TEXT NOT NULL,
                 revision INTEGER NOT NULL DEFAULT 1,
                 actor TEXT NOT NULL
             );",
        )?;
        conn.execute(
            "INSERT INTO session_work_items
             (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
             VALUES ('wi-rb', ?1, NULL, 1, 'Rollback check', NULL, 'open', NULL, '2026-12-01T00:00:00Z', '2026-12-01T01:00:00Z')",
            [&sid1],
        )?;
        conn.execute(
            "INSERT INTO session_work_item_history (session_id, work_item_id, revision, actor)
             VALUES (?1, 'wi-rb', 1, 'user_host')",
            [&sid1],
        )?;
        let failed = ensure_work_items_schema(conn)
            .expect_err("history missing created_at must fail during backfill SQL");
        assert!(
            failed.to_string().contains("created_at"),
            "expected failure inside WORK_ITEMS_PROTECTION_BACKFILL_SQL, got: {failed}"
        );
        assert!(
            conn.is_autocommit(),
            "outer transaction must be rolled back after failure"
        );
        conn.execute_batch("BEGIN IMMEDIATE; ROLLBACK;")?;

        let after_cols: Vec<(String, i64)> = conn
            .prepare("PRAGMA table_info(session_work_items)")?
            .query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, i64>(5)?)))?
            .collect::<Result<_, _>>()?;
        assert!(
            after_cols.iter().any(|(n, pk)| n == "id" && *pk == 1),
            "legacy single PK must be preserved after atomic rollback: {after_cols:?}"
        );
        assert!(
            !after_cols.iter().any(|(n, _)| n == "human_protected"),
            "protection columns must be rolled back on backfill failure: {after_cols:?}"
        );
        let savepoint_still_open = conn
            .execute_batch("RELEASE SAVEPOINT work_items_protection_migration;")
            .is_ok();
        assert!(
            !savepoint_still_open,
            "SavepointGuard Drop must release savepoint on error"
        );
        let count: i64 =
            conn.query_row("SELECT COUNT(*) FROM session_work_items", [], |r| r.get(0))?;
        assert_eq!(count, 1);
        Ok(())
    })
    .expect("verify atomic rollback");
}

#[test]
fn ensure_work_items_schema_leaves_connection_clean_after_lock_and_nested_failure() {
    let dir = std::env::temp_dir().join(format!("af-wi-tx-lock-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("desk.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    let sid = seed_session(&db);
    db.close().expect("close initial db");

    let conn1 = rusqlite::Connection::open(&db_path).expect("open conn1");
    conn1
        .busy_timeout(std::time::Duration::from_millis(0))
        .expect("zero busy timeout");
    let conn2 = rusqlite::Connection::open(&db_path).expect("open conn2");
    conn2
        .busy_timeout(std::time::Duration::from_millis(0))
        .expect("zero busy timeout");

    conn2
        .execute_batch("BEGIN IMMEDIATE;")
        .expect("conn2 holds write lock");
    conn2
        .execute(
            "INSERT INTO session_work_items
             (id, session_id, project_id, origin_turn_seq, title, verbatim_constraint, status, evidence_ref, created_at, updated_at)
             VALUES ('wi-lock', ?1, NULL, 1, 'Lock holder', NULL, 'open', NULL, '2026-12-01T00:00:00Z', '2026-12-01T01:00:00Z')",
            [&sid],
        )
        .expect("conn2 insert");
    let lock_err = ensure_work_items_schema(&conn1).expect_err("conn1 must fail while locked");
    assert!(
        lock_err.to_string().to_ascii_lowercase().contains("locked")
            || lock_err.to_string().to_ascii_lowercase().contains("busy"),
        "unexpected lock error: {lock_err}"
    );
    assert!(
        conn1.is_autocommit(),
        "conn1 must remain in autocommit after lock failure"
    );
    conn2.execute_batch("ROLLBACK;").expect("conn2 rollback");
    conn1
        .execute_batch("BEGIN IMMEDIATE; COMMIT;")
        .expect("conn1 must start a fresh transaction after lock release");

    conn1
        .execute_batch(
            "DROP TABLE session_work_items;
             CREATE TABLE session_work_items (
                 id TEXT PRIMARY KEY,
                 session_id TEXT NOT NULL,
                 project_id TEXT,
                 origin_turn_seq INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 verbatim_constraint TEXT,
                 status TEXT NOT NULL,
                 evidence_ref TEXT,
                 created_at TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );
             DROP TABLE session_work_item_history;
             CREATE TABLE session_work_item_history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 session_id TEXT NOT NULL,
                 work_item_id TEXT NOT NULL,
                 revision INTEGER NOT NULL DEFAULT 1,
                 actor TEXT NOT NULL
             );
             BEGIN IMMEDIATE;",
        )
        .expect("start outer tx on conn1");
    let nested_err =
        ensure_work_items_schema(&conn1).expect_err("nested schema failure must propagate");
    assert!(nested_err.to_string().contains("created_at"));
    assert!(
        !conn1.is_autocommit(),
        "nested savepoint failure must preserve outer transaction"
    );
    let savepoint_still_open = conn1
        .execute_batch("RELEASE SAVEPOINT work_items_protection_migration;")
        .is_ok();
    assert!(
        !savepoint_still_open,
        "nested savepoint must be released on error"
    );
    conn1
        .execute_batch("ROLLBACK;")
        .expect("outer transaction must roll back cleanly");
    assert!(conn1.is_autocommit());
    conn1
        .execute_batch("BEGIN IMMEDIATE; COMMIT;")
        .expect("fresh transaction after outer rollback");

    drop(conn1);
    drop(conn2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupted_done_report_columns_isolate_to_none_without_failing_list() {
    let db = open_test_db();
    let sid = seed_session(&db);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO session_work_items
             (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, done_report_evidence, done_report_at, revision, pinned, human_protected, last_editor, ai_edit_allowed, last_human_edit_at, created_at, updated_at)
             VALUES
             ('wi-valid', ?1, NULL, 1, 'Valid report', NULL, '[]', NULL, 'in_progress', NULL, 'cargo test ok', '2026-12-27T00:00:00Z', 1, 0, 0, 'agent', 1, NULL, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z'),
             ('wi-blob', ?1, NULL, 2, 'Blob evidence', NULL, '[]', NULL, 'in_progress', NULL, X'000102', '2026-12-27T00:00:00Z', 1, 0, 0, 'agent', 1, NULL, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z'),
             ('wi-bad-utf8', ?1, NULL, 3, 'Invalid utf8', NULL, '[]', NULL, 'in_progress', NULL, CAST(X'FFFE' AS TEXT), '2026-12-27T00:00:00Z', 1, 0, 0, 'agent', 1, NULL, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z'),
             ('wi-blob-at', ?1, NULL, 4, 'Blob timestamp', NULL, '[]', NULL, 'in_progress', NULL, 'proof', X'01020304', 1, 0, 0, 'agent', 1, NULL, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z'),
             ('wi-null-at', ?1, NULL, 5, 'Null timestamp', NULL, '[]', NULL, 'in_progress', NULL, 'proof', NULL, 1, 0, 0, 'agent', 1, NULL, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
            [&sid],
        )
        .map_err(DbError::from)?;
        Ok(())
    })
    .expect("seed corrupted done_report rows");

    let items = db
        .list_session_work_items(&sid)
        .expect("list survives corrupted columns");
    assert_eq!(items.len(), 5);
    let by_id = |id: &str| {
        items
            .iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    assert_eq!(
        by_id("wi-valid")
            .done_report
            .as_ref()
            .map(|r| (r.evidence.as_str(), r.reported_at.as_str())),
        Some(("cargo test ok", "2026-12-27T00:00:00Z"))
    );
    for id in ["wi-blob", "wi-bad-utf8", "wi-blob-at", "wi-null-at"] {
        assert_eq!(by_id(id).done_report, None, "expected None for {id}");
    }
}
