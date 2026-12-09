use std::collections::BTreeSet;

use af_desk_db::project_brief_read::{ProjectQaReadAccess, resolve_bot_project_readable_ids};
use af_desk_db::qa_summary_read::{
    ScopedQaQueryStats, parse_project_scope, resolve_bot_capability_readable_project_ids,
};
use af_desk_db::{DbError, DeskDb};
use af_skill_bundle::qa_summary::{QaAttemptState, QaOverallVerdict, QaPlatform, QaVerdict};
use rusqlite::params;
use serde_json::json;

fn open_db() -> DeskDb {
    DeskDb::open_in_memory(None).expect("open in-memory db")
}

fn seed_projects_and_bot(db: &DeskDb) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) \
             VALUES ('proj-p1', 'proj-p1', 'Project One', '/tmp/proj-p1', 'app', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) \
             VALUES ('proj-p2', 'proj-p2', 'Project Two', '/tmp/proj-p2', 'app', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at, archived_at) \
             VALUES ('proj-archived', 'proj-archived', 'Archived Project', '/tmp/proj-arch', 'app', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '2026-12-02T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed projects");

    db.create_bot(&json!({
        "botId": "bot-pm",
        "slug": "bot-pm",
        "displayName": "PM Bot",
        "kind": "specialist",
        "role": "pm",
        "autonomyLevel": 2
    }))
    .expect("create bot");
}

struct InboxSeed<'a> {
    id: &'a str,
    project_id: &'a str,
    status: &'a str,
    priority: &'a str,
    notify: &'a str,
    title: &'a str,
    request_id: Option<&'a str>,
    session_id: Option<&'a str>,
    updated_at: &'a str,
}

fn seed_inbox_item(db: &DeskDb, item: InboxSeed<'_>) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items ( \
                id, kind, status, priority, notify, title, body, project_id, session_id, \
                request_id, attempts, created_at, updated_at \
             ) VALUES (?1, 'qa_review', ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, 1, ?9, ?9)",
            params![
                item.id,
                item.status,
                item.priority,
                item.notify,
                item.title,
                item.project_id,
                item.session_id,
                item.request_id,
                item.updated_at
            ],
        )?;
        Ok(())
    })
    .expect("seed inbox item");
}

