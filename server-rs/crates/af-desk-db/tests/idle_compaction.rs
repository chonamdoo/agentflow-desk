#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use af_desk_db::idle_compaction::{
    IDLE_COMPACTION_REASON, IdleCompactionPolicy, IdleCompactionQuery, IdleCompactionStatus,
    IdleCompactionVerdict as Verdict, ONE_HOUR_CACHE_LIFETIME_MS,
    defer_idle_summary_to_account_change, read_idle_compaction_policy,
    read_idle_compaction_policy_from_settings,
};
use af_desk_db::migrate::{DbError, DeskDb};
use af_desk_db::rusqlite::params;
use af_desk_db::session_tool_approvals::{
    CreateSessionToolApprovalInput, ToolApprovalRiskLevel, compute_tool_action_hash,
};
use af_desk_db::settings::{default_settings_json, try_read_settings_json};
use af_desk_db::write_usage::RecordTurnUsageInput;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};

const SID: &str = "s-idle";
const LAST_TURN: &str = "t-1";
const NEXT_TURN: &str = "t-2";
const WINDOW: i64 = 200_000;
const LAST_ACTIVITY: &str = "2026-12-22T10:00:00.000Z";

fn at(offset_ms: i64) -> String {
    let base = DateTime::parse_from_rfc3339(LAST_ACTIVITY)
        .expect("parse base")
        .timestamp_millis();
    DateTime::<Utc>::from_timestamp_millis(base + offset_ms)
        .expect("timestamp")
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn ms(raw: &str) -> i64 {
    DateTime::parse_from_rfc3339(raw)
        .expect("parse")
        .timestamp_millis()
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "af-idle-compaction-{label}-{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct Seed {
    provider: &'static str,
    context_tokens: i64,
    cache_write_5m: i64,
    cache_write_1h: i64,
}

impl Default for Seed {
    fn default() -> Self {
        Self {
            provider: "claude",
            context_tokens: 100_000,
            cache_write_5m: 0,
            cache_write_1h: 4_000,
        }
    }
}

fn exec(db: &DeskDb, sql: &str, values: &[&str]) {
    db.with_conn(|conn| {
        conn.execute(sql, af_desk_db::rusqlite::params_from_iter(values))?;
        Ok(())
    })
    .expect("exec setup sql");
}

fn insert_session(db: &DeskDb, id: &str, provider: &str, parent: Option<&str>) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, role, parent_session_id, started_by, purpose, work_key, scope,
                provider, model, autonomy, status, cwd, resume_token, created_at, updated_at)
             VALUES (?1, 'worker', ?2, '{\"kind\":\"user\"}', 'p', ?1, '{}', ?3,
                'claude-sonnet-4-6', 'auto', 'idle', '/tmp', 'resume-1', ?4, ?4)",
            params![id, parent, provider, LAST_ACTIVITY],
        )?;
        Ok(())
    })
    .expect("insert session");
}

fn insert_turn(db: &DeskDb, session_id: &str, id: &str, status: &str, completed: Option<&str>) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
             VALUES (?1, ?2, 'root', ?3, ?4, ?5)",
            params![session_id, id, status, at(-60_000), completed],
        )?;
        Ok(())
    })
    .expect("insert turn");
}

fn seed(input: Seed) -> DeskDb {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    insert_session(&db, SID, input.provider, None);
    insert_turn(&db, SID, LAST_TURN, "completed", Some(LAST_ACTIVITY));
    db.record_turn_usage(RecordTurnUsageInput {
        session_id: SID.to_string(),
        turn_id: LAST_TURN.to_string(),
        thread_id: "root".to_string(),
        provider: input.provider.to_string(),
        model: "claude-sonnet-4-6".to_string(),
        role: "worker".to_string(),
        source: "user".to_string(),
        input_tokens: 10,
        output_tokens: 10,
        cache_write_tokens: input.cache_write_5m + input.cache_write_1h,
        cache_write_5m_tokens: Some(input.cache_write_5m),
        cache_write_1h_tokens: Some(input.cache_write_1h),
        last_context_tokens: Some(input.context_tokens),
        usage_observed: true,
        ts: Some(LAST_ACTIVITY.to_string()),
        ..Default::default()
    })
    .expect("record usage");
    db
}

