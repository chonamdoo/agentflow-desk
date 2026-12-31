#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::completion_checks::{
    AutoTurnEnd, AutoTurnGate, COMPLETION_CHECK_MAX_RETURNS, COMPLETION_CHECK_USAGE_ORIGIN,
    CompletionCheckChainRecord, CompletionCheckClose, CompletionCheckFailureSummary,
    CreateCompletionCheckChainInput, DETAIL_CHECK_GROUP_UNVERIFIED, DETAIL_QUEUED_TURN_MISSING,
    DETAIL_UNATTENDED_WRITE_UNAVAILABLE, EnqueueRetryTurnInput, EnqueueRetryTurnOutcome,
    REASON_CHECK_ERROR, REASON_INTERRUPTED, REASON_LIMIT_REACHED, REASON_NO_PROGRESS,
    REASON_RETRY_UNAVAILABLE, REASON_STOPPED, STATE_CHECK_PENDING, STATE_CHECK_RUNNING,
    STATE_REPORTED, STATE_RETRY_QUEUED, STATE_RETRY_RUNNING, STATUS_FAILED, STATUS_NOT_RUN,
    STOP_APPROVAL_CHANGED, STOP_CANCEL, STOP_ESTOP, STOP_FEATURE_DISABLED, STOP_PROJECT_PAUSED,
    STOP_PROVIDER_DISABLED, STOP_USAGE_LIMIT, STOP_USER_MESSAGE, SessionRetryChoice,
    StoredCheckProcessIdentity, TryStartAutoTurnOutcome, TryStartCheckOutcome,
    build_completion_check_item_json, compute_commands_hash,
    read_project_completion_checks_setting, session_retry_choice,
};
use af_desk_db::models::{EventRecord, SessionCheckUsageSummary, SessionRecord};
use af_desk_db::project_config::{ProjectCheckConfig, ProjectCheckSpec};
use af_desk_db::rusqlite::params;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{DbError, DeskDb, RecordTurnUsageInput, UsageInitiatorKind};
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "af-desk-cc-db-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open_db(root: &Path) -> (PathBuf, DeskDb) {
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    (data_dir, db)
}

fn seed_session(db: &DeskDb, root: &Path, provider: &str) -> (String, String, String, String) {
    let repo = root.join(format!("repo-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&repo).expect("repo dir");
    let (project, _) = db
        .create_project(&json!({
            "name": "cc-db-proj",
            "path": repo.display().to_string(),
        }))
        .expect("project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "agent",
                "provider": provider,
                "purpose": "cc db test",
                "autonomy": "full",
                "cwd": repo.display().to_string(),
            }),
            UsageInitiatorKind::Owner,
        )
        .expect("session");
    let turn = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "initial turn" }),
            TurnOrigin::Owner,
        )
        .expect("turn");
    (
        project.id,
        session.id,
        turn["turnId"].as_str().expect("tid").to_string(),
        turn["threadId"].as_str().expect("thid").to_string(),
    )
}

fn create_chain(db: &DeskDb, pid: &str, sid: &str, tid: &str, thid: &str) -> String {
    db.create_completion_check_chain(CreateCompletionCheckChainInput {
        project_id: pid,
        session_id: sid,
        origin_turn_id: tid,
        origin_thread_id: thid,
        commands_hash: &"a".repeat(64),
        code_fingerprint: Some("fp-0"),
        origin_elevation_grant: "owner",
        origin_autonomy: "full",
        initial_close: None,
    })
    .expect("create")
    .expect("some")
    .id
}

fn sample_failure() -> CompletionCheckFailureSummary {
    CompletionCheckFailureSummary {
        index: 0,
        command: "false".to_string(),
        exit_code: Some(1),
        timed_out: false,
        log_tail_bytes: 0,
    }
}

#[test]
fn schema_enforces_four_identity_columns_partial_index_and_independent_unverified_since() {
    let root = TempDirGuard::new("schema");
    let (_, db) = open_db(root.path());
    let (pid, sid, tid, thid) = seed_session(&db, root.path(), "claude");
    let cid = create_chain(&db, &pid, &sid, &tid, &thid);

    let index_exists: Option<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'completion_check_chains_active_pgid'",
            )?;
            let mut rows = stmt.query([])?;
            Ok(rows
                .next()?
                .and_then(|r| r.get::<_, Option<String>>(0).ok().flatten()))
        })
        .expect("query index");
    assert!(
        index_exists
            .as_deref()
            .is_some_and(|sql| sql.contains("WHERE check_pgid IS NOT NULL")),
        "missing partial index: {index_exists:?}"
    );

    let partial = db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE completion_check_chains SET check_pgid = 4242 WHERE id = ?1",
            [&cid],
        )?;
        Ok(())
    });
    assert!(partial.is_err(), "partial check_* columns must be rejected");

    let unverified_only = db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE completion_check_chains SET check_unverified_since = '2026-12-22T00:00:00Z' WHERE id = ?1",
            [&cid],
        )?;
        Ok(())
    });
    assert!(
        unverified_only.is_ok(),
        "check_unverified_since must not be bound by 4-col all-not-null CHECK"
    );

    let cols: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare("PRAGMA table_info(completion_check_chains)")?;
            let names = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(names)
        })
        .expect("table info");
    assert!(!cols.iter().any(|c| c == "check_leader_exe"));
    assert!(!cols.iter().any(|c| c == "check_owner_marker"));
    assert!(cols.iter().any(|c| c == "check_unverified_since"));
}

#[test]
fn rule_c_unverified_block_persists_since_expires_waiters_and_clears_after_exit() {
    let root = TempDirGuard::new("rule-c");
    let (_, db) = open_db(root.path());
    let (pid, sid1, tid1, thid1) = seed_session(&db, root.path(), "claude");
    let cid1 = create_chain(&db, &pid, &sid1, &tid1, &thid1);
    assert!(matches!(
        db.try_start_completion_check(&cid1, None).expect("start 1"),
        TryStartCheckOutcome::Started(_)
    ));
    let ident = StoredCheckProcessIdentity {
        pgid: 12345,
        boot_id: "boot-1".to_string(),
        leader_lstart: "Tue Dec 22 00:00:00 2026".to_string(),
        restore_generation: String::new(),
    };
    assert!(
        db.set_completion_check_identity(&cid1, &ident)
            .expect("set identity")
    );

    let first_mark = db
        .mark_completion_check_unverified(&cid1, Some("2026-12-22T01:00:00Z"))
        .expect("mark 1")
        .expect("some");
    assert_eq!(first_mark.state, STATE_CHECK_PENDING);
    assert_eq!(
        first_mark.check_unverified_since.as_deref(),
        Some("2026-12-22T01:00:00Z")
    );
    assert_eq!(first_mark.check_pgid, Some(12345));
    let item1 = build_completion_check_item_json(&first_mark);
    assert_eq!(item1["stopDetail"], DETAIL_CHECK_GROUP_UNVERIFIED);

    let second_mark = db
        .mark_completion_check_unverified(&cid1, Some("2026-12-22T02:00:00Z"))
        .expect("mark 2")
        .expect("some");
    assert_eq!(
        second_mark.check_unverified_since.as_deref(),
        Some("2026-12-22T01:00:00Z"),
        "check_unverified_since must remain fixed after restart"
    );

    let (sid2, tid2, thid2) = {
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": pid,
                    "role": "agent",
                    "provider": "claude",
                    "purpose": "cc db waiter 2",
                    "autonomy": "full",
                    "cwd": root.path().display().to_string(),
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("session2");
        let turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "second session turn" }),
                TurnOrigin::Owner,
            )
            .expect("turn2");
        (
            session.id,
            turn["turnId"].as_str().expect("tid2").to_string(),
            turn["threadId"].as_str().expect("thid2").to_string(),
        )
    };
    let cid2 = create_chain(&db, &pid, &sid2, &tid2, &thid2);
    let blocked = db.try_start_completion_check(&cid2, None).expect("blocked");
    assert!(matches!(
        blocked,
        TryStartCheckOutcome::UnverifiedBlocked {
            ref blocker_chain_id,
            ..
        } if blocker_chain_id == &cid1
    ));
    let waiter = db
        .get_completion_check_chain(&cid2)
        .expect("get waiter")
        .expect("some");
    assert_eq!(
        waiter.stop_detail.as_deref(),
        Some(DETAIL_CHECK_GROUP_UNVERIFIED)
    );

    let expired = db
        .expire_unverified_project_chains(&pid)
        .expect("expire project");
    assert_eq!(expired.len(), 2);
    for c in expired {
        assert_eq!(c.state, STATE_REPORTED);
        assert_eq!(c.status.as_deref(), Some(STATUS_NOT_RUN));
        assert_eq!(c.reason.as_deref(), Some(REASON_INTERRUPTED));
        assert_eq!(
            c.stop_detail.as_deref(),
            Some(DETAIL_CHECK_GROUP_UNVERIFIED)
        );
    }

    let blocker_after_expire = db
        .get_completion_check_chain(&cid1)
        .expect("get blocker")
        .expect("some");
    assert_eq!(blocker_after_expire.check_pgid, Some(12345));
    assert_eq!(
        blocker_after_expire.check_unverified_since.as_deref(),
        Some("2026-12-22T01:00:00Z")
    );

    let (sid3, tid3, thid3) = {
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": pid,
                    "role": "agent",
                    "provider": "claude",
                    "purpose": "cc db waiter 3",
                    "autonomy": "full",
                    "cwd": root.path().display().to_string(),
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("session3");
        let turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "third session turn" }),
                TurnOrigin::Owner,
            )
            .expect("turn3");
        (
            session.id,
            turn["turnId"].as_str().expect("tid3").to_string(),
            turn["threadId"].as_str().expect("thid3").to_string(),
        )
    };
    let cid3 = create_chain(&db, &pid, &sid3, &tid3, &thid3);
    assert!(matches!(
        db.try_start_completion_check(&cid3, None)
            .expect("still blocked"),
        TryStartCheckOutcome::UnverifiedBlocked { .. }
    ));

    let cleared = db
        .reset_orphan_check_to_pending(&cid1)
        .expect("clear blocker")
        .expect("some");
    assert_eq!(cleared.check_pgid, None);
    assert_eq!(cleared.check_unverified_since, None);

    let waiter3 = db
        .get_completion_check_chain(&cid3)
        .expect("get waiter3")
        .expect("some");
    assert_eq!(waiter3.stop_detail, None);
    assert!(matches!(
        db.try_start_completion_check(&cid3, None).expect("start3"),
        TryStartCheckOutcome::Started(_)
    ));
}