#[test]
fn fixed_fixture_android_pass_ios_cancelled_never_passes_all_required() {
    let db = open_db();
    seed_projects_and_bot(&db);

    db.upsert_bot_capability("bot-pm", "project.read", &json!({ "projectId": "proj-p1" }))
        .expect("grant project.read");
    db.upsert_bot_capability("bot-pm", "qa.read", &json!({ "projectId": "proj-p1" }))
        .expect("grant qa.read");

    let empty_outcome = db
        .get_scoped_latest_project_qa_brief("bot-pm", "proj-p1")
        .expect("empty qa outcome");
    assert_eq!(empty_outcome.access, ProjectQaReadAccess::Allowed);
    assert!(empty_outcome.brief.is_none());
    assert_eq!(empty_outcome.stats, ScopedQaQueryStats::default());

    db.create_qa_request(&json!({
        "requestId": "req-older",
        "projectId": "proj-p1",
        "commitSha": "aaaaaaa",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("create older req");
    db.approve_qa_request("req-older", "owner", None)
        .expect("approve older");
    db.update_qa_attempt_state("req-older", "android", 1, "reported", Some("PASS"))
        .expect("pass older");

    db.create_qa_request(&json!({
        "requestId": "req-latest",
        "projectId": "proj-p1",
        "commitSha": "bbbbbbb",
        "suiteId": "release-gate",
        "suiteVersion": "2",
        "requiredPlatforms": ["android", "ios"]
    }))
    .expect("create latest req");
    db.approve_qa_request("req-latest", "owner", None)
        .expect("approve latest");

    let android_sha = "1".repeat(64);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_requests SET created_at = '2026-12-01T00:00:00Z' WHERE request_id = 'req-older'",
            [],
        )?;
        conn.execute(
            "UPDATE qa_requests SET created_at = '2026-12-02T12:00:00Z', updated_at = '2026-12-02T12:05:00Z' \
             WHERE request_id = 'req-latest'",
            [],
        )?;
        conn.execute(
            "UPDATE qa_attempts SET state = 'reported', verdict = 'PASS', result_sha256 = ?1 \
             WHERE request_id = 'req-latest' AND platform = 'android' AND attempt = 1",
            [&android_sha],
        )?;
        conn.execute(
            "UPDATE qa_attempts SET state = 'cancelled', verdict = NULL, result_sha256 = NULL \
             WHERE request_id = 'req-latest' AND platform = 'ios' AND attempt = 1",
            [],
        )?;
        Ok(())
    })
    .expect("configure fixed fixture attempts");

    let outcome = db
        .get_scoped_latest_project_qa_brief("bot-pm", "proj-p1")
        .expect("latest qa brief");
    assert_eq!(outcome.access, ProjectQaReadAccess::Allowed);
    assert_eq!(
        outcome.stats,
        ScopedQaQueryStats {
            attempts_queries: 1,
            artifacts_queries: 0,
        }
    );

    let brief = outcome.brief.expect("latest brief present");
    assert_eq!(brief.summary.request_id, "req-latest");
    assert_eq!(brief.updated_at.as_deref(), Some("2026-12-02T12:05:00Z"));
    assert!(!brief.qa_all_required_pass);
    assert!(!brief.summary.is_af_run_done);
    assert_eq!(brief.summary.overall.verdict, QaOverallVerdict::Queued);
    assert_eq!(
        brief.summary.overall.undetermined_platforms,
        vec![QaPlatform::Ios]
    );

    let android = brief
        .summary
        .platforms
        .iter()
        .find(|p| p.platform == QaPlatform::Android)
        .expect("android platform");
    assert_eq!(android.state, QaAttemptState::Reported);
    assert_eq!(android.verdict, Some(QaVerdict::Pass));
    assert_eq!(
        android.evidence.result_sha256.as_deref(),
        Some(android_sha.as_str())
    );

    let ios = brief
        .summary
        .platforms
        .iter()
        .find(|p| p.platform == QaPlatform::Ios)
        .expect("ios platform");
    assert_eq!(ios.state, QaAttemptState::Cancelled);
    assert_eq!(ios.verdict, None);

    let ios_sha = "2".repeat(64);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_attempts SET state = 'reported', verdict = 'PASS', result_sha256 = ?1 \
             WHERE request_id = 'req-latest' AND platform = 'ios' AND attempt = 1",
            [&ios_sha],
        )?;
        Ok(())
    })
    .expect("pass ios");

    let all_pass = db
        .get_scoped_latest_project_qa_brief("bot-pm", "proj-p1")
        .expect("all pass outcome");
    let all_pass_brief = all_pass.brief.expect("all pass brief");
    assert!(all_pass_brief.qa_all_required_pass);
    assert_eq!(
        all_pass_brief.summary.overall.verdict,
        QaOverallVerdict::Pass
    );
    assert!(!all_pass_brief.summary.is_af_run_done);
}