fn status_at(db: &DeskDb, idle_ms: i64, window: Option<i64>) -> IdleCompactionStatus {
    db.evaluate_idle_compaction(
        IdleCompactionPolicy {
            min_used_percent: 50,
        },
        IdleCompactionQuery {
            session_id: SID,
            exclude_turn_id: Some(NEXT_TURN),
            context_window_tokens: window,
            now_ms: ms(LAST_ACTIVITY) + idle_ms,
        },
    )
    .expect("evaluate")
}

fn verdict_when_expired(db: &DeskDb) -> Verdict {
    status_at(db, ONE_HOUR_CACHE_LIFETIME_MS, Some(WINDOW)).verdict
}

#[test]
fn used_percent_boundary_is_inclusive() {
    let below = seed(Seed {
        context_tokens: 99_999,
        ..Default::default()
    });
    assert_eq!(verdict_when_expired(&below), Verdict::BelowMinUsage);
    let exact = seed(Seed::default());
    let status = status_at(&exact, ONE_HOUR_CACHE_LIFETIME_MS, Some(WINDOW));
    assert_eq!(status.verdict, Verdict::Ready);
    assert_eq!(status.min_used_tokens, Some(100_000));
    assert_eq!(status.used_tokens, Some(100_000));
}

#[test]
fn cache_lifetime_boundary_is_one_hour_after_last_recorded_activity() {
    let db = seed(Seed::default());
    let verdict = |idle| status_at(&db, idle, Some(WINDOW)).verdict;
    assert_eq!(verdict(ONE_HOUR_CACHE_LIFETIME_MS - 1), Verdict::CacheAlive);
    assert_eq!(verdict(ONE_HOUR_CACHE_LIFETIME_MS), Verdict::Ready);
    assert_eq!(verdict(-5_000), Verdict::CacheAlive);

    exec(
        &db,
        "UPDATE usage_ledger SET updated_at = ?1 WHERE session_id = ?2",
        &[&at(1_000), SID],
    );
    assert_eq!(verdict(ONE_HOUR_CACHE_LIFETIME_MS), Verdict::CacheAlive);
    assert_eq!(verdict(ONE_HOUR_CACHE_LIFETIME_MS + 1_000), Verdict::Ready);
}

#[test]
fn unknown_lifetime_usage_or_window_never_compacts() {
    let year = 365 * 24 * ONE_HOUR_CACHE_LIFETIME_MS;
    let verdict = |input: Seed| status_at(&seed(input), year, Some(WINDOW)).verdict;
    assert_eq!(
        verdict(Seed {
            cache_write_5m: 4_000,
            cache_write_1h: 0,
            ..Default::default()
        }),
        Verdict::CacheLifetimeUnknown
    );
    for provider in ["codex", "agy"] {
        assert_eq!(
            verdict(Seed {
                provider,
                cache_write_1h: 0,
                ..Default::default()
            }),
            Verdict::CacheLifetimeUnknown,
            "{provider}"
        );
    }
    assert_eq!(
        verdict(Seed {
            context_tokens: 0,
            ..Default::default()
        }),
        Verdict::UsageUnknown
    );
    assert_eq!(
        status_at(&seed(Seed::default()), year, None).verdict,
        Verdict::UsageUnknown
    );

    let switched = seed(Seed::default());
    exec(
        &switched,
        "UPDATE sessions SET provider = 'codex' WHERE id = ?1",
        &[SID],
    );
    assert_eq!(
        verdict_when_expired(&switched),
        Verdict::CacheLifetimeUnknown
    );

    let broken_clock = seed(Seed::default());
    exec(
        &broken_clock,
        "UPDATE turns SET completed_at = 'not-a-time' WHERE session_id = ?1",
        &[SID],
    );
    assert_eq!(
        verdict_when_expired(&broken_clock),
        Verdict::CacheLifetimeUnknown
    );

    let no_row = seed(Seed::default());
    exec(
        &no_row,
        "DELETE FROM usage_ledger WHERE session_id = ?1",
        &[SID],
    );
    assert_eq!(verdict_when_expired(&no_row), Verdict::UsageUnknown);
}