#[test]
fn update_project_kill_switch_stops_open_chains_in_same_tx_and_other_stop_paths() {
    let root = TempDirGuard::new("stops");
    let (data_dir, db) = open_db(root.path());

    let (pid_up, sid_up, tid_up, thid_up) = seed_session(&db, root.path(), "claude");
    let c_up = create_chain(&db, &pid_up, &sid_up, &tid_up, &thid_up);
    db.update_project(&pid_up, &json!({ "killSwitch": true }))
        .expect("update_project killSwitch");
    let rec_up = db
        .get_completion_check_chain(&c_up)
        .expect("get")
        .expect("some");
    assert_eq!(rec_up.state, STATE_REPORTED);
    assert_eq!(rec_up.reason.as_deref(), Some(REASON_STOPPED));
    assert_eq!(rec_up.stopped_by.as_deref(), Some(STOP_PROJECT_PAUSED));

    let (pid_ks, sid_ks, tid_ks, thid_ks) = seed_session(&db, root.path(), "claude");
    let c_ks = create_chain(&db, &pid_ks, &sid_ks, &tid_ks, &thid_ks);
    db.set_project_kill_switch(&pid_ks, true)
        .expect("set_project_kill_switch");
    let rec_ks = db
        .get_completion_check_chain(&c_ks)
        .expect("get")
        .expect("some");
    assert_eq!(rec_ks.stopped_by.as_deref(), Some(STOP_PROJECT_PAUSED));

    let (pid_c, sid_c, tid_c, thid_c) = seed_session(&db, root.path(), "claude");
    let c_cancel = create_chain(&db, &pid_c, &sid_c, &tid_c, &thid_c);
    db.append_session_turn_message(&sid_c, "interrupt", &json!({}), TurnOrigin::Owner)
        .expect("cancel");
    assert_eq!(
        db.get_completion_check_chain(&c_cancel)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_CANCEL)
    );

    let (pid_u, sid_u, tid_u, thid_u) = seed_session(&db, root.path(), "claude");
    let c_msg = create_chain(&db, &pid_u, &sid_u, &tid_u, &thid_u);
    db.append_session_turn_message(
        &sid_u,
        "messages",
        &json!({ "text": "next user message" }),
        TurnOrigin::Owner,
    )
    .expect("user message");
    assert_eq!(
        db.get_completion_check_chain(&c_msg)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_USER_MESSAGE)
    );

    let (pid_e, sid_e, tid_e, thid_e) = seed_session(&db, root.path(), "claude");
    let c_estop = create_chain(&db, &pid_e, &sid_e, &tid_e, &thid_e);
    db.set_estop_with_expired_approvals(true).expect("estop on");
    assert_eq!(
        db.get_completion_check_chain(&c_estop)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_ESTOP)
    );
    db.set_estop_with_expired_approvals(false)
        .expect("estop off");

    let (pid_p, sid_p, tid_p, thid_p) = seed_session(&db, root.path(), "codex");
    let c_prov = create_chain(&db, &pid_p, &sid_p, &tid_p, &thid_p);
    db.patch_settings_json(
        &data_dir,
        &json!({ "providers": { "disabled": ["codex"] } }),
    )
    .expect("disable codex");
    assert_eq!(
        db.get_completion_check_chain(&c_prov)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_PROVIDER_DISABLED)
    );

    let (pid_a, sid_a, tid_a, thid_a) = seed_session(&db, root.path(), "claude");
    db.save_project_completion_checks(&data_dir, &pid_a, true, Some(&"a".repeat(64)))
        .expect("enable");
    let c_app = create_chain(&db, &pid_a, &sid_a, &tid_a, &thid_a);
    db.save_project_completion_checks(&data_dir, &pid_a, false, None)
        .expect("disable");
    assert_eq!(
        db.get_completion_check_chain(&c_app)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_APPROVAL_CHANGED)
    );

    let (pid_f, sid_f, tid_f, thid_f) = seed_session(&db, root.path(), "claude");
    let c_feat = create_chain(&db, &pid_f, &sid_f, &tid_f, &thid_f);
    let _ = db
        .reconcile_completion_checks_on_boot(false)
        .expect("boot disabled");
    assert_eq!(
        db.get_completion_check_chain(&c_feat)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_FEATURE_DISABLED)
    );
}

#[test]
fn queue_fence_blocks_generic_consumers_from_taking_or_editing_completion_check_turns() {
    let root = TempDirGuard::new("fence");
    let (_, db) = open_db(root.path());
    let (pid, sid, tid, thid) = seed_session(&db, root.path(), "claude");
    let cid = create_chain(&db, &pid, &sid, &tid, &thid);
    assert!(matches!(
        db.try_start_completion_check(&cid, None).expect("start"),
        TryStartCheckOutcome::Started(_)
    ));
    let auto_tid = match db
        .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
            chain_id: &cid,
            expected_returned_count: 0,
            code_fingerprint: "fp-1",
            stable_code_fingerprint: Some("fp-1"),
            failure_signature: "sig-1",
            failures: &[sample_failure()],
            prompt: "retry prompt",
            origin_thread_id: &thid,
            origin_elevation_grant: "owner",
        })
        .expect("enqueue")
    {
        EnqueueRetryTurnOutcome::Enqueued { auto_turn_id, .. } => auto_turn_id,
        EnqueueRetryTurnOutcome::Stale => panic!("expected enqueue"),
    };

    let next = db
        .next_queued_session_turn_with_attachments(&sid)
        .expect("next queued");
    assert!(
        next.is_none(),
        "generic consumer must never dequeue completion_check turn: {next:?}"
    );

    let edit_res = db.change_queued_owner_turn_checked(&sid, &auto_tid, Some("hijack"), true);
    assert!(
        edit_res.is_err(),
        "owner edit must reject completion_check turn"
    );
    let del_res = db.change_queued_owner_turn_checked(&sid, &auto_tid, None, true);
    assert!(
        del_res.is_err(),
        "owner delete must reject completion_check turn"
    );

    let started = db
        .try_start_completion_check_auto_turn(&cid, &auto_tid, AutoTurnGate::Allow)
        .expect("start auto");
    assert!(matches!(started, TryStartAutoTurnOutcome::Started { .. }));
}