#[test]
fn cross_project_p2_denied_for_project_and_inbox_reads() {
    let db = open_db();
    seed_projects_and_bot(&db);

    db.upsert_bot_capability("bot-pm", "project.read", &json!({ "projectId": "proj-p1" }))
        .expect("grant project.read on p1 only");

    seed_inbox_item(
        &db,
        InboxSeed {
            id: "inb-p1-open-old",
            project_id: "proj-p1",
            status: "open",
            priority: "normal",
            notify: "info",
            title: "Older open item",
            request_id: Some("req-1"),
            session_id: Some("sess-1"),
            updated_at: "2026-12-01T10:00:00Z",
        },
    );
    seed_inbox_item(
        &db,
        InboxSeed {
            id: "inb-p1-open-new",
            project_id: "proj-p1",
            status: "open",
            priority: "high",
            notify: "needs_you",
            title: "Newer open item",
            request_id: None,
            session_id: Some("sess-2"),
            updated_at: "2026-12-02T10:00:00Z",
        },
    );
    seed_inbox_item(
        &db,
        InboxSeed {
            id: "inb-p1-resolved",
            project_id: "proj-p1",
            status: "resolved",
            priority: "normal",
            notify: "none",
            title: "Resolved item",
            request_id: None,
            session_id: None,
            updated_at: "2026-12-03T10:00:00Z",
        },
    );
    seed_inbox_item(
        &db,
        InboxSeed {
            id: "inb-p2-open",
            project_id: "proj-p2",
            status: "open",
            priority: "high",
            notify: "needs_you",
            title: "Secret P2 item",
            request_id: None,
            session_id: None,
            updated_at: "2026-12-03T11:00:00Z",
        },
    );

    let p1 = db
        .check_bot_project_readable("bot-pm", "proj-p1")
        .expect("check p1")
        .expect("p1 readable");
    assert_eq!(p1.id, "proj-p1");
    assert_eq!(p1.name, "Project One");

    let p2 = db
        .check_bot_project_readable("bot-pm", "proj-p2")
        .expect("check p2");
    assert!(p2.is_none());

    let p2_inbox = db
        .list_scoped_open_inbox_items("bot-pm", "proj-p2", 10)
        .expect("p2 inbox");
    assert!(p2_inbox.is_none());

    let p1_inbox = db
        .list_scoped_open_inbox_items("bot-pm", "proj-p1", 10)
        .expect("p1 inbox")
        .expect("p1 inbox allowed");
    assert_eq!(p1_inbox.len(), 2);
    assert_eq!(p1_inbox[0].id, "inb-p1-open-new");
    assert_eq!(p1_inbox[0].priority, "high");
    assert_eq!(p1_inbox[0].notify, "needs_you");
    assert_eq!(p1_inbox[0].session_id.as_deref(), Some("sess-2"));
    assert_eq!(p1_inbox[1].id, "inb-p1-open-old");
    assert_eq!(p1_inbox[1].request_id.as_deref(), Some("req-1"));

    let clamped_min = db
        .list_scoped_open_inbox_items("bot-pm", "proj-p1", 0)
        .expect("clamped min")
        .expect("allowed");
    assert_eq!(clamped_min.len(), 1);
    assert_eq!(clamped_min[0].id, "inb-p1-open-new");

    for idx in 0..25usize {
        let id = format!("inb-p1-extra-{idx:02}");
        let title = format!("Extra item {idx}");
        let updated_at = format!("2026-12-03T00:{idx:02}:00Z");
        seed_inbox_item(
            &db,
            InboxSeed {
                id: &id,
                project_id: "proj-p1",
                status: "open",
                priority: "normal",
                notify: "info",
                title: &title,
                request_id: None,
                session_id: None,
                updated_at: &updated_at,
            },
        );
    }
    let clamped_max = db
        .list_scoped_open_inbox_items("bot-pm", "proj-p1", 100)
        .expect("clamped max")
        .expect("allowed");
    assert_eq!(clamped_max.len(), 20);

    db.upsert_bot_capability("bot-pm", "project.read", &json!({ "allRegistered": true }))
        .expect("grant allRegistered");
    assert!(
        db.check_bot_project_readable("bot-pm", "proj-archived")
            .expect("archived check")
            .is_none()
    );
    assert!(
        db.list_scoped_open_inbox_items("bot-pm", "proj-archived", 10)
            .expect("archived inbox")
            .is_none()
    );
}