#[test]
fn every_provider_is_judged_by_recorded_facts_and_never_by_its_name() {
    for provider in [
        "claude",
        "codex",
        "agy",
        "cursor",
        "grok",
        "unseen-local-llm",
    ] {
        let verdict = |context_tokens, cache_write_1h, window| {
            let db = seed(Seed {
                provider,
                context_tokens,
                cache_write_5m: 0,
                cache_write_1h,
            });
            status_at(&db, ONE_HOUR_CACHE_LIFETIME_MS, window).verdict
        };
        assert_eq!(
            [
                verdict(100_000, 4_000, Some(WINDOW)),
                verdict(99_999, 4_000, Some(WINDOW)),
                verdict(100_000, 0, Some(WINDOW)),
                verdict(0, 4_000, Some(WINDOW)),
                verdict(100_000, 4_000, None),
            ],
            [
                Verdict::Ready,
                Verdict::BelowMinUsage,
                Verdict::CacheLifetimeUnknown,
                Verdict::UsageUnknown,
                Verdict::UsageUnknown,
            ],
            "{provider}"
        );
    }
}

#[test]
fn running_turns_block_but_the_current_and_queued_turns_do_not() {
    for (status, expected) in [
        ("running", Verdict::TurnActive),
        ("starting", Verdict::TurnActive),
        ("waiting", Verdict::TurnActive),
        ("queued", Verdict::Ready),
    ] {
        let db = seed(Seed::default());
        insert_turn(&db, SID, "t-other", status, None);
        assert_eq!(verdict_when_expired(&db), expected, "{status}");
    }
    let current_only = seed(Seed::default());
    insert_turn(&current_only, SID, NEXT_TURN, "running", None);
    assert_eq!(verdict_when_expired(&current_only), Verdict::Ready);

    let with_child = seed(Seed::default());
    insert_session(&with_child, "s-child", "claude", Some(SID));
    assert_eq!(verdict_when_expired(&with_child), Verdict::Ready);
    insert_turn(&with_child, "s-child", "c-1", "running", None);
    assert_eq!(
        verdict_when_expired(&with_child),
        Verdict::ChildSessionActive
    );
}

#[test]
fn unfinished_or_failed_prior_turn_blocks() {
    for status in ["failed", "interrupted", "cancelled"] {
        let db = seed(Seed::default());
        exec(
            &db,
            "UPDATE turns SET status = ?1 WHERE id = ?2",
            &[status, LAST_TURN],
        );
        assert_eq!(
            verdict_when_expired(&db),
            Verdict::PriorTurnUnsettled,
            "{status}"
        );
    }
    let db = seed(Seed::default());
    exec(
        &db,
        "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?1, 'i-1', 'root', ?2, 1, 'tool_call', 'in_progress', '{}', ?3, ?3)",
        &[SID, LAST_TURN, LAST_ACTIVITY],
    );
    assert_eq!(verdict_when_expired(&db), Verdict::PriorTurnUnsettled);
    exec(
        &db,
        "UPDATE items SET status = 'completed' WHERE id = ?1",
        &["i-1"],
    );
    assert_eq!(verdict_when_expired(&db), Verdict::Ready);
}

#[test]
fn pending_tool_approval_blocks_until_expired_or_consumed() {
    let db = seed(Seed::default());
    let input = json!({ "command": "git push" });
    let expires = at(2 * ONE_HOUR_CACHE_LIFETIME_MS);
    db.create_session_tool_approval(&CreateSessionToolApprovalInput {
        approval_id: "ap-1",
        session_id: SID,
        turn_id: LAST_TURN,
        provider: "claude",
        request_id: "r-1",
        tool_name: "Bash",
        tool_input: &input,
        risk_level: ToolApprovalRiskLevel::High,
        action_hash: &compute_tool_action_hash(SID, LAST_TURN, "claude", "r-1", "Bash", &input),
        created_at: LAST_ACTIVITY,
        expires_at: &expires,
    })
    .expect("create approval");
    let set_status = |status: &str| {
        exec(
            &db,
            "UPDATE session_tool_approvals SET status = ?1 WHERE approval_id = 'ap-1'",
            &[status],
        );
    };
    assert_eq!(verdict_when_expired(&db), Verdict::ApprovalPending);
    set_status("approved");
    assert_eq!(verdict_when_expired(&db), Verdict::ApprovalPending);
    set_status("consumed");
    assert_eq!(verdict_when_expired(&db), Verdict::Ready);
    set_status("pending");
    assert_eq!(
        status_at(&db, 2 * ONE_HOUR_CACHE_LIFETIME_MS, Some(WINDOW)).verdict,
        Verdict::Ready
    );
}