#[test]
fn boot_recovery_keeps_orphan_identity_for_rule_b_c_and_resets_null_identity_row() {
    let root = TempDirGuard::new("boot");
    let (_, db) = open_db(root.path());
    let (pid1, sid1, tid1, thid1) = seed_session(&db, root.path(), "claude");
    let c_null = create_chain(&db, &pid1, &sid1, &tid1, &thid1);
    assert!(matches!(
        db.try_start_completion_check(&c_null, None)
            .expect("start null"),
        TryStartCheckOutcome::Started(_)
    ));

    let (pid2, sid2, tid2, thid2) = seed_session(&db, root.path(), "claude");
    let c_ident = create_chain(&db, &pid2, &sid2, &tid2, &thid2);
    assert!(matches!(
        db.try_start_completion_check(&c_ident, None)
            .expect("start ident"),
        TryStartCheckOutcome::Started(_)
    ));
    assert!(
        db.set_completion_check_identity(
            &c_ident,
            &StoredCheckProcessIdentity {
                pgid: 88888,
                boot_id: "boot-old".to_string(),
                leader_lstart: "Tue Dec 22 00:00:00 2026".to_string(),
                restore_generation: String::new(),
            },
        )
        .expect("set ident")
    );

    let report = db
        .reconcile_completion_checks_on_boot(true)
        .expect("boot reconcile");
    assert!(report.pending_chains.iter().any(|c| c.id == c_null));
    assert!(report.orphan_chains.iter().any(|c| c.id == c_ident));

    let kept = db
        .get_completion_check_chain(&c_ident)
        .expect("get kept")
        .expect("some");
    assert_eq!(kept.check_pgid, Some(88888));

    let usage_sum = db.with_write_tx(|tx| {
        tx.execute(
            "INSERT INTO usage_ledger \
             (session_id, turn_id, thread_id, project_id, provider, model, role, source, turn_kind, input_tokens, output_tokens, ts, updated_at) \
             VALUES (?1, ?2, ?3, ?4, 'claude', 'm', 'agent', 'test', ?5, 10, 20, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
            params![sid1, tid1, thid1, pid1, COMPLETION_CHECK_USAGE_ORIGIN],
        )?;
        Ok(())
    });
    assert!(usage_sum.is_ok(), "{usage_sum:?}");
    let summary = auto_turn_usage(&db, &sid1).expect("summary");
    assert_eq!(summary.turns, 1);
    let totals = summary.totals.expect("known usage");
    assert_eq!(totals.input_tokens, 10);
    assert_eq!(totals.output_tokens, 20);
}

fn auto_turn_usage(db: &DeskDb, session: &str) -> Option<SessionCheckUsageSummary> {
    db.usage_session(session)
        .expect("session usage")
        .completion_checks
}

struct Seed {
    project: String,
    session: String,
    thread: String,
    chain: String,
}

fn finish_turn(db: &DeskDb, session: &str, turn: &str) {
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
            params![session, turn],
        )?;
        tx.execute(
            "UPDATE sessions SET status = 'idle' WHERE id = ?1",
            [session],
        )?;
        Ok(())
    })
    .expect("finish turn");
}

fn seed_chain(db: &DeskDb, root: &Path) -> Seed {
    let (project, session, turn, thread) = seed_session(db, root, "claude");
    finish_turn(db, &session, &turn);
    let chain = create_chain(db, &project, &session, &turn, &thread);
    Seed {
        project,
        session,
        thread,
        chain,
    }
}

fn load(db: &DeskDb, chain_id: &str) -> CompletionCheckChainRecord {
    db.get_completion_check_chain(chain_id)
        .expect("get chain")
        .expect("chain row")
}

fn start_check(db: &DeskDb, chain_id: &str) {
    let outcome = db
        .try_start_completion_check(chain_id, None)
        .expect("start check");
    assert!(
        matches!(outcome, TryStartCheckOutcome::Started(_)),
        "{outcome:?}"
    );
}

fn return_failure(db: &DeskDb, seed: &Seed, returned: i64) -> EnqueueRetryTurnOutcome {
    db.finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
        chain_id: &seed.chain,
        expected_returned_count: returned,
        code_fingerprint: &format!("fp-{returned}"),
        stable_code_fingerprint: None,
        failure_signature: "sig",
        failures: &[sample_failure()],
        prompt: "fix the failure",
        origin_thread_id: &seed.thread,
        origin_elevation_grant: "owner",
    })
    .expect("return failure")
}

fn queue_retry(db: &DeskDb, seed: &Seed, returned: i64) -> String {
    match return_failure(db, seed, returned) {
        EnqueueRetryTurnOutcome::Enqueued {
            auto_turn_id,
            dedup_key,
        } => {
            assert_eq!(
                dedup_key,
                format!("completion_check:{}:{}", seed.chain, returned + 1)
            );
            auto_turn_id
        }
        EnqueueRetryTurnOutcome::Stale => panic!("retry must be queued"),
    }
}

fn start_retry(db: &DeskDb, seed: &Seed, auto_turn_id: &str) {
    let outcome = db
        .try_start_completion_check_auto_turn(&seed.chain, auto_turn_id, AutoTurnGate::Allow)
        .expect("start retry");
    assert!(
        matches!(outcome, TryStartAutoTurnOutcome::Started { .. }),
        "{outcome:?}"
    );
}

fn end_retry(
    db: &DeskDb,
    seed: &Seed,
    auto_turn_id: &str,
    end: AutoTurnEnd<'_>,
) -> CompletionCheckChainRecord {
    finish_turn(db, &seed.session, auto_turn_id);
    db.finish_completion_check_auto_turn(&seed.chain, end, None, &seed.thread)
        .expect("end retry")
        .expect("chain row")
}

fn count_rows(db: &DeskDb, sql: &str, args: [&str; 2]) -> i64 {
    db.with_conn(|conn| Ok(conn.query_row(sql, args, |row| row.get(0))?))
        .expect("count rows")
}

fn turn_and_item_rows(db: &DeskDb, session: &str, turn: &str) -> (i64, i64) {
    (
        count_rows(
            db,
            "SELECT COUNT(*) FROM turns WHERE session_id = ?1 AND id = ?2",
            [session, turn],
        ),
        count_rows(
            db,
            "SELECT COUNT(*) FROM items WHERE session_id = ?1 AND turn_id = ?2",
            [session, turn],
        ),
    )
}

fn identity(pgid: u32) -> StoredCheckProcessIdentity {
    StoredCheckProcessIdentity {
        pgid,
        boot_id: "boot-1".to_string(),
        leader_lstart: "Tue Dec 22 00:00:00 2026".to_string(),
        restore_generation: String::new(),
    }
}

#[test]
fn k1_returns_at_most_three_failures_and_rejects_stale_counts() {
    let root = TempDirGuard::new("k1");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    let mut auto_turns = Vec::new();
    for returned in 0..COMPLETION_CHECK_MAX_RETURNS {
        start_check(&db, &seed.chain);
        assert_eq!(
            return_failure(&db, &seed, (returned + 1) % COMPLETION_CHECK_MAX_RETURNS),
            EnqueueRetryTurnOutcome::Stale,
            "a count that does not match the stored count must not queue a turn"
        );
        let auto_turn = queue_retry(&db, &seed, returned);
        start_retry(&db, &seed, &auto_turn);
        let moved = end_retry(
            &db,
            &seed,
            &auto_turn,
            AutoTurnEnd::Changed {
                code_fingerprint: &format!("fp-after-{returned}"),
            },
        );
        assert_eq!(moved.state, STATE_CHECK_PENDING);
        assert_eq!(moved.returned_count, returned + 1);
        auto_turns.push(auto_turn);
    }
    start_check(&db, &seed.chain);
    let fourth = db.finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
        chain_id: &seed.chain,
        expected_returned_count: COMPLETION_CHECK_MAX_RETURNS,
        code_fingerprint: "fp-4",
        stable_code_fingerprint: None,
        failure_signature: "sig",
        failures: &[sample_failure()],
        prompt: "fix the failure",
        origin_thread_id: &seed.thread,
        origin_elevation_grant: "owner",
    });
    assert!(
        fourth.is_err(),
        "a fourth return must be refused: {fourth:?}"
    );
    let at_cap = load(&db, &seed.chain);
    assert_eq!(at_cap.returned_count, COMPLETION_CHECK_MAX_RETURNS);
    assert_eq!(at_cap.auto_turn_ids(), auto_turns);
    let closed = db
        .finish_completion_check_close(
            &seed.chain,
            COMPLETION_CHECK_MAX_RETURNS,
            CompletionCheckClose::failed(REASON_LIMIT_REACHED, &[sample_failure()]),
        )
        .expect("close")
        .expect("chain row");
    assert_eq!(closed.reason.as_deref(), Some(REASON_LIMIT_REACHED));
    let item = build_completion_check_item_json(&closed);
    assert_eq!(item["autoTurnIds"], json!(auto_turns));
    assert_eq!(item["returnedCount"], COMPLETION_CHECK_MAX_RETURNS);
}

