use crate::migrate::DeskDb;
use crate::session_lifecycle::*;
use af_desk_db_core::DbError;
use serde_json::json;
use std::path::PathBuf;

fn migrations_dir() -> PathBuf {
    crate::test_support::migrations_dir()
}

#[test]
fn fallback_and_project_issue_url_use_rfc2606_and_validate_owner_repo() {
    assert_eq!(
        fallback_issue_url(Some("proj-1"), 42),
        "https://issue.invalid/proj-1/issues/42"
    );
    assert_eq!(
        fallback_issue_url(Some(".."), 42),
        "https://issue.invalid/project/issues/42"
    );
    assert_eq!(
        fallback_issue_url(Some("a/b"), 42),
        "https://issue.invalid/project/issues/42"
    );

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, github, created_at, updated_at)
             VALUES ('p-good', 'local', 'Good', 'good', '/tmp/good', '{\"owner\":\"acme-org\",\"repo\":\"desk.app\"}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, github, created_at, updated_at)
             VALUES ('p-bad-slash', 'local', 'Bad1', 'bad1', '/tmp/bad1', '{\"owner\":\"evil/org\",\"repo\":\"repo\"}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, github, created_at, updated_at)
             VALUES ('p-bad-dotdot', 'local', 'Bad2', 'bad2', '/tmp/bad2', '{\"owner\":\"..\",\"repo\":\"repo?x=1\"}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;

        assert_eq!(
            resolve_project_issue_url(conn, Some("p-good"), 9).as_deref(),
            Some("https://github.com/acme-org/desk.app/issues/9")
        );
        assert_eq!(resolve_project_issue_url(conn, Some("p-bad-slash"), 9), None);
        assert_eq!(resolve_project_issue_url(conn, Some("p-bad-dotdot"), 9), None);
        Ok(())
    })
    .expect("url resolution check");
}

#[test]
fn find_active_session_by_id_and_work_key_isolates_null_project_id() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p-alpha', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-proj', 'p-alpha', 'agent', '{\"kind\":\"user\"}', 'Fix #7', 'Fix #7', 'issue:7', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/alpha', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-null', NULL, 'agent', '{\"kind\":\"user\"}', 'Fix #7', 'Fix #7', 'issue:7', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;

        assert!(
            find_active_session_by_id_and_work_key(conn, "s-proj", None, "issue:7")?
                .is_none()
        );
        assert!(
            find_active_session_by_id_and_work_key(conn, "s-proj", Some("p-alpha"), "issue:7")?
                .is_some()
        );
        assert!(
            find_active_session_by_id_and_work_key(conn, "s-null", None, "issue:7")?
                .is_some()
        );
        assert!(
            find_active_session_by_id_and_work_key(conn, "s-null", Some("p-alpha"), "issue:7")?
                .is_none()
        );
        Ok(())
    })
    .expect("project isolation check");
}

#[test]
fn apply_runner_session_lifecycle_event_rejects_legacy_role_before_writes_without_poisoning_db() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p-lc', 'local', 'LC', 'lc', '/tmp/lc', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-legacy-run', 'p-lc', 'coder', '{\"kind\":\"user\"}', 'Legacy', 'Legacy', 'legacy:1', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/lc', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES ('s-legacy-run', 't-legacy-run', 'main', 'running', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-normal-run', 'p-lc', 'agent', '{\"kind\":\"user\"}', 'Normal', 'Normal', 'normal:1', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/lc', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES ('s-normal-run', 't-normal-run', 'main', 'running', '2026-12-01T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed lifecycle sessions");

    for event_kind in ["turn.completed", "session.idle"] {
        let err = db
            .apply_runner_session_lifecycle_event(
                event_kind,
                &json!({ "sessionId": "s-legacy-run", "turnId": "t-legacy-run" }),
            )
            .expect_err("legacy role must be rejected before writes");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_session_role",
                    ..
                }
            ),
            "unexpected error for {event_kind}: {err:?}"
        );
    }

    db.with_conn(|conn| {
        let s_status: String = conn.query_row(
            "SELECT status FROM sessions WHERE id = 's-legacy-run'",
            [],
            |r| r.get(0),
        )?;
        let t_status: String = conn.query_row(
            "SELECT status FROM turns WHERE id = 't-legacy-run'",
            [],
            |r| r.get(0),
        )?;
        let ev_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM events WHERE session_id = 's-legacy-run'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(s_status, "running");
        assert_eq!(t_status, "running");
        assert_eq!(ev_count, 0);
        Ok(())
    })
    .expect("verify zero mutation and healthy db mutex");

    let (normal, seq) = db
        .apply_runner_session_lifecycle_event(
            "turn.completed",
            &json!({ "sessionId": "s-normal-run", "turnId": "t-normal-run" }),
        )
        .expect("normal session lifecycle must succeed after legacy rejection")
        .expect("normal session lifecycle recorded");
    assert_eq!(normal.id, "s-normal-run");
    assert_eq!(normal.status, "idle");
    assert!(seq > 0);
}

