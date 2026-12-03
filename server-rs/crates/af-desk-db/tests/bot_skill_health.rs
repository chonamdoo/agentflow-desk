#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::bot_skill_health::{
    BOT_SKILL_HEALTH_SCHEMA_VERSION, BotHealthStatus, MAX_HEALTH_WINDOW_DAYS,
    MIN_HEALTH_WINDOW_DAYS, classify_bot_health, compute_cache_hit_ratio,
};
use af_desk_db::migrate::find_migrations_dir;
use af_desk_db::rusqlite::params;
use af_desk_db::{DeskDb, RecordTurnUsageInput};
use chrono::{Duration, TimeZone, Utc};
use uuid::Uuid;

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-bot-health-db-{label}-{nanos}-{}",
            Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self { path: dir }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn open_test_db(label: &str) -> (TempDirGuard, DeskDb) {
    let guard = TempDirGuard::new(label);
    let db_path = guard.path.join("agentflow.db");
    let migrations_dir = find_migrations_dir(None).expect("locate drizzle migrations");
    let db = DeskDb::open(&db_path, Some(&migrations_dir)).expect("open test db");
    (guard, db)
}

fn insert_bot(
    db: &DeskDb,
    bot_id: &str,
    slug: &str,
    display_name: &str,
    state: &str,
    created: i64,
) {
    let soul_sha = "a".repeat(64);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bots (
                bot_id, slug, display_name, kind, role, soul_sha256,
                autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
             ) VALUES (?1, ?2, ?3, 'specialist', 'worker', ?4, 0, 1, 1, ?5, ?6, ?6)",
            params![bot_id, slug, display_name, soul_sha, state, created],
        )?;
        Ok(())
    })
    .expect("insert bot");
}

fn insert_skill_pin(db: &DeskDb, bot_id: &str, skill_id: &str, pinned_at: i64) {
    let git_commit = "1".repeat(40);
    let tree_sha = "2".repeat(64);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_skills (
                bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at
             ) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            params![bot_id, skill_id, git_commit, tree_sha, pinned_at],
        )?;
        Ok(())
    })
    .expect("insert bot_skills");
}

fn insert_conversation_with_resume(
    db: &DeskDb,
    conv_id: &str,
    bot_id: &str,
    resume_token: &str,
    resume_binding_hash: &str,
    resume_epoch: i64,
    ts_ms: i64,
) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (
                conversation_id, bot_id, title, created_at, updated_at,
                resume_token, resume_binding_hash, resume_epoch
             ) VALUES (?1, ?2, 'Test Conv', ?3, ?3, ?4, ?5, ?6)",
            params![
                conv_id,
                bot_id,
                ts_ms,
                resume_token,
                resume_binding_hash,
                resume_epoch
            ],
        )?;
        Ok(())
    })
    .expect("insert bot_conversations");
}

struct SeedChatMessage<'a> {
    msg_id: &'a str,
    conv_id: &'a str,
    bot_id: &'a str,
    seq: i64,
    role: &'a str,
    phase: &'a str,
    content: &'a str,
    created_at: i64,
}

fn insert_chat_message(db: &DeskDb, msg: SeedChatMessage<'_>) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_chat_messages (
                message_id, conversation_id, bot_id, seq, role, content, phase, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                msg.msg_id,
                msg.conv_id,
                msg.bot_id,
                msg.seq,
                msg.role,
                msg.content,
                msg.phase,
                msg.created_at
            ],
        )?;
        Ok(())
    })
    .expect("insert bot_chat_messages");
}