#[test]
fn k2_restart_keeps_the_returned_count_and_never_resends_the_same_failure() {
    let root = TempDirGuard::new("k2");
    let (data_dir, db) = open_db(root.path());
    let waiting = seed_chain(&db, root.path());
    let running = seed_chain(&db, root.path());
    let stopped_running = seed_chain(&db, root.path());
    start_check(&db, &waiting.chain);
    let waiting_turn = queue_retry(&db, &waiting, 0);
    for seed in [&running, &stopped_running] {
        start_check(&db, &seed.chain);
        let auto_turn = queue_retry(&db, seed, 0);
        start_retry(&db, seed, &auto_turn);
    }
    db.update_project(&stopped_running.project, &json!({ "killSwitch": true }))
        .expect("kill switch");
    let before = load(&db, &waiting.chain);
    drop(db);

    let reopened = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen");
    let report = reopened
        .reconcile_completion_checks_on_boot(true)
        .expect("boot");
    assert_eq!(report.queued_recoveries.len(), 1);
    assert_eq!(report.queued_recoveries[0].turn_id, waiting_turn);
    let after = load(&reopened, &waiting.chain);
    assert_eq!(after.state, STATE_RETRY_QUEUED);
    assert_eq!(after.returned_count, 1);
    assert_eq!(after.auto_turn_ids(), vec![waiting_turn]);
    assert_eq!(
        after.last_return_failure_signature,
        before.last_return_failure_signature
    );
    assert_eq!(
        after.last_return_code_fingerprint,
        before.last_return_code_fingerprint
    );
    for seed in [&running, &stopped_running] {
        let closed = load(&reopened, &seed.chain);
        assert_eq!(closed.state, STATE_REPORTED);
        assert_eq!(closed.status.as_deref(), Some(STATUS_FAILED));
        assert_eq!(closed.reason.as_deref(), Some(REASON_INTERRUPTED));
        assert_eq!(closed.stop_detail, None);
        assert_eq!(closed.returned_count, 1);
    }
    let again = reopened
        .reconcile_completion_checks_on_boot(true)
        .expect("second boot");
    assert_eq!(again.queued_recoveries.len(), 1);
    assert_eq!(load(&reopened, &waiting.chain).returned_count, 1);

    let _ = reopened
        .reconcile_completion_checks_on_boot(false)
        .expect("boot with the feature off");
    let off = load(&reopened, &waiting.chain);
    assert_eq!(off.stopped_by.as_deref(), Some(STOP_FEATURE_DISABLED));
    let on_again = reopened
        .reconcile_completion_checks_on_boot(true)
        .expect("boot with the feature on again");
    assert!(on_again.pending_chains.is_empty());
    assert!(on_again.queued_recoveries.is_empty());
}

type StopEvent = (&'static str, &'static str, bool, fn(&DeskDb, &Path, &Seed));

fn stop_events() -> Vec<StopEvent> {
    vec![
        ("user message", STOP_USER_MESSAGE, false, |db, _, seed| {
            db.append_session_turn_message(
                &seed.session,
                "messages",
                &json!({ "text": "new request", "whenBusy": "queue" }),
                TurnOrigin::Owner,
            )
            .expect("user message");
        }),
        ("interrupt", STOP_CANCEL, true, |db, _, seed| {
            db.append_session_turn_message(
                &seed.session,
                "interrupt",
                &json!({}),
                TurnOrigin::Owner,
            )
            .expect("interrupt");
        }),
        ("archive", STOP_CANCEL, true, |db, _, seed| {
            db.set_session_archived(&seed.session, true)
                .expect("archive");
        }),
        ("estop", STOP_ESTOP, true, |db, _, _| {
            db.set_estop_with_expired_approvals(true).expect("estop on");
            db.set_estop_with_expired_approvals(false)
                .expect("estop off");
        }),
        ("plain estop", STOP_ESTOP, true, |db, _, _| {
            db.set_estop(true).expect("estop on");
            db.set_estop(false).expect("estop off");
        }),
        (
            "project update",
            STOP_PROJECT_PAUSED,
            false,
            |db, _, seed| {
                db.update_project(&seed.project, &json!({ "killSwitch": true }))
                    .expect("project update");
            },
        ),
        (
            "project kill switch",
            STOP_PROJECT_PAUSED,
            false,
            |db, _, seed| {
                db.set_project_kill_switch(&seed.project, true)
                    .expect("kill switch");
            },
        ),
        (
            "provider disabled",
            STOP_PROVIDER_DISABLED,
            false,
            |db, data_dir, _| {
                for disabled in [json!(["claude"]), json!([])] {
                    db.patch_settings_json(
                        data_dir,
                        &json!({ "providers": { "disabled": disabled } }),
                    )
                    .expect("provider setting");
                }
            },
        ),
        (
            "approval changed",
            STOP_APPROVAL_CHANGED,
            false,
            |db, data_dir, seed| {
                db.save_project_completion_checks(data_dir, &seed.project, false, None)
                    .expect("approval");
            },
        ),
    ]
}

fn seed_approved_chain(db: &DeskDb, data_dir: &Path, root: &Path) -> Seed {
    let (project, session, turn, thread) = seed_session(db, root, "claude");
    finish_turn(db, &session, &turn);
    db.save_project_completion_checks(data_dir, &project, true, Some(&"a".repeat(64)))
        .expect("approve");
    let chain = create_chain(db, &project, &session, &turn, &thread);
    Seed {
        project,
        session,
        thread,
        chain,
    }
}

#[test]
fn s1_every_stop_event_deletes_the_waiting_retry_turn() {
    let root = TempDirGuard::new("s1-queued");
    let (data_dir, db) = open_db(root.path());
    for (name, stopped_by, _, stop) in stop_events() {
        let seed = seed_approved_chain(&db, &data_dir, root.path());
        start_check(&db, &seed.chain);
        let auto_turn = queue_retry(&db, &seed, 0);
        assert_eq!(
            turn_and_item_rows(&db, &seed.session, &auto_turn),
            (1, 1),
            "{name}"
        );
        stop(&db, &data_dir, &seed);
        let closed = load(&db, &seed.chain);
        assert_eq!(closed.state, STATE_REPORTED, "{name}");
        assert_eq!(closed.status.as_deref(), Some(STATUS_FAILED), "{name}");
        assert_eq!(closed.reason.as_deref(), Some(REASON_STOPPED), "{name}");
        assert_eq!(closed.stopped_by.as_deref(), Some(stopped_by), "{name}");
        assert_eq!(
            turn_and_item_rows(&db, &seed.session, &auto_turn),
            (0, 0),
            "{name} must delete the waiting turn"
        );
        assert_eq!(
            db.try_start_completion_check_auto_turn(&seed.chain, &auto_turn, AutoTurnGate::Allow)
                .expect("late start"),
            TryStartAutoTurnOutcome::Stale,
            "{name}"
        );
    }
}

#[test]
fn s1_every_stop_event_stops_a_chain_that_waits_for_its_check() {
    let root = TempDirGuard::new("s1-pending");
    let (data_dir, db) = open_db(root.path());
    for (name, stopped_by, _, stop) in stop_events() {
        let seed = seed_approved_chain(&db, &data_dir, root.path());
        stop(&db, &data_dir, &seed);
        let closed = load(&db, &seed.chain);
        assert_eq!(closed.state, STATE_REPORTED, "{name}");
        assert_eq!(closed.status.as_deref(), Some(STATUS_NOT_RUN), "{name}");
        assert_eq!(closed.stopped_by.as_deref(), Some(stopped_by), "{name}");
        assert_eq!(
            db.try_start_completion_check(&seed.chain, None)
                .expect("late start"),
            TryStartCheckOutcome::Stale,
            "{name}"
        );
    }
}

#[test]
fn rule_a_a_stopped_check_stays_open_with_its_identity_until_the_server_closes_it() {
    let root = TempDirGuard::new("rule-a");
    let (data_dir, db) = open_db(root.path());
    for (name, stopped_by, _, stop) in stop_events() {
        let seed = seed_approved_chain(&db, &data_dir, root.path());
        start_check(&db, &seed.chain);
        assert!(
            db.set_completion_check_identity(&seed.chain, &identity(43210))
                .expect("identity")
        );
        stop(&db, &data_dir, &seed);
        let stopping = load(&db, &seed.chain);
        assert_eq!(stopping.state, STATE_CHECK_RUNNING, "{name}");
        assert_eq!(stopping.stopped_by.as_deref(), Some(stopped_by), "{name}");
        assert_eq!(
            stopping.stored_process_identity(),
            Some(identity(43210)),
            "{name} must keep the identity until the group is reaped"
        );
        assert!(
            !db.set_completion_check_identity(&seed.chain, &identity(43211))
                .expect("late identity"),
            "{name} must refuse the next command"
        );
        assert_eq!(
            return_failure(&db, &seed, 0),
            EnqueueRetryTurnOutcome::Stale,
            "{name}"
        );
        let closed = db
            .finish_completion_check_close(&seed.chain, 0, CompletionCheckClose::passed())
            .expect("close")
            .expect("chain row");
        assert_eq!(closed.state, STATE_REPORTED, "{name}");
        assert_eq!(closed.status.as_deref(), Some(STATUS_NOT_RUN), "{name}");
        assert_eq!(closed.reason.as_deref(), Some(REASON_STOPPED), "{name}");
        assert_eq!(closed.stopped_by.as_deref(), Some(stopped_by), "{name}");
        assert_eq!(closed.stored_process_identity(), None, "{name}");
    }
}