#[test]
fn open_approval_and_question_cards_block_until_resolved() {
    for kind in ["approval", "question"] {
        let db = seed(Seed::default());
        exec(
            &db,
            "INSERT INTO inbox_items (id, kind, status, title, session_id, created_at, updated_at)
             VALUES ('in-1', ?1, 'open', 't', ?2, ?3, ?3)",
            &[kind, SID, LAST_ACTIVITY],
        );
        assert_eq!(
            verdict_when_expired(&db),
            Verdict::ApprovalPending,
            "{kind}"
        );
        exec(
            &db,
            "UPDATE inbox_items SET status = 'resolved', resolved_at = ?1 WHERE id = 'in-1'",
            &[LAST_ACTIVITY],
        );
        assert_eq!(verdict_when_expired(&db), Verdict::Ready, "{kind}");
    }
}

#[test]
fn af_bound_delegated_and_tokenless_sessions_are_excluded() {
    let with_update = |sql: &str| {
        let db = seed(Seed::default());
        exec(&db, sql, &[SID]);
        verdict_when_expired(&db)
    };
    assert_eq!(
        with_update("UPDATE sessions SET af_run = 'run-1' WHERE id = ?1"),
        Verdict::AfBound
    );
    assert_eq!(
        with_update(
            "UPDATE sessions SET start_meta = '{\"autoCompactMode\":\"provider\"}' WHERE id = ?1"
        ),
        Verdict::ProviderDelegated
    );
    assert_eq!(
        with_update(
            "UPDATE sessions SET start_meta = '{\"autoCompactThresholdPercent\":80}' WHERE id = ?1"
        ),
        Verdict::Ready
    );
    assert_eq!(
        with_update("UPDATE sessions SET resume_token = NULL WHERE id = ?1"),
        Verdict::NoResumeSession
    );
}

#[test]
fn summary_defers_to_the_usage_threshold_and_reports_the_blocker() {
    let db = seed(Seed::default());
    let ready = status_at(&db, ONE_HOUR_CACHE_LIFETIME_MS, Some(WINDOW));
    let idle_only = ready.into_summary(Some(100_001), 3);
    assert_eq!(idle_only.owner, "user");
    assert_eq!(idle_only.source, "user_idle_setting");
    assert_eq!(idle_only.would_trigger, Some(true));
    assert_eq!(idle_only.blocked_reason, None);
    assert_eq!(idle_only.idle_compact_count, 3);
    assert_eq!(ready.into_summary(None, 3), idle_only);
    assert_eq!(ready.into_summary(Some(0), 3), idle_only);
    let both = ready.into_summary(Some(100_000), 3);
    assert_eq!(both.would_trigger, Some(false));
    assert_eq!(both.blocked_reason.as_deref(), Some("threshold_applies"));
    let alive = status_at(&db, 1, Some(WINDOW)).into_summary(None, 0);
    assert_eq!(alive.would_trigger, Some(false));
    assert_eq!(alive.blocked_reason.as_deref(), Some("cache_alive"));
}

#[test]
fn account_change_replaces_every_reason_except_a_missing_session() {
    let db = seed(Seed::default());
    let summary = |idle_ms, window| status_at(&db, idle_ms, window).into_summary(None, 0);
    let expired = ONE_HOUR_CACHE_LIFETIME_MS;
    for (idle_ms, window) in [(expired, Some(WINDOW)), (1, Some(WINDOW)), (expired, None)] {
        let mut same_account = summary(idle_ms, window);
        defer_idle_summary_to_account_change(&mut same_account, || Ok(false)).expect("same");
        assert_eq!(same_account, summary(idle_ms, window));
        let mut changed = summary(idle_ms, window);
        defer_idle_summary_to_account_change(&mut changed, || Ok(true)).expect("changed");
        assert_eq!(changed.would_trigger, Some(false));
        assert_eq!(changed.blocked_reason.as_deref(), Some("account_changed"));
    }
    exec(
        &db,
        "UPDATE sessions SET resume_token = NULL WHERE id = ?1",
        &[SID],
    );
    let mut missing = summary(expired, Some(WINDOW));
    defer_idle_summary_to_account_change(&mut missing, || panic!("must not look up accounts"))
        .expect("missing");
    assert_eq!(missing.blocked_reason.as_deref(), Some("no_resume_session"));
}