#[test]
fn aggregates_bot_skill_health_counts_ratios_window_and_redaction() {
    let (_guard, db) = open_test_db("aggregates");
    let now = Utc.with_ymd_and_hms(2026, 12, 3, 12, 0, 0).unwrap();
    let now_ms = now.timestamp_millis();
    let recent_ms = (now - Duration::days(2)).timestamp_millis();
    let old_ms = (now - Duration::days(15)).timestamp_millis();
    let recent_iso = (now - Duration::days(1)).to_rfc3339();
    let old_iso = (now - Duration::days(20)).to_rfc3339();

    insert_bot(
        &db,
        "bot-healthy",
        "healthy-bot",
        "Healthy Bot",
        "active",
        now_ms - 4000,
    );
    insert_bot(
        &db,
        "bot-degraded",
        "degraded-bot",
        "Degraded Bot",
        "active",
        now_ms - 3000,
    );
    insert_bot(
        &db,
        "bot-failing",
        "failing-bot",
        "Failing Bot",
        "active",
        now_ms - 2000,
    );
    insert_bot(
        &db,
        "bot-idle",
        "idle-bot",
        "Idle Bot",
        "paused",
        now_ms - 1000,
    );
    insert_bot(
        &db,
        "bot-archived",
        "archived-bot",
        "Archived Bot",
        "archived",
        now_ms - 500,
    );

    insert_skill_pin(&db, "bot-healthy", "deep-research", now_ms);
    insert_skill_pin(&db, "bot-healthy", "custom-unbundled", now_ms);
    insert_skill_pin(&db, "bot-degraded", "deep-research", now_ms);
    insert_skill_pin(&db, "bot-failing", "deep-research", now_ms);
    insert_skill_pin(&db, "bot-failing", "custom-unbundled", now_ms);
    insert_skill_pin(&db, "bot-idle", "custom-unbundled", now_ms);
    insert_skill_pin(&db, "bot-archived", "archived-only-skill", now_ms);

    let canary_resume_token = "resume-secret-token-canary-777";
    let canary_binding_hash = "binding-hash-canary-888";
    let canary_msg_body = "CONFIDENTIAL-MESSAGE-BODY-DO-NOT-LEAK-999";

    insert_conversation_with_resume(
        &db,
        "conv-h",
        "bot-healthy",
        canary_resume_token,
        canary_binding_hash,
        5,
        recent_ms,
    );
    insert_conversation_with_resume(
        &db,
        "conv-d",
        "bot-degraded",
        "resume-degraded-secret-222",
        "binding-degraded-hash-333",
        2,
        recent_ms,
    );
    insert_conversation_with_resume(
        &db,
        "conv-f",
        "bot-failing",
        "resume-failing-secret-444",
        "binding-failing-hash-555",
        1,
        recent_ms,
    );

    let seeded_messages = [
        (
            "m-h-u1",
            "conv-h",
            "bot-healthy",
            1,
            "user",
            "done",
            canary_msg_body,
            recent_ms,
        ),
        (
            "m-h-1",
            "conv-h",
            "bot-healthy",
            2,
            "assistant",
            "done",
            canary_msg_body,
            recent_ms,
        ),
        (
            "m-h-2",
            "conv-h",
            "bot-healthy",
            3,
            "assistant",
            "done",
            "ok",
            recent_ms,
        ),
        (
            "m-h-3",
            "conv-h",
            "bot-healthy",
            4,
            "assistant",
            "done",
            "ok",
            recent_ms,
        ),
        (
            "m-h-4",
            "conv-h",
            "bot-healthy",
            5,
            "assistant",
            "done",
            "ok",
            recent_ms,
        ),
        (
            "m-h-old",
            "conv-h",
            "bot-healthy",
            6,
            "assistant",
            "failed",
            "old fail",
            old_ms,
        ),
        (
            "m-d-1",
            "conv-d",
            "bot-degraded",
            1,
            "assistant",
            "done",
            "ok",
            recent_ms,
        ),
        (
            "m-d-2",
            "conv-d",
            "bot-degraded",
            2,
            "assistant",
            "done",
            "ok",
            recent_ms,
        ),
        (
            "m-d-3",
            "conv-d",
            "bot-degraded",
            3,
            "assistant",
            "done",
            "ok",
            recent_ms,
        ),
        (
            "m-d-4",
            "conv-d",
            "bot-degraded",
            4,
            "assistant",
            "failed",
            "err",
            recent_ms,
        ),
        (
            "m-d-5",
            "conv-d",
            "bot-degraded",
            5,
            "assistant",
            "pending",
            "",
            recent_ms,
        ),
        (
            "m-f-1",
            "conv-f",
            "bot-failing",
            1,
            "assistant",
            "done",
            "ok",
            recent_ms,
        ),
        (
            "m-f-2",
            "conv-f",
            "bot-failing",
            2,
            "assistant",
            "failed",
            "err",
            recent_ms,
        ),
        (
            "m-f-3",
            "conv-f",
            "bot-failing",
            3,
            "assistant",
            "failed",
            "err",
            recent_ms,
        ),
        (
            "m-f-4",
            "conv-f",
            "bot-failing",
            4,
            "assistant",
            "failed",
            "err",
            recent_ms,
        ),
        (
            "m-f-5",
            "conv-f",
            "bot-failing",
            5,
            "assistant",
            "pass1",
            "",
            recent_ms,
        ),
    ];
    for (msg_id, conv_id, bot_id, seq, role, phase, content, created_at) in seeded_messages {
        insert_chat_message(
            &db,
            SeedChatMessage {
                msg_id,
                conv_id,
                bot_id,
                seq,
                role,
                phase,
                content,
                created_at,
            },
        );
    }

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-healthy".to_string(),
        turn_id: "turn-h-recent".to_string(),
        thread_id: "conv-h".to_string(),
        project_id: None,
        provider: "claude".to_string(),
        account_id: None,
        model: "claude-sonnet-4-6".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        automation_id: None,
        input_tokens: 1000,
        output_tokens: 200,
        cache_read_tokens: 3000,
        cache_write_tokens: 1000,
        reasoning_tokens: 0,
        reported_cost_usd: Some(0.125),
        ts: Some(recent_iso.clone()),
        ..Default::default()
    })
    .expect("record recent healthy usage");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-healthy".to_string(),
        turn_id: "turn-h-old".to_string(),
        thread_id: "conv-h".to_string(),
        project_id: None,
        provider: "claude".to_string(),
        account_id: None,
        model: "claude-sonnet-4-6".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        automation_id: None,
        input_tokens: 5000,
        output_tokens: 100,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        reported_cost_usd: Some(0.5),
        ts: Some(old_iso),
        ..Default::default()
    })
    .expect("record old healthy usage");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "room:room-1".to_string(),
        turn_id: "turn-d-room".to_string(),
        thread_id: "chain-1".to_string(),
        project_id: None,
        provider: "claude".to_string(),
        account_id: None,
        model: "claude-sonnet-4-6".to_string(),
        role: "bot:bot-degraded".to_string(),
        source: "room".to_string(),
        automation_id: None,
        input_tokens: 2000,
        output_tokens: 500,
        cache_read_tokens: 2000,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        reported_cost_usd: None,
        ts: Some(recent_iso),
        ..Default::default()
    })
    .expect("record recent room usage");

    let bundled: BTreeSet<String> = ["deep-research".to_string(), "qa".to_string()]
        .into_iter()
        .collect();
    let seq_before = db.head_seq().expect("head seq before");

    let report_7d = db
        .bot_skill_health_summary_at(7, now, &bundled)
        .expect("7d summary");
    let seq_after = db.head_seq().expect("head seq after");
    assert_eq!(seq_before, seq_after);
    assert_eq!(report_7d.schema_version, BOT_SKILL_HEALTH_SCHEMA_VERSION);
    assert_eq!(report_7d.window_days, 7);
    assert_eq!(report_7d.bundled_skill_count, 2);

    assert_eq!(report_7d.summary.window_days, 7);
    assert_eq!(report_7d.summary.total_bots, 4);
    assert!(report_7d.bots.iter().all(|b| b.bot_id != "bot-archived"));
    assert!(
        report_7d
            .skills
            .iter()
            .all(|s| s.skill_id != "archived-only-skill")
    );
    assert_eq!(report_7d.summary.healthy_bots, 1);
    assert_eq!(report_7d.summary.degraded_bots, 1);
    assert_eq!(report_7d.summary.failing_bots, 1);
    assert_eq!(report_7d.summary.idle_bots, 1);
    assert_eq!(report_7d.summary.total_pinned_skills, 6);
    assert_eq!(report_7d.summary.open_orphaned_messages, 2);
    assert_eq!(
        report_7d.summary.overall_cache_hit_ratio,
        compute_cache_hit_ratio(3000, 5000, 1000)
    );

    let healthy = report_7d
        .bots
        .iter()
        .find(|b| b.bot_id == "bot-healthy")
        .expect("healthy bot");
    assert_eq!(healthy.slug, "healthy-bot");
    assert_eq!(healthy.display_name, "Healthy Bot");
    assert_eq!(healthy.state, "active");
    assert_eq!(healthy.pinned_skill_count, 2);
    assert_eq!(healthy.total_assistant_messages, 4);
    assert_eq!(healthy.done_count, 4);
    assert_eq!(healthy.failed_count, 0);
    assert_eq!(healthy.open_count, 0);
    assert_eq!(healthy.success_rate, Some(1.0));
    assert_eq!(healthy.usage_turns, 1);
    assert_eq!(healthy.input_tokens, 1000);
    assert_eq!(healthy.cache_read_tokens, 3000);
    assert_eq!(healthy.cache_write_tokens, 1000);
    assert_eq!(healthy.cache_hit_ratio, Some(0.6));
    assert!((healthy.estimated_cost_usd - 0.125).abs() < 1e-9);
    assert_eq!(healthy.health_status, BotHealthStatus::Healthy);

    let degraded = report_7d
        .bots
        .iter()
        .find(|b| b.bot_id == "bot-degraded")
        .expect("degraded bot");
    assert_eq!(degraded.total_assistant_messages, 5);
    assert_eq!(degraded.done_count, 3);
    assert_eq!(degraded.failed_count, 1);
    assert_eq!(degraded.open_count, 1);
    assert_eq!(degraded.success_rate, Some(0.75));
    assert_eq!(degraded.usage_turns, 1);
    assert_eq!(degraded.input_tokens, 2000);
    assert_eq!(degraded.cache_read_tokens, 2000);
    assert_eq!(degraded.cache_write_tokens, 0);
    assert_eq!(degraded.cache_hit_ratio, Some(0.5));
    assert!(degraded.estimated_cost_usd > 0.0);
    assert_eq!(degraded.health_status, BotHealthStatus::Degraded);

    let failing = report_7d
        .bots
        .iter()
        .find(|b| b.bot_id == "bot-failing")
        .expect("failing bot");
    assert_eq!(failing.total_assistant_messages, 5);
    assert_eq!(failing.done_count, 1);
    assert_eq!(failing.failed_count, 3);
    assert_eq!(failing.open_count, 1);
    assert_eq!(failing.success_rate, Some(0.25));
    assert_eq!(failing.usage_turns, 0);
    assert_eq!(failing.cache_hit_ratio, None);
    assert_eq!(failing.health_status, BotHealthStatus::Failing);

    let idle = report_7d
        .bots
        .iter()
        .find(|b| b.bot_id == "bot-idle")
        .expect("idle bot");
    assert_eq!(idle.total_assistant_messages, 0);
    assert_eq!(idle.success_rate, None);
    assert_eq!(idle.cache_hit_ratio, None);
    assert_eq!(idle.health_status, BotHealthStatus::Idle);

    let deep_research = report_7d
        .skills
        .iter()
        .find(|s| s.skill_id == "deep-research")
        .expect("deep-research skill");
    assert_eq!(deep_research.pinned_bot_count, 3);
    assert!(deep_research.bundled_present);
    assert_eq!(
        deep_research.active_bots,
        vec![
            "bot-degraded".to_string(),
            "bot-failing".to_string(),
            "bot-healthy".to_string()
        ]
    );
    assert_eq!(deep_research.healthy_bots, 1);
    assert_eq!(deep_research.failing_bots, 1);

    let unbundled = report_7d
        .skills
        .iter()
        .find(|s| s.skill_id == "custom-unbundled")
        .expect("custom-unbundled skill");
    assert_eq!(unbundled.pinned_bot_count, 3);
    assert!(!unbundled.bundled_present);
    assert_eq!(
        unbundled.active_bots,
        vec!["bot-failing".to_string(), "bot-healthy".to_string()]
    );
    assert_eq!(unbundled.healthy_bots, 1);
    assert_eq!(unbundled.failing_bots, 1);

    let report_30d = db
        .bot_skill_health_summary_at(30, now, &bundled)
        .expect("30d summary");
    let healthy_30d = report_30d
        .bots
        .iter()
        .find(|b| b.bot_id == "bot-healthy")
        .expect("healthy bot 30d");
    assert_eq!(healthy_30d.done_count, 4);
    assert_eq!(healthy_30d.failed_count, 1);
    assert_eq!(healthy_30d.success_rate, Some(0.8));
    assert_eq!(healthy_30d.health_status, BotHealthStatus::Degraded);
    assert_eq!(healthy_30d.usage_turns, 2);
    assert_eq!(healthy_30d.input_tokens, 6000);
    assert!((healthy_30d.estimated_cost_usd - 0.625).abs() < 1e-9);

    let serialized = serde_json::to_string(&report_7d).expect("serialize report");
    assert!(!serialized.contains(canary_resume_token));
    assert!(!serialized.contains(canary_binding_hash));
    assert!(!serialized.contains(canary_msg_body));
    assert!(!serialized.contains("resumeToken"));
    assert!(!serialized.contains("resumeBindingHash"));
    assert!(!serialized.contains("resumeEpoch"));
    af_redact::inspect_text_clean(&serialized).expect("report clean of secrets");
}