#[test]
fn s1_a_stop_during_the_retry_turn_prevents_the_next_check() {
    let root = TempDirGuard::new("s1-running");
    let (data_dir, db) = open_db(root.path());
    for (name, stopped_by, closes_now, stop) in stop_events() {
        let seed = seed_approved_chain(&db, &data_dir, root.path());
        start_check(&db, &seed.chain);
        let auto_turn = queue_retry(&db, &seed, 0);
        start_retry(&db, &seed, &auto_turn);
        stop(&db, &data_dir, &seed);
        let stopping = load(&db, &seed.chain);
        assert_eq!(stopping.stopped_by.as_deref(), Some(stopped_by), "{name}");
        let expected_state = if closes_now {
            STATE_REPORTED
        } else {
            STATE_RETRY_RUNNING
        };
        assert_eq!(stopping.state, expected_state, "{name}");
        if !closes_now {
            let closed = end_retry(
                &db,
                &seed,
                &auto_turn,
                AutoTurnEnd::Changed {
                    code_fingerprint: "fp-late",
                },
            );
            assert_eq!(closed.state, STATE_REPORTED, "{name}");
        }
        let closed = load(&db, &seed.chain);
        assert_eq!(closed.status.as_deref(), Some(STATUS_FAILED), "{name}");
        assert_eq!(closed.reason.as_deref(), Some(REASON_STOPPED), "{name}");
        assert_eq!(closed.stopped_by.as_deref(), Some(stopped_by), "{name}");
    }
}

#[test]
fn a_gate_stop_or_an_unwritable_gate_closes_the_waiting_retry() {
    let root = TempDirGuard::new("gate");
    let (_, db) = open_db(root.path());
    let cases = [
        (
            AutoTurnGate::Stop {
                stopped_by: STOP_USAGE_LIMIT,
                stop_detail: Some(STOP_USAGE_LIMIT),
            },
            REASON_STOPPED,
            Some(STOP_USAGE_LIMIT),
        ),
        (
            AutoTurnGate::RetryUnavailable {
                stop_detail: DETAIL_UNATTENDED_WRITE_UNAVAILABLE,
            },
            REASON_RETRY_UNAVAILABLE,
            None,
        ),
    ];
    for (gate, reason, stopped_by) in cases {
        let seed = seed_chain(&db, root.path());
        start_check(&db, &seed.chain);
        let auto_turn = queue_retry(&db, &seed, 0);
        let outcome = db
            .try_start_completion_check_auto_turn(&seed.chain, &auto_turn, gate)
            .expect("gate");
        let TryStartAutoTurnOutcome::Closed(closed) = outcome else {
            panic!("gate must close the chain: {outcome:?}");
        };
        assert_eq!(closed.reason.as_deref(), Some(reason));
        assert_eq!(closed.stopped_by.as_deref(), stopped_by);
        assert_eq!(turn_and_item_rows(&db, &seed.session, &auto_turn), (0, 0));
    }
}

#[test]
fn a_retry_turn_that_changes_nothing_breaks_off_or_cannot_be_measured_ends_the_chain() {
    let root = TempDirGuard::new("turn-end");
    let (_, db) = open_db(root.path());
    for (end, reason) in [
        (AutoTurnEnd::Unchanged, REASON_NO_PROGRESS),
        (AutoTurnEnd::FingerprintUnavailable, REASON_CHECK_ERROR),
        (AutoTurnEnd::NotCompleted, REASON_INTERRUPTED),
    ] {
        let seed = seed_chain(&db, root.path());
        start_check(&db, &seed.chain);
        let auto_turn = queue_retry(&db, &seed, 0);
        start_retry(&db, &seed, &auto_turn);
        let closed = end_retry(&db, &seed, &auto_turn, end);
        assert_eq!(closed.state, STATE_REPORTED);
        assert_eq!(closed.status.as_deref(), Some(STATUS_FAILED));
        assert_eq!(closed.reason.as_deref(), Some(reason));
    }
}

#[test]
fn a_missing_retry_turn_is_reported_as_interrupted() {
    let root = TempDirGuard::new("missing-turn");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    start_check(&db, &seed.chain);
    let auto_turn = queue_retry(&db, &seed, 0);
    db.with_write_tx(|tx| {
        tx.execute(
            "DELETE FROM turns WHERE session_id = ?1 AND id = ?2",
            params![seed.session, auto_turn],
        )?;
        Ok(())
    })
    .expect("delete turn");
    let outcome = db
        .try_start_completion_check_auto_turn(&seed.chain, &auto_turn, AutoTurnGate::Allow)
        .expect("start");
    let TryStartAutoTurnOutcome::Closed(closed) = outcome else {
        panic!("missing turn must close the chain: {outcome:?}");
    };
    assert_eq!(closed.reason.as_deref(), Some(REASON_INTERRUPTED));
    assert_eq!(
        closed.stop_detail.as_deref(),
        Some(DETAIL_QUEUED_TURN_MISSING)
    );
}

#[test]
fn a_chain_without_its_project_or_session_closes_as_a_check_error() {
    let root = TempDirGuard::new("missing-reference");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    start_check(&db, &seed.chain);
    let auto_turn = queue_retry(&db, &seed, 0);
    let closed = db
        .close_completion_check_missing_reference(&seed.chain)
        .expect("close")
        .expect("chain row");
    assert_eq!(closed.state, STATE_REPORTED);
    assert_eq!(closed.reason.as_deref(), Some(REASON_CHECK_ERROR));
    assert_eq!(turn_and_item_rows(&db, &seed.session, &auto_turn), (0, 0));
}

#[test]
fn a_waiting_retry_turn_does_not_make_the_session_busy_or_start_by_a_generic_path() {
    let root = TempDirGuard::new("not-busy");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    start_check(&db, &seed.chain);
    let auto_turn = queue_retry(&db, &seed, 0);
    let taken = db.start_queued_session_turn_checked(
        (&seed.session, &seed.thread, &auto_turn),
        false,
        &std::collections::HashSet::new(),
        false,
        None,
    );
    assert_ne!(
        taken.expect("generic start").0,
        af_desk_db::PreStartTurnOutcome::Ready
    );
    assert!(
        db.is_session_turn_queued(&seed.session, &auto_turn)
            .expect("queued"),
        "a generic start must not take the retry turn"
    );
    assert_eq!(load(&db, &seed.chain).state, STATE_RETRY_QUEUED);
    db.append_session_turn_message(
        &seed.session,
        "messages",
        &json!({ "text": "new request", "whenBusy": "reject" }),
        TurnOrigin::Owner,
    )
    .expect("a waiting retry turn must not reject a user message");
    assert_eq!(
        load(&db, &seed.chain).stopped_by.as_deref(),
        Some(STOP_USER_MESSAGE)
    );
}

#[test]
fn a_started_retry_turn_announces_its_message_and_the_running_session() {
    let root = TempDirGuard::new("retry-events");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    start_check(&db, &seed.chain);
    let is_message = |event: &EventRecord, turn: &str| {
        event.event_type == "agent.item.completed"
            && event.payload["turnId"] == turn
            && event.payload["item"]["kind"] == "user_message"
    };
    let before_queue = db.head_seq().expect("seq");
    let auto_turn = queue_retry(&db, &seed, 0);
    let queued = db.list_events_after(before_queue, 100).expect("events");
    assert!(!queued.iter().any(|event| is_message(event, &auto_turn)));

    let before_start = db.head_seq().expect("seq");
    start_retry(&db, &seed, &auto_turn);
    let started = db.list_events_after(before_start, 100).expect("events");
    let messages: Vec<_> = started
        .iter()
        .filter(|event| is_message(event, &auto_turn))
        .collect();
    assert_eq!(messages.len(), 1, "{started:?}");
    assert_eq!(messages[0].payload["threadId"], seed.thread);
    let input = &messages[0].payload["item"]["input"];
    assert_eq!(input["text"], "fix the failure");
    assert_eq!(input["origin"], COMPLETION_CHECK_USAGE_ORIGIN);
    let session = started
        .iter()
        .find(|event| event.event_type == "session.updated")
        .expect("session.updated");
    assert_eq!(session.payload["session"]["id"], seed.session);
    assert_eq!(session.payload["session"]["status"], "running");
}