#[test]
fn only_the_last_turn_that_chose_the_host_login_counts_as_host_login() {
    let db = seed(Seed::default());
    let chose = || db.last_turn_chose_host_login(SID).expect("last choice");
    assert!(!chose(), "a turn without a stored message");
    exec(
        &db,
        "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?1, 'm-1', 'root', ?2, 1, 'user_message', 'completed', '{}', ?3, ?3)",
        &[SID, LAST_TURN, LAST_ACTIVITY],
    );
    let choice = |account: Value, subscription_only: bool| {
        json!({ "subscriptionModel": {
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "accountId": account,
            "subscriptionOnly": subscription_only
        } })
    };
    for (data, expected) in [
        (json!({ "text": "no choice" }), false),
        (choice(json!("acc-1"), true), false),
        (choice(Value::Null, false), false),
        (choice(Value::Null, true), true),
    ] {
        exec(
            &db,
            "UPDATE items SET data = ?1 WHERE id = 'm-1'",
            &[&data.to_string()],
        );
        assert_eq!(chose(), expected, "{data}");
    }
    insert_turn(&db, SID, NEXT_TURN, "completed", Some(&at(60_000)));
    assert!(!chose(), "a later turn without a choice");
}

#[test]
fn idle_compaction_is_counted_as_one_desk_compaction_and_old_counts_keep_their_bytes() {
    let db = seed(Seed::default());
    let threshold = db
        .record_session_compaction_event(SID, false, "threshold_exceeded", "user", Some(1), Some(2))
        .expect("threshold event");
    assert_eq!(threshold.idle_compact_count, 0);
    assert!(
        !serde_json::to_string(&threshold)
            .expect("encode")
            .contains("idleCompactCount")
    );
    let idle = db
        .record_session_compaction_event(
            SID,
            false,
            IDLE_COMPACTION_REASON,
            "user",
            Some(100_000),
            Some(120_000),
        )
        .expect("idle event");
    assert_eq!(idle.auto_compact_count, 2);
    assert_eq!(idle.desk_compact_count, 2);
    assert_eq!(idle.provider_compact_count, 0);
    assert_eq!(idle.idle_compact_count, 1);
    let explains = |tokens| {
        db.idle_compaction_explains_context_drop(SID, Some(NEXT_TURN), tokens)
            .expect("explains")
    };
    assert!(explains(Some(120_000)));
    assert!(!explains(Some(119_999)));
    assert!(!explains(None));
}

#[test]
fn policy_is_off_by_default_and_when_values_are_broken() {
    let policy = read_idle_compaction_policy_from_settings;
    let defaults = default_settings_json();
    assert_eq!(defaults["compaction"]["idleCompactEnabled"], json!(false));
    assert_eq!(defaults["compaction"]["idleCompactMinUsedPercent"], 50);
    assert_eq!(policy(&defaults), None);

    let on = json!({ "compaction": { "idleCompactEnabled": true } });
    assert_eq!(policy(&on).map(|p| p.min_used_percent), Some(50));

    for (pct, expected) in [(39, None), (40, Some(40)), (90, Some(90)), (91, None)] {
        let settings = json!({
            "compaction": { "idleCompactEnabled": true, "idleCompactMinUsedPercent": pct }
        });
        assert_eq!(policy(&settings).map(|p| p.min_used_percent), expected);
    }
    for broken in [json!("true"), json!(1)] {
        assert_eq!(
            policy(&json!({ "compaction": { "idleCompactEnabled": broken } })),
            None
        );
    }
}