#[test]
fn clamps_window_bounds_and_classifies_open_only_bots() {
    let (_guard, db) = open_test_db("clamp-and-open");
    let now = Utc.with_ymd_and_hms(2026, 12, 3, 12, 0, 0).unwrap();
    let now_ms = now.timestamp_millis();

    insert_bot(&db, "bot-open", "open-bot", "Open Bot", "active", now_ms);
    insert_conversation_with_resume(
        &db,
        "conv-open",
        "bot-open",
        "rtok-open",
        "bhash-open",
        1,
        now_ms,
    );
    insert_chat_message(
        &db,
        SeedChatMessage {
            msg_id: "m-open-1",
            conv_id: "conv-open",
            bot_id: "bot-open",
            seq: 1,
            role: "assistant",
            phase: "pass2",
            content: "working",
            created_at: now_ms,
        },
    );

    let empty_bundled = BTreeSet::new();
    let clamped_low = db
        .bot_skill_health_summary_at(0, now, &empty_bundled)
        .expect("clamped low");
    assert_eq!(clamped_low.window_days, MIN_HEALTH_WINDOW_DAYS);
    assert_eq!(clamped_low.summary.window_days, MIN_HEALTH_WINDOW_DAYS);

    let clamped_high = db
        .bot_skill_health_summary_at(500, now, &empty_bundled)
        .expect("clamped high");
    assert_eq!(clamped_high.window_days, MAX_HEALTH_WINDOW_DAYS);
    assert_eq!(clamped_high.summary.window_days, MAX_HEALTH_WINDOW_DAYS);

    let open_bot = &clamped_low.bots[0];
    assert_eq!(open_bot.open_count, 1);
    assert_eq!(open_bot.success_rate, None);
    assert_eq!(open_bot.health_status, BotHealthStatus::Degraded);

    assert_eq!(classify_bot_health(0, 0, 0, 0), BotHealthStatus::Idle);
    assert_eq!(classify_bot_health(0, 0, 1, 0), BotHealthStatus::Degraded);
    assert_eq!(classify_bot_health(0, 0, 0, 2), BotHealthStatus::Healthy);
    assert_eq!(classify_bot_health(1, 3, 0, 0), BotHealthStatus::Failing);
    assert_eq!(classify_bot_health(3, 1, 0, 0), BotHealthStatus::Degraded);
    assert_eq!(classify_bot_health(9, 1, 0, 0), BotHealthStatus::Healthy);
}