#[test]
fn an_automation_pause_does_not_stop_a_chat_check() {
    let root = TempDirGuard::new("automation-pause");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    db.set_project_automation_settings(&seed.project, false)
        .expect("pause automation");
    let chain = load(&db, &seed.chain);
    assert_eq!(chain.state, STATE_CHECK_PENDING);
    assert_eq!(chain.stopped_by, None);
}

#[test]
fn one_project_runs_one_check_at_a_time() {
    let root = TempDirGuard::new("one-check");
    let (_, db) = open_db(root.path());
    let first = seed_chain(&db, root.path());
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": first.project,
                "role": "agent",
                "provider": "claude",
                "purpose": "second session",
                "autonomy": "full",
                "cwd": root.path().display().to_string(),
            }),
            UsageInitiatorKind::Owner,
        )
        .expect("session");
    let turn = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "second" }),
            TurnOrigin::Owner,
        )
        .expect("turn");
    let second = create_chain(
        &db,
        &first.project,
        &session.id,
        turn["turnId"].as_str().expect("turn id"),
        turn["threadId"].as_str().expect("thread id"),
    );
    start_check(&db, &first.chain);
    assert!(
        db.set_completion_check_identity(&first.chain, &identity(43210))
            .expect("identity")
    );
    assert_eq!(
        db.try_start_completion_check(&second, None).expect("busy"),
        TryStartCheckOutcome::Busy
    );
}

#[test]
fn a_stop_on_an_unverified_chain_keeps_the_project_block_and_the_stop_detail() {
    let root = TempDirGuard::new("stopped-blocker");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    start_check(&db, &seed.chain);
    assert!(
        db.set_completion_check_identity(&seed.chain, &identity(43210))
            .expect("identity")
    );
    db.mark_completion_check_unverified(&seed.chain, None)
        .expect("mark");
    let events_before = count_rows(
        &db,
        "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND ?2 = ?2",
        [&seed.session, ""],
    );
    db.mark_completion_check_unverified(&seed.chain, None)
        .expect("mark again");
    assert_eq!(
        count_rows(
            &db,
            "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND ?2 = ?2",
            [&seed.session, ""],
        ),
        events_before,
        "repeating the mark must not emit an event"
    );
    db.update_project(&seed.project, &json!({ "killSwitch": true }))
        .expect("kill switch");
    let closed = load(&db, &seed.chain);
    assert_eq!(closed.state, STATE_REPORTED);
    assert_eq!(closed.stop_detail.as_deref(), Some(STOP_PROJECT_PAUSED));
    assert_eq!(closed.stored_process_identity(), Some(identity(43210)));
    assert!(closed.check_unverified_since.is_some());
    let boot = db.reconcile_completion_checks_on_boot(true).expect("boot");
    assert!(boot.orphan_chains.iter().any(|c| c.id == seed.chain));
}

#[test]
fn settings_patches_cannot_write_or_delete_the_approval() {
    let root = TempDirGuard::new("settings-bypass");
    let (data_dir, db) = open_db(root.path());
    let (pid, _, _, _) = seed_session(&db, root.path(), "claude");
    let hash = "b".repeat(64);
    db.save_project_completion_checks(&data_dir, &pid, true, Some(&hash))
        .expect("save approval");
    for patch in [
        json!({ "projects": { &pid: { "completionChecks": { "enabled": true, "approvedHash": hash } } } }),
        json!({ "projects": { &pid: { "completionChecks": null } } }),
        json!({ "projects": { &pid: null } }),
    ] {
        let err = db
            .patch_settings_json(&data_dir, &patch)
            .expect_err("a settings patch must not touch the approval");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ),
            "{patch}: {err:?}"
        );
    }
    let settings = db
        .patch_settings_json(
            &data_dir,
            &json!({ "projects": { &pid: { "model": "m1" } } }),
        )
        .expect("an unrelated project patch is allowed");
    let kept = read_project_completion_checks_setting(&settings, &pid);
    assert!(kept.enabled);
    assert_eq!(kept.approved_hash.as_deref(), Some(hash.as_str()));
}

#[test]
fn the_approved_hash_covers_the_source_the_command_and_the_effective_timeout() {
    let spec = |timeout_sec| {
        vec![ProjectCheckConfig::Spec(ProjectCheckSpec {
            command: "echo ok".to_string(),
            timeout_sec,
        })]
    };
    let plain = vec![ProjectCheckConfig::Command("echo ok".to_string())];
    let source = ".codeden/project.json";
    let hash = compute_commands_hash(source, &plain);
    assert_eq!(hash.len(), 64);
    assert_eq!(hash, compute_commands_hash(source, &spec(Some(600))));
    assert_ne!(hash, compute_commands_hash(source, &spec(Some(601))));
    assert_ne!(
        hash,
        compute_commands_hash(".agentflow/project.json", &plain)
    );
    assert_ne!(
        hash,
        compute_commands_hash(
            source,
            &[ProjectCheckConfig::Command("echo ok2".to_string())]
        )
    );
}

const CHAIN_MIGRATION: &str = "20261223030000_completion_check_chains";

fn copy_migrations_without_chains(dest: &Path) {
    for entry in fs::read_dir(af_desk_db::test_support::migrations_dir()).expect("migrations") {
        let entry = entry.expect("migration entry");
        let from = entry.path().join("migration.sql");
        if entry.file_name() == CHAIN_MIGRATION || !from.is_file() {
            continue;
        }
        let to = dest.join(entry.file_name());
        fs::create_dir_all(&to).expect("migration dir");
        fs::copy(from, to.join("migration.sql")).expect("copy migration");
    }
}

fn other_schema(db: &DeskDb) -> Vec<(String, String)> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT name, COALESCE(sql, '') FROM sqlite_master \
             WHERE name NOT LIKE 'completion_check_chains%' AND name NOT LIKE 'sqlite_%' \
             ORDER BY name",
        )?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("schema")
}

fn chain_tables(db: &DeskDb) -> i64 {
    count_rows(
        db,
        "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1 AND type = ?2",
        ["completion_check_chains", "table"],
    )
}

#[test]
fn an_old_database_upgrades_and_rolls_back_without_touching_other_data() {
    let root = TempDirGuard::new("upgrade");
    let old_migrations = root.path().join("old-migrations");
    copy_migrations_without_chains(&old_migrations);
    let new_migrations = af_desk_db::test_support::migrations_dir();
    let path = root.path().join("agentflow.db");

    let old = DeskDb::open(&path, Some(&old_migrations)).expect("open old database");
    let (project, session, turn, thread) = seed_session(&old, root.path(), "claude");
    assert_eq!(chain_tables(&old), 0);
    let schema = other_schema(&old);
    let turns = old.list_turns(&session).expect("turns").len();
    drop(old);

    let upgraded = DeskDb::open(&path, Some(&new_migrations)).expect("upgrade");
    assert_eq!(chain_tables(&upgraded), 1);
    assert_eq!(other_schema(&upgraded), schema);
    assert_eq!(upgraded.list_turns(&session).expect("turns").len(), turns);
    finish_turn(&upgraded, &session, &turn);
    create_chain(&upgraded, &project, &session, &turn, &thread);
    upgraded
        .with_write_tx(|tx| {
            tx.execute_batch("DROP TABLE completion_check_chains;")?;
            tx.execute(
                "DELETE FROM __drizzle_migrations WHERE name = ?1",
                [CHAIN_MIGRATION],
            )?;
            Ok(())
        })
        .expect("roll back");
    drop(upgraded);

    let rolled_back = DeskDb::open(&path, Some(&old_migrations)).expect("reopen old version");
    assert_eq!(chain_tables(&rolled_back), 0);
    assert_eq!(other_schema(&rolled_back), schema);
    assert_eq!(
        rolled_back.list_turns(&session).expect("turns").len(),
        turns
    );
    rolled_back
        .append_session_turn_message(
            &session,
            "messages",
            &json!({ "text": "still works" }),
            TurnOrigin::Owner,
        )
        .expect("message without the table");
}

const UNSEEN_PROVIDER: &str = "unseen-local-llm";

fn start_like(db: &DeskDb, source: &str, extra: &Value) -> Result<SessionRecord, DbError> {
    let source = db.get_session(source).expect("source session");
    let mut input = json!({
        "projectId": source.project_id,
        "role": "agent",
        "provider": source.provider,
        "purpose": "another chat",
        "autonomy": "full",
        "cwd": source.cwd,
    });
    for (key, value) in extra.as_object().expect("extra fields") {
        input[key] = value.clone();
    }
    db.create_session(&input, UsageInitiatorKind::Owner)
        .map(|(session, _)| session)
}