#[test]
fn settings_patch_validates_persists_and_resets_idle_fields() {
    let dir = temp_dir("settings");
    let db = DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let patch = |body: Value| db.patch_settings_json(&dir, &body);
    let read = || try_read_settings_json(&dir).expect("read")["compaction"].clone();
    let before = read();

    for bad in [
        json!({ "idleCompactMinUsedPercent": 39 }),
        json!({ "idleCompactMinUsedPercent": 91 }),
        json!({ "idleCompactMinUsedPercent": 50.5 }),
        json!({ "idleCompactMinUsedPercent": "50" }),
        json!({ "idleCompactEnabled": "true" }),
        json!({ "idleCompactEnabled": 1 }),
    ] {
        let err = patch(json!({ "compaction": bad.clone() })).expect_err("must reject");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_compaction_threshold",
                    ..
                }
            ),
            "{bad}: {err:?}"
        );
        assert_eq!(read(), before, "{bad}");
    }

    patch(json!({ "compaction": { "idleCompactEnabled": true, "idleCompactMinUsedPercent": 70 } }))
        .expect("enable");
    assert_eq!(
        read_idle_compaction_policy(Some(&dir)).map(|p| p.min_used_percent),
        Some(70)
    );
    patch(json!({ "compaction": { "autoCompactThresholdPercent": 80 } })).expect("threshold");
    patch(json!({ "compaction": { "autoCompactThresholdPercent": null } })).expect("clear");
    assert_eq!(
        read(),
        json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 70 })
    );
    patch(json!({ "compaction": { "idleCompactMinUsedPercent": null } })).expect("reset percent");
    assert_eq!(
        read(),
        json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 50 })
    );
    patch(json!({ "compaction": null })).expect("reset section");
    assert_eq!(read(), before);
    assert_eq!(read_idle_compaction_policy(Some(&dir)), None);

    let mut on_disk: Value =
        serde_json::from_slice(&fs::read(dir.join("settings.json")).expect("read file"))
            .expect("parse file");
    on_disk["compaction"] = json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 5 });
    fs::write(
        dir.join("settings.json"),
        serde_json::to_vec(&on_disk).expect("encode"),
    )
    .expect("write file");
    assert_eq!(read(), before);
    assert_eq!(read_idle_compaction_policy(Some(&dir)), None);
    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn broken_stored_idle_setting_stays_off_when_a_compaction_setting_is_saved() {
    let on_disk = |dir: &std::path::Path| {
        serde_json::from_slice::<Value>(&fs::read(dir.join("settings.json")).expect("read file"))
            .expect("parse file")["compaction"]
            .clone()
    };
    let mut saved = Vec::new();
    for (label, stored, patch) in [
        (
            "threshold only",
            json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 5 }),
            json!({ "autoCompactThresholdPercent": 80 }),
        ),
        (
            "percent only",
            json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 5 }),
            json!({ "idleCompactMinUsedPercent": 60 }),
        ),
        (
            "broken switch",
            json!({ "idleCompactEnabled": "yes", "idleCompactMinUsedPercent": 70 }),
            json!({ "autoCompactThresholdPercent": 80 }),
        ),
        (
            "turned on by the user",
            json!({ "idleCompactEnabled": true, "idleCompactMinUsedPercent": 5 }),
            json!({ "idleCompactEnabled": true }),
        ),
    ] {
        let dir = temp_dir("broken");
        let db = DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        fs::write(
            dir.join("settings.json"),
            json!({ "compaction": stored }).to_string(),
        )
        .expect("write file");
        let shown = try_read_settings_json(&dir).expect("read")["compaction"].clone();
        assert_eq!(
            shown,
            json!({ "idleCompactEnabled": false, "idleCompactMinUsedPercent": 50 }),
            "{label}"
        );
        db.patch_settings_json(&dir, &json!({ "compaction": patch }))
            .expect("save");
        let file = on_disk(&dir);
        saved.push((
            label,
            file["idleCompactEnabled"].clone(),
            file["idleCompactMinUsedPercent"].clone(),
            read_idle_compaction_policy(Some(&dir)).is_some(),
        ));
        drop(db);
        fs::remove_dir_all(&dir).expect("cleanup");
    }
    assert_eq!(
        saved,
        [
            ("threshold only", json!(false), json!(50), false),
            ("percent only", json!(false), json!(60), false),
            ("broken switch", json!(false), json!(50), false),
            ("turned on by the user", json!(true), json!(50), true),
        ]
    );
}