#[test]
fn project_read_without_qa_read_returns_forbidden_with_zero_attempt_queries() {
    let db = open_db();
    seed_projects_and_bot(&db);

    db.upsert_bot_capability("bot-pm", "project.read", &json!({ "projectId": "proj-p1" }))
        .expect("grant project.read only");

    db.create_qa_request(&json!({
        "requestId": "req-p1",
        "projectId": "proj-p1",
        "commitSha": "ccccccc",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("create qa req");
    db.approve_qa_request("req-p1", "owner", None)
        .expect("approve qa req");

    assert!(
        db.check_bot_project_readable("bot-pm", "proj-p1")
            .expect("project readable")
            .is_some()
    );

    let outcome = db
        .get_scoped_latest_project_qa_brief("bot-pm", "proj-p1")
        .expect("qa brief forbidden");
    assert_eq!(outcome.access, ProjectQaReadAccess::Forbidden);
    assert!(outcome.brief.is_none());
    assert_eq!(outcome.stats, ScopedQaQueryStats::default());
}

#[test]
fn pure_read_only_never_sweeps_expired_qa_leases_or_mutates_rows() {
    let db = open_db();
    seed_projects_and_bot(&db);

    db.upsert_bot_capability("bot-pm", "project.read", &json!({ "projectId": "proj-p1" }))
        .expect("grant project.read");
    db.upsert_bot_capability("bot-pm", "qa.read", &json!({ "projectId": "proj-p1" }))
        .expect("grant qa.read");

    db.create_qa_request(&json!({
        "requestId": "req-lease",
        "projectId": "proj-p1",
        "commitSha": "ddddddd",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("create req");
    db.approve_qa_request("req-lease", "owner", None)
        .expect("approve req");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO qa_job_leases ( \
                lease_id, request_id, platform, attempt, node_id, granted_at, \
                expires_mono_ms, last_heartbeat_at, released_at, state \
             ) VALUES ( \
                'lease-expired-1', 'req-lease', 'android', 1, 'node-1', \
                '2026-12-01T00:00:00Z', 1, '2026-12-01T00:00:00Z', NULL, 'active' \
             )",
            [],
        )?;
        conn.execute(
            "UPDATE qa_attempts \
             SET state = 'leased', lease_id = 'lease-expired-1', leased_by_node_id = 'node-1', \
                 lease_granted_at = '2026-12-01T00:00:00Z', lease_expires_mono_ms = 1 \
             WHERE request_id = 'req-lease' AND platform = 'android' AND attempt = 1",
            [],
        )?;
        Ok(())
    })
    .expect("seed expired lease");

    let count_rows = |table: &str| -> i64 {
        db.with_conn(|conn| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .map_err(DbError::from)
        })
        .expect("count table")
    };

    let approvals_before = count_rows("bot_approvals");
    let attempts_before = count_rows("qa_attempts");
    let inbox_before = count_rows("inbox_items");
    let leases_before = count_rows("qa_job_leases");

    let outcome = db
        .get_scoped_latest_project_qa_brief("bot-pm", "proj-p1")
        .expect("pure read qa brief");
    assert_eq!(outcome.access, ProjectQaReadAccess::Allowed);
    let brief = outcome.brief.expect("brief present");
    assert_eq!(brief.summary.platforms[0].state, QaAttemptState::Leased);
    assert!(!brief.qa_all_required_pass);

    let _ = db
        .check_bot_project_readable("bot-pm", "proj-p1")
        .expect("check project");
    let _ = db
        .list_scoped_open_inbox_items("bot-pm", "proj-p1", 10)
        .expect("list inbox");
    let _ = db
        .list_sealed_af_run_receipts("proj-p1", &["af-run-nonexistent".to_string()])
        .expect("list receipts");

    let (lease_state, lease_released): (String, Option<String>) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT state, released_at FROM qa_job_leases WHERE lease_id = 'lease-expired-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(DbError::from)
        })
        .expect("read lease row");
    assert_eq!(lease_state, "active");
    assert!(lease_released.is_none());

    let (attempt_state, attempt_lease_id): (String, Option<String>) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT state, lease_id FROM qa_attempts \
                 WHERE request_id = 'req-lease' AND platform = 'android' AND attempt = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(DbError::from)
        })
        .expect("read attempt row");
    assert_eq!(attempt_state, "leased");
    assert_eq!(attempt_lease_id.as_deref(), Some("lease-expired-1"));

    assert_eq!(count_rows("bot_approvals"), approvals_before);
    assert_eq!(count_rows("qa_attempts"), attempts_before);
    assert_eq!(count_rows("inbox_items"), inbox_before);
    assert_eq!(count_rows("qa_job_leases"), leases_before);
}