fn choice_of(session: &SessionRecord) -> (bool, i64) {
    let SessionRetryChoice {
        until_pass,
        max_returns,
    } = session_retry_choice(session.checks.as_ref());
    (until_pass, max_returns)
}

fn wire_checks(session: &SessionRecord) -> Value {
    serde_json::to_value(session).expect("session json")["checks"].clone()
}

fn is_invalid_choice(result: Result<SessionRecord, DbError>) -> bool {
    matches!(
        result,
        Err(DbError::InvalidInput {
            code: "invalid_session_checks",
            ..
        })
    )
}

fn set_session_column(db: &DeskDb, session: &str, column: &str, value: &str) {
    db.with_write_tx(|tx| {
        tx.execute(
            &format!("UPDATE sessions SET {column} = ?2 WHERE id = ?1"),
            [session, value],
        )?;
        Ok(())
    })
    .expect("update session");
}

#[test]
fn a_chat_may_lower_the_automatic_turns_but_never_raise_them() {
    let root = TempDirGuard::new("choice");
    let (_, db) = open_db(root.path());
    let (_, source, _, _) = seed_session(&db, root.path(), "claude");
    for (extra, expected) in [
        (json!({}), (true, 3)),
        (
            json!({ "untilChecksPass": null, "checkRounds": null }),
            (true, 3),
        ),
        (json!({ "untilChecksPass": true }), (true, 3)),
        (json!({ "untilChecksPass": false }), (false, 3)),
        (json!({ "checkRounds": 1 }), (true, 1)),
        (
            json!({ "untilChecksPass": true, "checkRounds": 3 }),
            (true, 3),
        ),
        (
            json!({ "untilChecksPass": true, "checkRounds": 4 }),
            (true, 3),
        ),
        (
            json!({ "untilChecksPass": true, "checkRounds": 10 }),
            (true, 3),
        ),
    ] {
        let session = start_like(&db, &source, &extra).expect("start");
        assert_eq!(choice_of(&session), expected, "{extra}");
        assert_eq!(wire_checks(&session), Value::Null, "{extra}");
    }

    let sessions = "SELECT COUNT(*) FROM sessions WHERE ?1 = ?1 AND ?2 = ?2";
    let before = count_rows(&db, sessions, ["", ""]);
    let changed = start_like(
        &db,
        &source,
        &json!({ "untilChecksPass": false, "checkRounds": 2 }),
    )
    .expect("start");
    for wrong in [
        json!({ "untilChecksPass": "yes" }),
        json!({ "untilChecksPass": 1 }),
        json!({ "checkRounds": 0 }),
        json!({ "checkRounds": 11 }),
        json!({ "checkRounds": 1.5 }),
        json!({ "checkRounds": "2" }),
    ] {
        assert!(
            is_invalid_choice(start_like(&db, &source, &wrong)),
            "{wrong}"
        );
        let patched = db.update_session(&changed.id, &wrong).map(|(s, _)| s);
        assert!(is_invalid_choice(patched), "{wrong}");
    }
    assert_eq!(count_rows(&db, sessions, ["", ""]), before + 1);
    let kept = db.get_session(&changed.id).expect("session");
    assert_eq!(choice_of(&kept), (false, 2));

    let (patched, _) = db
        .update_session(&changed.id, &json!({ "untilChecksPass": true }))
        .expect("patch");
    assert_eq!(choice_of(&patched), (true, 2));
    let (renamed, _) = db
        .update_session(&changed.id, &json!({ "title": "renamed" }))
        .expect("patch");
    assert_eq!(choice_of(&renamed), (true, 2));
}

#[test]
fn a_damaged_choice_returns_no_failure_to_the_agent() {
    for (stored, expected) in [
        (json!("broken"), (false, 1)),
        (json!({}), (false, 1)),
        (json!({ "untilPass": true }), (true, 1)),
        (json!({ "untilPass": true, "maxRounds": 99 }), (true, 3)),
        (json!({ "untilPass": "true", "maxRounds": -1 }), (false, 1)),
    ] {
        let choice = session_retry_choice(Some(&stored));
        assert_eq!(
            (choice.until_pass, choice.max_returns),
            expected,
            "{stored}"
        );
    }

    let root = TempDirGuard::new("damaged");
    let (_, db) = open_db(root.path());
    for stored in [r#"{"untilPass":true,"maxRou"#, "", "[]", "7"] {
        let seed = seed_chain(&db, root.path());
        set_session_column(&db, &seed.session, "checks", stored);
        let session = db.get_session(&seed.session).expect("session");
        assert_eq!(choice_of(&session), (false, 1), "{stored}");
        assert_eq!(wire_checks(&session), Value::Null, "{stored}");
        start_check(&db, &seed.chain);
        assert_eq!(result_item(&db, &seed)["maxReturns"], 1, "{stored}");
    }
}

fn result_item(db: &DeskDb, seed: &Seed) -> Value {
    db.with_conn(|conn| {
        let raw: String = conn.query_row(
            "SELECT data FROM items WHERE session_id = ?1 AND id = ?2",
            [&seed.session, &seed.chain],
            |row| row.get(0),
        )?;
        Ok(serde_json::from_str::<Value>(&raw)?)
    })
    .expect("item")
}

#[test]
fn a_fork_starts_with_the_choice_of_its_source() {
    let root = TempDirGuard::new("fork");
    let (_, db) = open_db(root.path());
    let (_, source, _, _) = seed_session(&db, root.path(), "claude");
    let (_, stranger, _, _) = seed_session(&db, root.path(), "claude");
    let origin = json!({ "sessionId": source, "kind": "fork" });
    let earlier = start_like(&db, &source, &json!({ "forkedFrom": origin })).expect("fork");
    db.update_session(
        &source,
        &json!({ "untilChecksPass": false, "checkRounds": 2 }),
    )
    .expect("patch");
    db.show_session_check_commands(&source, &json!([{ "command": "true", "timeoutSec": 30 }]))
        .expect("show");
    let (renamed, _) = db
        .update_session(&earlier.id, &json!({ "title": "renamed" }))
        .expect("patch");
    assert_eq!(renamed.checks, None);

    let fork = start_like(&db, &source, &json!({ "forkedFrom": origin })).expect("fork");
    assert_eq!(choice_of(&fork), (false, 2));
    assert_eq!(wire_checks(&fork), Value::Null);
    let switched = start_like(
        &db,
        &source,
        &json!({ "forkedFrom": origin, "untilChecksPass": true }),
    )
    .expect("fork");
    assert_eq!(choice_of(&switched), (true, 2));
    let elsewhere = start_like(&db, &stranger, &json!({ "forkedFrom": origin })).expect("fork");
    assert_eq!(choice_of(&elsewhere), (true, 3));
}

#[test]
fn chats_show_the_check_commands_only_while_they_are_approved() {
    let root = TempDirGuard::new("shown");
    let (_, db) = open_db(root.path());
    let (project, source, _, _) = seed_session(&db, root.path(), "claude");
    let commands = json!([{ "command": "pnpm test", "timeoutSec": 600 }]);
    let updates = |session: &str| {
        count_rows(
            &db,
            "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = ?2",
            [session, "session.updated"],
        )
    };
    for provider in ["claude", "codex", "agy", UNSEEN_PROVIDER] {
        let chat = start_like(&db, &source, &json!({ "untilChecksPass": false })).expect("start");
        set_session_column(&db, &chat.id, "provider", provider);
        let (chosen, _) = db
            .update_session(&chat.id, &json!({ "checkRounds": 2 }))
            .expect("patch");
        assert_eq!(choice_of(&chosen), (false, 2), "{provider}");
        let before = updates(&chat.id);

        let shown = db
            .show_session_check_commands(&chat.id, &commands)
            .expect("show");
        assert_eq!(
            wire_checks(&shown),
            json!({ "commands": commands, "untilPass": false, "maxRounds": 2 }),
            "{provider}"
        );
        assert_eq!(updates(&chat.id), before + 1, "{provider}");
        db.show_session_check_commands(&chat.id, &commands)
            .expect("show again");
        assert_eq!(updates(&chat.id), before + 1, "{provider}");

        db.show_project_check_commands(Some(&project), &json!([]))
            .expect("hide");
        let hidden = db.get_session(&chat.id).expect("session");
        assert_eq!(wire_checks(&hidden), Value::Null, "{provider}");
        assert_eq!(choice_of(&hidden), (false, 2), "{provider}");
        assert_eq!(updates(&chat.id), before + 2, "{provider}");
    }

    let other_runner = start_like(&db, &source, &json!({})).expect("start");
    set_session_column(
        &db,
        &other_runner.id,
        "started_by",
        r#"{"kind":"automation"}"#,
    );
    let (_, elsewhere, _, _) = seed_session(&db, root.path(), "claude");
    db.show_project_check_commands(Some(&project), &commands)
        .expect("show");
    assert_eq!(
        wire_checks(&db.get_session(&source).expect("session"))["commands"],
        commands
    );
    for untouched in [&other_runner.id, &elsewhere] {
        let session = db.get_session(untouched).expect("session");
        assert_eq!(session.checks, None);
    }
    db.set_session_archived(&source, true).expect("archive");
    db.show_project_check_commands(None, &json!([]))
        .expect("hide everywhere");
    let hidden = db.get_session(&source).expect("session");
    assert_eq!(wire_checks(&hidden), Value::Null);
}