#[test]
fn triage_lifecycle_rejects_legacy_role_work_key_before_writes_without_poisoning_db() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p-triage', 'local', 'Triage', 'triage', '/tmp/triage', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-legacy-issue', 'p-triage', 'coder', '{\"kind\":\"user\"}', 'Fix #88', 'Fix #88', 'issue:88', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/triage', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, issue, attempts, created_at, updated_at, resolved_at, resolution)
             VALUES ('triage:p-triage:88', 'triage', 'open', 'normal', 'automation', 'Should I take this on? #88', 'Check legacy', 'p-triage', '{\"number\":88,\"title\":\"Legacy issue\"}', 1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', NULL, NULL)",
            [],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-normal-issue', 'p-triage', 'agent', '{\"kind\":\"user\"}', 'Fix #89', 'Fix #89', 'issue:89', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/triage', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, issue, attempts, created_at, updated_at, resolved_at, resolution)
             VALUES ('triage:p-triage:89', 'triage', 'open', 'normal', 'automation', 'Should I take this on? #89', 'Check normal', 'p-triage', '{\"number\":89,\"title\":\"Normal issue\"}', 1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', NULL, NULL)",
            [],
        )?;
        Ok(())
    })
    .expect("seed triage lifecycle fixtures");

    let report_err = db
        .report_triage_ready(
            "p-triage",
            88,
            "Legacy issue",
            &json!({ "summary": "dup" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect_err("report_triage_ready must reject legacy-role active work_key");
    assert!(matches!(
        report_err,
        DbError::InvalidInput {
            code: "invalid_session_role",
            ..
        }
    ));

    let accept_conflict_err = db
        .accept_triage_inbox_item(
            "triage:p-triage:88",
            &json!({}),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect_err("accept_triage_inbox_item conflict branch must reject legacy-role work_key");
    assert!(matches!(
        accept_conflict_err,
        DbError::InvalidInput {
            code: "invalid_session_role",
            ..
        }
    ));

    let accept_join_by_id_err = db
        .accept_triage_inbox_item(
            "triage:p-triage:88",
            &json!({ "conflict": { "action": "join", "sessionId": "s-legacy-issue" } }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect_err("accept_triage_inbox_item join by id must reject legacy-role work_key");
    assert!(matches!(
        accept_join_by_id_err,
        DbError::InvalidInput {
            code: "invalid_session_role",
            ..
        }
    ));

    let accept_join_by_key_err = db
        .accept_triage_inbox_item(
            "triage:p-triage:88",
            &json!({ "conflict": { "action": "join" } }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect_err("accept_triage_inbox_item join by work_key must reject legacy-role work_key");
    assert!(matches!(
        accept_join_by_key_err,
        DbError::InvalidInput {
            code: "invalid_session_role",
            ..
        }
    ));

    db.with_conn(|conn| {
        let (status, resolved_at, resolution): (String, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT status, resolved_at, resolution FROM inbox_items WHERE id = 'triage:p-triage:88'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        let ev_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM events",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(status, "open");
        assert!(resolved_at.is_none());
        assert!(resolution.is_none());
        assert_eq!(ev_count, 0);
        Ok(())
    })
    .expect("verify zero partial writes and healthy db mutex");

    let (conflict_res, seq_conflict) = db
        .accept_triage_inbox_item(
            "triage:p-triage:89",
            &json!({}),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("normal triage conflict accept must succeed after legacy rejection");
    assert_eq!(conflict_res["start"]["status"], "conflict");
    assert_eq!(conflict_res["start"]["existing"]["id"], "s-normal-issue");
    assert_eq!(conflict_res["start"]["existing"]["role"], "agent");
    assert!(seq_conflict > 0);

    let (join_res, seq_join) = db
        .accept_triage_inbox_item(
            "triage:p-triage:89",
            &json!({ "conflict": { "action": "join", "sessionId": "s-normal-issue" } }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("normal triage join must succeed after legacy rejection");
    assert_eq!(join_res["start"]["status"], "joined");
    assert_eq!(join_res["start"]["session"]["id"], "s-normal-issue");
    assert_eq!(join_res["start"]["session"]["role"], "agent");
    assert!(seq_join > seq_conflict);

    let (report_ok, seq_report) = db
        .report_triage_ready(
            "p-triage",
            89,
            "Normal issue",
            &json!({ "summary": "dup" }),
            crate::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("normal report_triage_ready must succeed after legacy rejection");
    assert_eq!(report_ok["status"], "already_running");
    assert_eq!(report_ok["existing"]["id"], "s-normal-issue");
    assert_eq!(report_ok["existing"]["role"], "agent");
    assert!(seq_report > seq_join);
}
