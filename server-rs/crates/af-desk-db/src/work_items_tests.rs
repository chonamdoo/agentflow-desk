use serde_json::json;
use std::path::PathBuf;

use crate::work_items::{
    ERR_EVIDENCE_REQUIRED_FOR_COMPLETION, TransitionSessionWorkItemInput,
    UpsertSessionWorkItemInput, WORK_ITEM_STATUS_BLOCKED, WORK_ITEM_STATUS_DROPPED_BY_USER,
    WORK_ITEM_STATUS_IN_PROGRESS, WORK_ITEM_STATUS_OPEN, WORK_ITEM_STATUS_VERIFIED_DONE,
    WORK_ITEM_USER_CONFIRMED_EVIDENCE,
};
use crate::{DbError, DeskDb};

fn migrations_dir() -> PathBuf {
    crate::test_support::migrations_dir()
}

fn open_test_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db")
}

#[test]
fn self_reported_verified_done_without_evidence_is_rejected_by_rust_and_sqlite() {
    let db = open_test_db();
    let (session, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "cwd": "/tmp"
            }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create session");

    let create_err = db
        .upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-fake".to_string()),
                title: "Claim done without proof".to_string(),
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: None,
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect_err("must reject verified_done without evidence");
    assert!(matches!(
        create_err,
        DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
    ));

    let created = db
        .upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-real".to_string()),
                title: "Run unit tests".to_string(),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("create open item");

    let transition_err = db
        .transition_session_work_item(
            &session.id,
            &created.item.id,
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some(Some("   ".to_string())),
                expected_revision: Some(1),
                ..Default::default()
            },
        )
        .expect_err("must reject whitespace-only evidence");
    assert!(matches!(
        transition_err,
        DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
    ));

    let raw_sql_err = db.with_conn(|conn| {
        conn.execute(
            "UPDATE session_work_items SET status = 'verified_done', evidence_ref = NULL WHERE id = ?1",
            [&created.item.id],
        )
        .map_err(DbError::from)
    });
    assert!(
        raw_sql_err.is_err(),
        "SQLite CHECK constraint must reject verified_done without evidence_ref"
    );

    let (done, _) = db
        .transition_session_work_item(
            &session.id,
            &created.item.id,
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some(Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE.to_string())),
                expected_revision: Some(1),
                ..Default::default()
            },
        )
        .expect("allow verified_done with evidence");
    assert_eq!(done.status, WORK_ITEM_STATUS_VERIFIED_DONE);
    assert_eq!(
        done.evidence_ref.as_deref(),
        Some(WORK_ITEM_USER_CONFIRMED_EVIDENCE)
    );
    assert!(!done.is_open_for_reinjection());

    let open_after = db
        .list_open_session_work_items(&session.id)
        .expect("list open");
    assert!(open_after.is_empty());

    let (dropped, _) = db
        .transition_session_work_item(
            &session.id,
            &created.item.id,
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
                expected_revision: Some(2),
                ..Default::default()
            },
        )
        .expect("allow dropped_by_user without new evidence");
    assert_eq!(dropped.status, WORK_ITEM_STATUS_DROPPED_BY_USER);
    assert_eq!(dropped.evidence_ref, None);
}

#[test]
fn non_terminal_status_clears_evidence_and_blocks_stale_or_preseeded_verified_done_bypass() {
    let db = open_test_db();
    let (session, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "cwd": "/tmp"
            }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create session");

    let seeded = db
        .upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-preseed".to_string()),
                title: "Preseeded open item".to_string(),
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                evidence_ref: Some("pending".to_string()),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("create open item with preseeded evidence");
    assert_eq!(seeded.item.evidence_ref, None);

    let bypass_err = db
        .transition_session_work_item(
            &session.id,
            "wi-preseed",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: None,
                expected_revision: Some(1),
                ..Default::default()
            },
        )
        .expect_err("must reject verified_done without fresh evidence");
    assert!(matches!(
        bypass_err,
        DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
    ));

    let upsert_bypass_err = db
        .upsert_session_work_item(
            &session.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-preseed".to_string()),
                title: "Preseeded open item".to_string(),
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: None,
                expected_revision: Some(1),
                ..Default::default()
            },
        )
        .expect_err("must reject upsert to verified_done without fresh evidence");
    assert!(matches!(
        upsert_bypass_err,
        DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
    ));

    let (done, _) = db
        .transition_session_work_item(
            &session.id,
            "wi-preseed",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some(Some("cargo test PASS".to_string())),
                expected_revision: Some(1),
                ..Default::default()
            },
        )
        .expect("verify with fresh evidence");
    assert_eq!(done.evidence_ref.as_deref(), Some("cargo test PASS"));

    let (reopened, _) = db
        .transition_session_work_item(
            &session.id,
            "wi-preseed",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_OPEN.to_string()),
                expected_revision: Some(2),
                ..Default::default()
            },
        )
        .expect("user reopens verified item");
    assert_eq!(reopened.status, WORK_ITEM_STATUS_OPEN);
    assert_eq!(reopened.evidence_ref, None);

    let reverify_err = db
        .transition_session_work_item(
            &session.id,
            "wi-preseed",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: None,
                expected_revision: Some(3),
                ..Default::default()
            },
        )
        .expect_err("reopened item must require fresh evidence to re-verify");
    assert!(matches!(
        reverify_err,
        DbError::InvalidInput { code, .. } if code == ERR_EVIDENCE_REQUIRED_FOR_COMPLETION
    ));
}