#[test]
fn list_sealed_af_run_receipts_distinguishes_sealed_from_unsealed_and_handles_missing_table() {
    let db = open_db();
    seed_projects_and_bot(&db);

    let sealed_sha_1 = "a".repeat(64);
    let artifact_sha_1 = "b".repeat(64);
    let sealed_sha_2 = "c".repeat(64);
    let artifact_sha_2 = "d".repeat(64);
    let sealed_sha_sup = "e".repeat(64);

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs ( \
                run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, \
                policy_epoch, state, token_budget, created_at, updated_at \
             ) VALUES ( \
                'bot-run-1', 'bot-pm', 'custom', 'chain-1', 'owner', 0, 2, \
                1, 'DONE', 1000, 1795695405000, 1795695405000 \
             )",
            [],
        )?;

        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-sealed-ext', 'bot-run-1', 'bot-pm', NULL, 'desk', 'af_run', ?1, 128, \
                'vault:deliv-1', 'SEALED', 1, '{\"pass\":true,\"metadata\":{\"afRunId\":\"af-run-sealed-1\"}}', \
                0, 'af-run-sealed-1', ?2, 1795695405000 \
             )",
            params![artifact_sha_1, sealed_sha_1],
        )?;

        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-sealed-json', 'bot-run-1', 'bot-pm', NULL, 'desk', 'af_run', ?1, 128, \
                'vault:deliv-2', 'SEALED', 1, '{\"pass\":true,\"metadata\":{\"afRunId\":\"af-run-sealed-json\"}}', \
                0, NULL, ?2, 1795695406000 \
             )",
            params![artifact_sha_2, sealed_sha_2],
        )?;

        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-unsealed', 'bot-run-1', 'bot-pm', NULL, 'desk', 'af_run', ?1, 128, \
                'vault:deliv-3', 'VALIDATED', 1, '{\"pass\":true,\"metadata\":{\"afRunId\":\"af-run-unsealed\"}}', \
                0, 'af-run-unsealed', NULL, NULL \
             )",
            params![artifact_sha_1],
        )?;

        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-wrong-type', 'bot-run-1', 'bot-pm', NULL, 'bot', 'csv', ?1, 64, \
                'vault:deliv-4', 'SEALED', 1, NULL, \
                0, 'af-run-wrong-type', ?2, 1795695407000 \
             )",
            params![artifact_sha_1, sealed_sha_1],
        )?;

        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, superseded_by, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-superseded', 'bot-run-1', 'bot-pm', NULL, 'desk', 'af_run', ?1, 64, \
                'vault:deliv-5', 'SEALED', 1, NULL, \
                0, 'af-run-superseded', 'deliv-sealed-ext', ?2, 1795695408000 \
             )",
            params![artifact_sha_1, sealed_sha_sup],
        )?;
        Ok(())
    })
    .expect("seed bot deliverables");

    let queried = vec![
        "af-run-sealed-1".to_string(),
        "af-run-sealed-json".to_string(),
        "af-run-unsealed".to_string(),
        "af-run-wrong-type".to_string(),
        "af-run-superseded".to_string(),
        "af-run-missing".to_string(),
    ];
    let receipts = db
        .list_sealed_af_run_receipts("proj-p1", &queried)
        .expect("list sealed receipts");

    assert_eq!(receipts.len(), 2);

    let r1 = receipts
        .get("af-run-sealed-1")
        .expect("sealed ext receipt present");
    assert_eq!(r1.deliverable_id, "deliv-sealed-ext");
    assert_eq!(r1.af_run_id, "af-run-sealed-1");
    assert_eq!(r1.sealed_sha256, sealed_sha_1);
    assert_eq!(r1.artifact_sha256.as_deref(), Some(artifact_sha_1.as_str()));
    assert!(
        r1.sealed_at
            .as_deref()
            .is_some_and(|ts| ts.contains("2026-11-26"))
    );

    let r2 = receipts
        .get("af-run-sealed-json")
        .expect("sealed json receipt present");
    assert_eq!(r2.deliverable_id, "deliv-sealed-json");
    assert_eq!(r2.sealed_sha256, sealed_sha_2);
    assert_eq!(r2.artifact_sha256.as_deref(), Some(artifact_sha_2.as_str()));

    assert!(!receipts.contains_key("af-run-unsealed"));
    assert!(!receipts.contains_key("af-run-wrong-type"));
    assert!(!receipts.contains_key("af-run-superseded"));
    assert!(!receipts.contains_key("af-run-missing"));

    assert!(
        db.list_sealed_af_run_receipts("proj-p1", &[])
            .expect("empty input")
            .is_empty()
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, state) \
             VALUES ('step-del-other', 'bot-run-1', 1, 'af_delegate', 'succeeded')",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, state) \
             VALUES ('step-del-same', 'bot-run-1', 2, 'af_delegate', 'succeeded')",
            [],
        )?;
        conn.execute(
            "INSERT INTO af_delegations ( \
                delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, \
                repeat_failed_task_key, taint, af_run_id, status \
             ) VALUES ( \
                'del-other', 'req-other', 'bot-pm', 'bot-run-1', 'step-del-other', 'proj-p2', \
                '00', 'rk-other', 0, 'af-run-shared-id', 'DONE' \
             )",
            [],
        )?;
        conn.execute(
            "INSERT INTO af_delegations ( \
                delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, \
                repeat_failed_task_key, taint, af_run_id, status \
             ) VALUES ( \
                'del-same', 'req-same', 'bot-pm', 'bot-run-1', 'step-del-same', 'proj-p1', \
                '00', 'rk-same', 0, 'af-run-delegated-p1', 'DONE' \
             )",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-cross-delegation', 'bot-run-1', 'bot-pm', 'step-del-other', 'desk', 'af_run', ?1, 64, \
                'vault:cross-1', 'SEALED', 1, NULL, \
                0, 'af-run-shared-id', ?2, 1795695409000 \
             )",
            params![artifact_sha_1, sealed_sha_1],
        )?;
        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-same-delegation', 'bot-run-1', 'bot-pm', 'step-del-same', 'desk', 'af_run', ?1, 64, \
                'vault:same-1', 'SEALED', 1, NULL, \
                0, NULL, ?2, 1795695410000 \
             )",
            params![artifact_sha_2, sealed_sha_2],
        )?;
        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-cross-json', 'bot-run-1', 'bot-pm', NULL, 'desk', 'af_run', ?1, 64, \
                'vault:cross-2', 'SEALED', 1, '{\"metadata\":{\"repoId\":\"proj-p2\",\"afRunId\":\"af-run-json-p2\"}}', \
                0, NULL, ?2, 1795695411000 \
             )",
            params![artifact_sha_1, sealed_sha_1],
        )?;
        conn.execute(
            "INSERT INTO bot_deliverables ( \
                deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, \
                vault_ref, receipt_state, required, validators_json, signoff_required, \
                external_effect_ref, sealed_sha256, sealed_at \
             ) VALUES ( \
                'deliv-scoped-ref-p1', 'bot-run-1', 'bot-pm', NULL, 'desk', 'af_run', ?1, 64, \
                'vault:scoped-1', 'SEALED', 1, NULL, \
                0, 'proj-p1:af-run-scoped-ref', ?2, 1795695412000 \
             )",
            params![artifact_sha_2, sealed_sha_2],
        )?;
        Ok(())
    })
    .expect("seed cross-project delegation and scoped deliverables");

    let cross_queried = vec![
        "af-run-shared-id".to_string(),
        "af-run-delegated-p1".to_string(),
        "af-run-json-p2".to_string(),
        "af-run-scoped-ref".to_string(),
    ];
    let p1_receipts = db
        .list_sealed_af_run_receipts("proj-p1", &cross_queried)
        .expect("proj-p1 scoped receipts");
    assert!(!p1_receipts.contains_key("af-run-shared-id"));
    assert!(!p1_receipts.contains_key("af-run-json-p2"));
    assert_eq!(
        p1_receipts
            .get("af-run-delegated-p1")
            .map(|r| r.deliverable_id.as_str()),
        Some("deliv-same-delegation")
    );
    assert_eq!(
        p1_receipts
            .get("af-run-scoped-ref")
            .map(|r| r.deliverable_id.as_str()),
        Some("deliv-scoped-ref-p1")
    );

    let p2_receipts = db
        .list_sealed_af_run_receipts("proj-p2", &cross_queried)
        .expect("proj-p2 scoped receipts");
    assert_eq!(
        p2_receipts
            .get("af-run-shared-id")
            .map(|r| r.deliverable_id.as_str()),
        Some("deliv-cross-delegation")
    );
    assert_eq!(
        p2_receipts
            .get("af-run-json-p2")
            .map(|r| r.deliverable_id.as_str()),
        Some("deliv-cross-json")
    );
    assert!(!p2_receipts.contains_key("af-run-delegated-p1"));
    assert!(!p2_receipts.contains_key("af-run-scoped-ref"));

    db.with_conn(|conn| {
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF; \
             DROP TABLE bot_verification_receipts; \
             DROP TABLE bot_deliverables; \
             PRAGMA foreign_keys = ON;",
        )?;
        Ok(())
    })
    .expect("drop bot_deliverables");

    let missing_table = db
        .list_sealed_af_run_receipts("proj-p1", &["af-run-sealed-1".to_string()])
        .expect("missing table returns empty cleanly");
    assert!(missing_table.is_empty());
}