#[test]
fn the_result_item_reports_the_turns_the_chat_allows() {
    let root = TempDirGuard::new("item");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    let stored_item = || result_item(&db, &seed);
    let set_rounds = |rounds: i64| {
        db.update_session(&seed.session, &json!({ "checkRounds": rounds }))
            .expect("patch");
    };
    start_check(&db, &seed.chain);
    assert_eq!(stored_item()["maxReturns"], 3);
    set_rounds(2);
    let first = queue_retry(&db, &seed, 0);
    assert_eq!(stored_item()["maxReturns"], 2);
    start_retry(&db, &seed, &first);
    end_retry(
        &db,
        &seed,
        &first,
        AutoTurnEnd::Changed {
            code_fingerprint: "fp-after-0",
        },
    );
    start_check(&db, &seed.chain);
    let second = queue_retry(&db, &seed, 1);
    set_rounds(1);
    start_retry(&db, &seed, &second);
    let item = stored_item();
    assert_eq!(item["returnedCount"], 2, "{item}");
    assert_eq!(item["maxReturns"], 2, "{item}");
}

#[test]
fn auto_turn_usage_says_unknown_instead_of_zero() {
    assert_auto_turn_usage("codex", "gpt-5.4", (0.4, 0));
    assert_auto_turn_usage(UNSEEN_PROVIDER, "local-model", (0.0, 1));
}

fn assert_auto_turn_usage(provider: &str, model: &str, (cost, unpriced): (f64, i64)) {
    let root = TempDirGuard::new("auto-usage");
    let (_, db) = open_db(root.path());
    let seed = seed_chain(&db, root.path());
    set_session_column(&db, &seed.session, "provider", provider);
    let record = |turn: &str, kind: Option<&str>| {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: seed.session.clone(),
            turn_id: turn.to_string(),
            thread_id: format!("th-{turn}"),
            project_id: Some(seed.project.clone()),
            provider: provider.to_string(),
            model: model.to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 100_000,
            output_tokens: 10_000,
            ts: Some("2026-12-10T10:00:00Z".to_string()),
            turn_kind: kind.map(ToString::to_string),
            usage_observed: true,
            ..Default::default()
        })
        .expect("record usage");
    };
    let wire =
        || serde_json::to_value(db.usage_session(&seed.session).expect("usage")).expect("json");

    record("t-user", None);
    assert!(wire().get("completionChecks").is_none());
    start_check(&db, &seed.chain);
    let first = queue_retry(&db, &seed, 0);
    assert!(wire().get("completionChecks").is_none());

    start_retry(&db, &seed, &first);
    assert_eq!(
        wire()["completionChecks"],
        json!({ "turns": 1, "unknownTurns": 1, "usageStatus": "unknown", "totals": null })
    );

    record(&first, Some(COMPLETION_CHECK_USAGE_ORIGIN));
    let known = wire();
    assert_eq!(known["completionChecks"]["turns"], 1, "{known}");
    assert_eq!(known["completionChecks"]["unknownTurns"], 0, "{known}");
    assert_eq!(known["completionChecks"]["usageStatus"], "observed");
    let totals = &known["completionChecks"]["totals"];
    assert_eq!(totals["inputTokens"], 100_000, "{known}");
    assert_eq!(totals["outputTokens"], 10_000, "{known}");
    assert_eq!(totals["estimatedCostUsd"], cost, "{known}");
    assert_eq!(totals["unpricedTurns"], unpriced, "{known}");
    assert_eq!(known["totals"]["turns"], 2, "{known}");

    end_retry(
        &db,
        &seed,
        &first,
        AutoTurnEnd::Changed {
            code_fingerprint: "fp-after-0",
        },
    );
    start_check(&db, &seed.chain);
    let second = queue_retry(&db, &seed, 1);
    start_retry(&db, &seed, &second);
    let partial = auto_turn_usage(&db, &seed.session).expect("auto turn usage");
    assert_eq!((partial.turns, partial.unknown_turns), (2, 1));
    assert_eq!(partial.usage_status, "partial");
    assert_eq!(partial.totals.expect("known part").input_tokens, 100_000);

    let on = |day: &str| {
        db.usage_session_in_range(&seed.session, Some(day), Some(day), 0)
            .expect("usage in range")
            .completion_checks
    };
    let one_day = on("2026-12-10").expect("auto turn usage");
    assert_eq!((one_day.turns, one_day.unknown_turns), (1, 0));
    assert!(on("2026-12-09").is_none());
}

#[test]
fn save_project_completion_checks_enforces_install_origin_and_rollback_boundaries() {
    use af_desk_db::settings::{
        EffectiveSessionsLimitPolicy, LimitResumeMode, try_read_persisted_settings_json,
    };

    let hash = "c".repeat(64);

    let root_unknown = TempDirGuard::new("cc-unknown-origin");
    let data_unknown = root_unknown.path().join("data");
    fs::create_dir_all(&data_unknown).expect("data dir");
    let db_unknown = DeskDb::open_without_install_origin_init(
        &data_unknown.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db without origin");
    let err = db_unknown
        .save_project_completion_checks(&data_unknown, "proj-unknown", true, Some(&hash))
        .expect_err("unknown origin must block saving completion checks");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "install_origin_unknown",
            ..
        }
    ));
    assert!(!data_unknown.join("settings.json").exists());

    let root_rb = TempDirGuard::new("cc-pending-rollback");
    let (data_rb, db_rb) = open_db(root_rb.path());
    db_rb
        .execute_legacy_server_rollback(&data_rb)
        .expect("prepare rollback");
    let rb_snapshot = fs::read(data_rb.join("settings.json")).expect("rollback snapshot");
    let err = db_rb
        .save_project_completion_checks(&data_rb, "proj-rb", true, Some(&hash))
        .expect_err("pending rollback must block saving completion checks");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "rollback_reconciliation_required",
            ..
        }
    ));
    assert_eq!(
        fs::read(data_rb.join("settings.json")).expect("read unchanged"),
        rb_snapshot
    );

    let root_new = TempDirGuard::new("cc-new-install");
    let (data_new, db_new) = open_db(root_new.path());
    db_new
        .save_project_completion_checks(&data_new, "proj-new", true, Some(&hash))
        .expect("save on verified new install");
    let persisted_new = try_read_persisted_settings_json(&data_new).expect("read new settings");
    assert_eq!(
        persisted_new["sessions"]["limitResumeMode"],
        json!("notify")
    );
    assert_eq!(
        db_new.resolve_effective_sessions_limit_policy(&data_new),
        EffectiveSessionsLimitPolicy::Active {
            auto_retry: true,
            limit_resume_mode: LimitResumeMode::Notify,
            explicit_limit_resume_mode: true,
        }
    );

    let root_existing = TempDirGuard::new("cc-existing-install");
    let data_existing = root_existing.path().join("data");
    fs::create_dir_all(&data_existing).expect("data dir");
    fs::write(
        data_existing.join("settings.json"),
        json!({
            "version": 1,
            "sessions": { "autoRetry": false }
        })
        .to_string(),
    )
    .expect("seed existing settings");
    let db_existing = DeskDb::open(
        &data_existing.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open existing db");
    db_existing
        .save_project_completion_checks(&data_existing, "proj-existing", true, Some(&hash))
        .expect("save on verified existing install");
    let persisted_existing =
        try_read_persisted_settings_json(&data_existing).expect("read existing settings");
    assert_eq!(persisted_existing["sessions"]["autoRetry"], json!(false));
    assert!(
        persisted_existing["sessions"]
            .get("limitResumeMode")
            .is_none()
    );
    assert_eq!(
        db_existing.resolve_effective_sessions_limit_policy(&data_existing),
        EffectiveSessionsLimitPolicy::Active {
            auto_retry: false,
            limit_resume_mode: LimitResumeMode::Manual,
            explicit_limit_resume_mode: false,
        }
    );
}