#[test]
fn composite_pk_isolates_same_id_across_sessions_and_enforces_limits() {
    use crate::work_items::{
        ERR_WORK_ITEM_CONSTRAINT_TOO_LONG, ERR_WORK_ITEM_LIMIT_EXCEEDED, MAX_WORK_ITEMS_PER_SESSION,
    };

    let db = open_test_db();
    let (sess_a, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create sess a");
    let (sess_b, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create sess b");

    let a_out = db
        .upsert_session_work_item(
            &sess_a.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-1".to_string()),
                title: "Session A item".to_string(),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("insert wi-1 in sess a");
    let b_out = db
        .upsert_session_work_item(
            &sess_b.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-1".to_string()),
                title: "Session B item".to_string(),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("insert wi-1 in sess b without cross-session conflict");
    assert!(a_out.created && b_out.created);
    assert_eq!(a_out.item.title, "Session A item");
    assert_eq!(b_out.item.title, "Session B item");

    let too_long_err = db
        .upsert_session_work_item(
            &sess_a.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-long".to_string()),
                title: "Long constraint".to_string(),
                verbatim_constraint: Some("x".repeat(2_001)),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect_err("must reject verbatim_constraint exceeding max chars");
    assert!(matches!(
        too_long_err,
        DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_CONSTRAINT_TOO_LONG
    ));

    for idx in 1..MAX_WORK_ITEMS_PER_SESSION {
        db.upsert_session_work_item(
            &sess_a.id,
            UpsertSessionWorkItemInput {
                id: Some(format!("wi-cap-{idx}")),
                title: format!("Item {idx}"),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("insert within cap");
    }
    let cap_err = db
        .upsert_session_work_item(
            &sess_a.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-cap-overflow".to_string()),
                title: "Overflow item".to_string(),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect_err("must enforce per-session cap");
    assert!(matches!(
        cap_err,
        DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_LIMIT_EXCEEDED
    ));
}

#[test]
fn archived_session_and_archived_project_reject_writes_while_preserving_reads() {
    use crate::work_items::ERR_SESSION_ARCHIVED;

    let db = open_test_db();
    let (sess_direct, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create direct session");
    db.upsert_session_work_item(
        &sess_direct.id,
        UpsertSessionWorkItemInput {
            id: Some("wi-arch-1".to_string()),
            title: "Before archive".to_string(),
            expected_revision: Some(0),
            ..Default::default()
        },
    )
    .expect("insert before archive");
    db.set_session_archived(&sess_direct.id, true)
        .expect("archive session");

    let archived_items = db
        .list_session_work_items(&sess_direct.id)
        .expect("reads on archived session must remain allowed");
    assert_eq!(archived_items.len(), 1);

    let upsert_err = db
        .upsert_session_work_item(
            &sess_direct.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-arch-2".to_string()),
                title: "Blocked insert".to_string(),
                ..Default::default()
            },
        )
        .expect_err("upsert on archived session must fail");
    assert!(matches!(
        upsert_err,
        DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
    ));

    let trans_err = db
        .transition_session_work_item(
            &sess_direct.id,
            "wi-arch-1",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_IN_PROGRESS.to_string()),
                ..Default::default()
            },
        )
        .expect_err("transition on archived session must fail");
    assert!(matches!(
        trans_err,
        DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
    ));

    let (project, _) = db
        .create_project(&json!({
            "name": "Archived Project",
            "path": "/tmp/af-archived-proj-work-items"
        }))
        .expect("create project");
    let (sess_proj, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "cwd": "/tmp/af-archived-proj-work-items",
                "projectId": project.id
            }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create project session");
    db.upsert_session_work_item(
        &sess_proj.id,
        UpsertSessionWorkItemInput {
            id: Some("wi-proj-1".to_string()),
            title: "Before project archive".to_string(),
            expected_revision: Some(0),
            ..Default::default()
        },
    )
    .expect("insert before project archive");
    db.archive_project(&project.id).expect("archive project");

    let proj_read = db
        .list_session_work_items(&sess_proj.id)
        .expect("reads on archived project session must remain allowed");
    assert_eq!(proj_read.len(), 1);

    let proj_upsert_err = db
        .upsert_session_work_item(
            &sess_proj.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-proj-2".to_string()),
                title: "Blocked project insert".to_string(),
                ..Default::default()
            },
        )
        .expect_err("upsert on archived project session must fail");
    assert!(matches!(
        proj_upsert_err,
        DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
    ));

    let proj_trans_err = db
        .transition_session_work_item(
            &sess_proj.id,
            "wi-proj-1",
            TransitionSessionWorkItemInput {
                status: Some(WORK_ITEM_STATUS_BLOCKED.to_string()),
                ..Default::default()
            },
        )
        .expect_err("transition on archived project session must fail");
    assert!(matches!(
        proj_trans_err,
        DbError::Conflict { code, .. } if code == ERR_SESSION_ARCHIVED
    ));
}

#[test]
fn batch_upsert_commits_atomically_and_rolls_back_all_on_single_failure() {
    use crate::work_items::{
        ERR_MCP_USER_ONLY_STATUS, ERR_WORK_ITEM_LIMIT_EXCEEDED, ERR_WORK_ITEMS_BATCH_EMPTY,
        MAX_WORK_ITEMS_PER_SESSION, WorkItemActor,
    };

    let db = open_test_db();
    let (session, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create session");

    let empty_err = db
        .upsert_session_work_items_batch(&session.id, Vec::new())
        .expect_err("empty batch must fail");
    assert!(matches!(
        empty_err,
        DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEMS_BATCH_EMPTY
    ));

    let head_before_bad = db.head_seq().expect("head seq");
    let bad_batch = vec![
        UpsertSessionWorkItemInput {
            id: Some("wi-b1".to_string()),
            title: "Valid item 1".to_string(),
            expected_revision: Some(0),
            actor: WorkItemActor::AgentMcp,
            ..Default::default()
        },
        UpsertSessionWorkItemInput {
            id: Some("wi-b2".to_string()),
            title: "Valid item 2".to_string(),
            expected_revision: Some(0),
            actor: WorkItemActor::AgentMcp,
            ..Default::default()
        },
        UpsertSessionWorkItemInput {
            id: Some("wi-b3".to_string()),
            title: "Forbidden dropped status".to_string(),
            status: Some(WORK_ITEM_STATUS_DROPPED_BY_USER.to_string()),
            expected_revision: Some(0),
            actor: WorkItemActor::AgentMcp,
            ..Default::default()
        },
    ];
    let bad_err = db
        .upsert_session_work_items_batch(&session.id, bad_batch)
        .expect_err("agent dropped_by_user inside batch must fail");
    assert!(matches!(
        bad_err,
        DbError::Forbidden { code, .. } if code == ERR_MCP_USER_ONLY_STATUS
    ));
    assert!(
        db.list_session_work_items(&session.id)
            .expect("list after rollback")
            .is_empty()
    );
    assert_eq!(db.head_seq().expect("head seq unchanged"), head_before_bad);

    let five_items: Vec<UpsertSessionWorkItemInput> = (1..=5)
        .map(|idx| UpsertSessionWorkItemInput {
            id: Some(format!("wi-atomic-{idx}")),
            origin_turn_seq: Some(idx),
            title: format!("Atomic batch task {idx}"),
            verbatim_constraint: Some(format!("Constraint {idx}")),
            expected_revision: Some(0),
            actor: WorkItemActor::AgentMcp,
            ..Default::default()
        })
        .collect();
    let outcomes = db
        .upsert_session_work_items_batch(&session.id, five_items)
        .expect("5-item atomic batch succeeds");
    assert_eq!(outcomes.len(), 5);
    assert!(outcomes.iter().all(|o| o.created));
    assert_eq!(
        db.list_session_work_items(&session.id)
            .expect("list 5")
            .len(),
        5
    );

    let over_cap: Vec<UpsertSessionWorkItemInput> = (1..=MAX_WORK_ITEMS_PER_SESSION)
        .map(|idx| UpsertSessionWorkItemInput {
            id: Some(format!("wi-cap-{idx}")),
            title: format!("Cap task {idx}"),
            expected_revision: Some(0),
            actor: WorkItemActor::AgentMcp,
            ..Default::default()
        })
        .collect();
    let cap_err = db
        .upsert_session_work_items_batch(&session.id, over_cap)
        .expect_err("crossing 200 cap mid-batch must roll back entire batch");
    assert!(matches!(
        cap_err,
        DbError::InvalidInput { code, .. } if code == ERR_WORK_ITEM_LIMIT_EXCEEDED
    ));
    assert_eq!(
        db.list_session_work_items(&session.id)
            .expect("still exactly 5 after cap rollback")
            .len(),
        5
    );
}

#[test]
fn verify_mcp_token_enforces_session_project_match() {
    let db = open_test_db();
    let (proj_a, _) = db
        .create_project(&json!({ "name": "MCP Proj A", "path": "/tmp/mcp-proj-a" }))
        .expect("proj a");
    let (proj_b, _) = db
        .create_project(&json!({ "name": "MCP Proj B", "path": "/tmp/mcp-proj-b" }))
        .expect("proj b");
    let pid_a = proj_a.id;
    let pid_b = proj_b.id;
    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": pid_a,
                "cwd": "/tmp/mcp-proj-a",
                "provider": "claude",
            }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let sid = sess.id;
    db.issue_mcp_token("tok-match", "session_work_items", &sid, Some(&pid_a))
        .expect("issue matching token");
    db.issue_mcp_token("tok-mismatch", "session_work_items", &sid, Some(&pid_b))
        .expect("issue mismatched token");
    assert_eq!(
        db.verify_mcp_token("tok-match").expect("verify match"),
        Some(("session_work_items".to_string(), sid))
    );
    assert_eq!(
        db.verify_mcp_token("tok-mismatch")
            .expect("verify mismatch"),
        None
    );
}

#[test]
fn legacy_single_pk_work_items_table_preserves_assignee_dependencies_and_revision() {
    let db = open_test_db();
    let (sess_a, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create sess a");
    let (sess_b, _) = db
        .create_session(
            &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create sess b");

    db.with_conn(|conn| {
        conn.execute_batch(
            "DROP TABLE session_work_items;
             CREATE TABLE session_work_items (
                 id TEXT PRIMARY KEY,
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
                 CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
                 CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0))
             );",
        )?;
        conn.execute(
            "INSERT INTO session_work_items
             (id, session_id, project_id, origin_turn_seq, title, assignee, depends_on_json, verbatim_constraint, status, evidence_ref, revision, created_at, updated_at)
             VALUES ('wi-1', ?1, NULL, 1, 'Legacy A', 'agent-7', '[\"wi-0\",\"wi-9\"]', 'Keep me', 'in_progress', NULL, 5, '2026-12-04T00:00:00Z', '2026-12-04T00:00:00Z')",
            [&sess_a.id],
        )?;
        crate::work_items::ensure_work_items_schema(conn)?;
        crate::work_items::ensure_work_items_schema(conn)
    })
    .expect("migrate legacy table with populated columns");

    let a_items = db.list_session_work_items(&sess_a.id).expect("list a");
    assert_eq!(a_items.len(), 1);
    assert_eq!(a_items[0].assignee.as_deref(), Some("agent-7"));
    assert_eq!(
        a_items[0].depends_on,
        vec!["wi-0".to_string(), "wi-9".to_string()]
    );
    assert_eq!(a_items[0].revision, 5);
    assert_eq!(a_items[0].status, "in_progress");

    let b_out = db
        .upsert_session_work_item(
            &sess_b.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-1".to_string()),
                title: "New B".to_string(),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("insert same id in sess b after migration");
    assert!(b_out.created);
}

#[test]
fn revoke_all_session_work_items_tokens_deletes_only_session_work_items_role() {
    let db = open_test_db();
    db.issue_mcp_token("wi-tok-1", "session_work_items", "sess-1", None)
        .expect("issue wi 1");
    db.issue_mcp_token("wi-tok-2", "session_work_items", "sess-2", None)
        .expect("issue wi 2");
    db.issue_mcp_token("other-tok-1", "session", "sess-1", None)
        .expect("issue other");
    let deleted = db
        .revoke_all_session_work_items_tokens()
        .expect("revoke all session_work_items");
    assert_eq!(deleted, 2);
    assert_eq!(db.verify_mcp_token("wi-tok-1").expect("verify wi 1"), None);
    assert_eq!(db.verify_mcp_token("wi-tok-2").expect("verify wi 2"), None);
    assert_eq!(
        db.verify_mcp_token("other-tok-1").expect("verify other"),
        Some(("session".to_string(), "sess-1".to_string()))
    );
    assert_eq!(
        db.revoke_all_session_work_items_tokens()
            .expect("revoke idempotent"),
        0
    );
}