#[test]
fn scope_helpers_parse_and_resolve_capabilities_cleanly() {
    let registered: BTreeSet<String> = ["proj-p1", "proj-p2"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(
        parse_project_scope(r#"{"allRegistered":true}"#, &registered),
        registered
    );
    assert_eq!(
        parse_project_scope(r#"{"projectId":"proj-p1"}"#, &registered),
        BTreeSet::from(["proj-p1".to_string()])
    );
    assert_eq!(
        parse_project_scope(r#"{"projectIds":["proj-p2","proj-archived"]}"#, &registered),
        BTreeSet::from(["proj-p2".to_string()])
    );
    assert!(parse_project_scope("not-json", &registered).is_empty());

    let db = open_db();
    seed_projects_and_bot(&db);
    db.upsert_bot_capability(
        "bot-pm",
        "project.read",
        &json!({ "projectIds": ["proj-p1", "proj-archived"] }),
    )
    .expect("grant project.read");

    let resolved = db
        .with_conn(|conn| resolve_bot_project_readable_ids(conn, "bot-pm"))
        .expect("resolve project.read");
    assert_eq!(resolved, BTreeSet::from(["proj-p1".to_string()]));

    let resolved_generic = db
        .with_conn(|conn| resolve_bot_capability_readable_project_ids(conn, "bot-pm", "qa.read"))
        .expect("resolve qa.read");
    assert!(resolved_generic.is_empty());
}

#[test]
fn list_sealed_af_run_receipts_reads_coding_delegation_seals_from_af_run_seals() {
    let db = open_db();
    seed_projects_and_bot(&db);
    let delegation = db
        .create_af_delegation(&af_desk_db::CreateAfDelegationInput {
            delegation_id: Some("del-seal-read".to_string()),
            request_id: "88888888-8888-4888-8888-888888888888".to_string(),
            bot_id: "bot-pm".to_string(),
            run_id: "room:r1:c1".to_string(),
            step_id: "af_delegate:read".to_string(),
            repo_id: "proj-p1".to_string(),
            task: "seal read".to_string(),
            taint: false,
            af_run_id: Some("af-run-seal-read".to_string()),
            status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: None,
        })
        .expect("delegation");
    let artifact = "9".repeat(64);
    let seal = af_desk_db::AfRunSeal {
        step_id: "af_delegate:read".to_string(),
        af_run_id: "af-run-seal-read".to_string(),
        repo_id: "proj-p1".to_string(),
        head_commit_sha: "1".repeat(40),
        run_done_event_sha256: "2".repeat(64),
        tamper_verdict_sha256: "3".repeat(64),
        scope_exec_output_sha256: "4".repeat(64),
        composite_artifact_sha256: "5".repeat(64),
        artifact_sha256: artifact.clone(),
    };
    let queried = vec!["af-run-seal-read".to_string()];
    assert!(
        db.list_sealed_af_run_receipts("proj-p1", &queried)
            .expect("before seal")
            .is_empty()
    );
    db.complete_af_delegation_verified(&af_desk_db::AfDelegationCompletion {
        delegation_id: delegation.delegation_id,
        receipt_json: json!({}),
        seal,
    })
    .expect("complete");
    let found = db
        .list_sealed_af_run_receipts("proj-p1", &queried)
        .expect("after seal");
    let receipt = found.get("af-run-seal-read").expect("sealed receipt");
    assert_eq!(receipt.artifact_sha256.as_deref(), Some(artifact.as_str()));
    assert_eq!(receipt.sealed_sha256, artifact);
    assert!(
        db.list_sealed_af_run_receipts("proj-p2", &queried)
            .expect("other project")
            .is_empty()
    );
}

fn seal_one_delegation(db: &DeskDb, suffix: &str) -> String {
    let af_run_id = format!("af-run-{suffix}");
    let delegation = db
        .create_af_delegation(&af_desk_db::CreateAfDelegationInput {
            delegation_id: Some(format!("del-{suffix}")),
            request_id: format!("00000000-0000-4000-8000-{:012}", suffix.len()),
            bot_id: "bot-pm".to_string(),
            run_id: format!("room:r1:{suffix}"),
            step_id: format!("af_delegate:{suffix}"),
            repo_id: "proj-p1".to_string(),
            task: format!("task {suffix}"),
            taint: false,
            af_run_id: Some(af_run_id.clone()),
            status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
            receipt_json: None,
        })
        .expect("delegation");
    db.complete_af_delegation_verified(&af_desk_db::AfDelegationCompletion {
        delegation_id: delegation.delegation_id,
        receipt_json: json!({}),
        seal: af_desk_db::AfRunSeal {
            step_id: format!("af_delegate:{suffix}"),
            af_run_id: af_run_id.clone(),
            repo_id: "proj-p1".to_string(),
            head_commit_sha: "1".repeat(40),
            run_done_event_sha256: "2".repeat(64),
            tamper_verdict_sha256: "3".repeat(64),
            scope_exec_output_sha256: "4".repeat(64),
            composite_artifact_sha256: "5".repeat(64),
            artifact_sha256: "9".repeat(64),
        },
    })
    .expect("complete");
    af_run_id
}

#[test]
fn list_sealed_af_run_receipts_tolerates_a_database_without_af_run_seals() {
    let db = open_db();
    seed_projects_and_bot(&db);
    db.with_conn(|conn| {
        conn.execute_batch("DROP TABLE af_run_seals;")?;
        Ok(())
    })
    .expect("drop af_run_seals");
    let found = db
        .list_sealed_af_run_receipts("proj-p1", &["af-run-none".to_string()])
        .expect("pre-WP-13 database must not error");
    assert!(found.is_empty());
}

#[test]
fn list_sealed_af_run_receipts_reads_seals_even_when_bot_deliverables_is_absent() {
    let db = open_db();
    seed_projects_and_bot(&db);
    let af_run_id = seal_one_delegation(&db, "nodeliv");
    db.with_conn(|conn| {
        conn.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE bot_deliverables;")?;
        Ok(())
    })
    .expect("drop bot_deliverables");
    let found = db
        .list_sealed_af_run_receipts("proj-p1", std::slice::from_ref(&af_run_id))
        .expect("read");
    assert!(found.contains_key(&af_run_id));
}
