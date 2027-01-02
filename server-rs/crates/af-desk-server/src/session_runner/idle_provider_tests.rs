use std::path::Path;
use std::sync::Arc;

use af_desk_db::rusqlite::params;
use af_desk_db::{DeskDb, RecordTurnUsageInput};

use super::{ResolvedSessionResume, SessionReseedReason, resolve_session_resume_decision};
use crate::providers::SupportedProvider;

const LAST_ACTIVITY: &str = "2026-12-22T10:00:00.000Z";
const UNSEEN_PROVIDER: &str = "unseen-local-llm";

struct RecordedUsage {
    context_tokens: i64,
    cache_write_1h: i64,
}

type Decision = (
    Option<String>,
    Option<i64>,
    Option<SessionReseedReason>,
    Option<&'static str>,
);

async fn decide(
    data_dir: &Path,
    provider: &str,
    resume_token: Option<&str>,
    usage: Option<RecordedUsage>,
) -> Decision {
    let db = Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db"),
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope,
                provider, model, autonomy, status, cwd, resume_token, created_at, updated_at)
             VALUES ('s-1', 'worker', '{\"kind\":\"user\"}', 'p', 's-1', '{}', ?1,
                'claude-sonnet-4-6', 'auto', 'idle', '/tmp', ?2, ?3, ?3)",
            params![provider, resume_token, LAST_ACTIVITY],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
             VALUES ('s-1', 't-1', 'root', 'completed', ?1, ?1)",
            params![LAST_ACTIVITY],
        )?;
        Ok(())
    })
    .expect("insert session");
    if let Some(tok) = resume_token {
        db.set_session_resume_account_id("s-1", tok, None)
            .expect("record resume account");
    }
    if let Some(usage) = usage {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-1".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "root".to_string(),
            provider: provider.to_string(),
            model: "claude-sonnet-4-6".to_string(),
            role: "worker".to_string(),
            source: "user".to_string(),
            input_tokens: 10,
            output_tokens: 10,
            cache_write_tokens: usage.cache_write_1h,
            cache_write_1h_tokens: Some(usage.cache_write_1h),
            last_context_tokens: Some(usage.context_tokens),
            usage_observed: true,
            ts: Some(LAST_ACTIVITY.to_string()),
            ..Default::default()
        })
        .expect("record usage");
    }
    let session = db.get_session("s-1").expect("session");
    let ResolvedSessionResume {
        decision,
        drop_baseline_tokens,
        pending_compaction: pending,
        ..
    } = resolve_session_resume_decision(&db, data_dir, &session, "t-2", None)
        .await
        .expect("decide");
    (
        decision.effective_resume_token,
        drop_baseline_tokens,
        decision.reseed_reason,
        pending.map(|record| record.reason),
    )
}

#[tokio::test]
async fn every_registered_and_unseen_provider_gets_the_same_idle_decision() {
    let data_dir = std::env::temp_dir().join(format!("af-idle-providers-{}", uuid::Uuid::new_v4()));
    let threshold_dir =
        std::env::temp_dir().join(format!("af-threshold-providers-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).expect("create data dir");
    std::fs::create_dir_all(&threshold_dir).expect("create threshold dir");
    std::fs::write(
        data_dir.join("settings.json"),
        r#"{"compaction":{"idleCompactEnabled":true}}"#,
    )
    .expect("write settings");
    std::fs::write(
        threshold_dir.join("settings.json"),
        r#"{"compaction":{"autoCompactThresholdPercent":55}}"#,
    )
    .expect("write threshold settings");

    let kept_with_tokens: Decision = (Some("resume-1".to_string()), Some(120_000), None, None);
    let kept_without_tokens: Decision = (Some("resume-1".to_string()), None, None, None);
    let unresumed: Decision = (None, None, None, None);
    let compacted: Decision = (
        None,
        None,
        Some(SessionReseedReason::IdleCacheExpired),
        Some("desk_idle_cache_expired"),
    );
    let threshold_compacted: Decision = (
        None,
        None,
        Some(SessionReseedReason::ContextThresholdExceeded),
        Some("threshold_exceeded"),
    );
    let registered = SupportedProvider::ALL.map(|provider| provider.descriptor().id);
    for provider in registered.into_iter().chain([UNSEEN_PROVIDER]) {
        for (label, resume_token, usage, expected) in [
            (
                "one hour cache",
                Some("resume-1"),
                Some((120_000, 1_000)),
                &compacted,
            ),
            (
                "no cache lifetime",
                Some("resume-1"),
                Some((120_000, 0)),
                &kept_with_tokens,
            ),
            (
                "no context size",
                Some("resume-1"),
                Some((0, 1_000)),
                &kept_without_tokens,
            ),
            (
                "no usage at all",
                Some("resume-1"),
                None,
                &kept_without_tokens,
            ),
            ("no resume token", None, Some((120_000, 1_000)), &unresumed),
        ] {
            let usage = usage.map(|(context_tokens, cache_write_1h)| RecordedUsage {
                context_tokens,
                cache_write_1h,
            });
            assert_eq!(
                &decide(&data_dir, provider, resume_token, usage).await,
                expected,
                "{provider}: {label}"
            );
        }
        assert_eq!(
            decide(
                &threshold_dir,
                provider,
                Some("resume-1"),
                Some(RecordedUsage {
                    context_tokens: 120_000,
                    cache_write_1h: 0,
                }),
            )
            .await,
            threshold_compacted,
            "{provider}: threshold reseed"
        );
    }
    std::fs::remove_dir_all(&data_dir).expect("cleanup");
    std::fs::remove_dir_all(&threshold_dir).expect("cleanup threshold");
}

#[tokio::test]
async fn resolve_session_resume_decision_clears_drop_baseline_after_manual_and_threshold_reseed() {
    let data_dir = std::env::temp_dir().join(format!("af-drop-baseline-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).expect("create data dir");
    std::fs::write(
        data_dir.join("settings.json"),
        r#"{"compaction":{"autoCompactThresholdPercent":55}}"#,
    )
    .expect("write settings");

    let db = Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db"),
    );
    let seed = |sid: &str, resume_token: Option<&str>, context_tokens: i64| {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope,
                    provider, model, autonomy, status, cwd, resume_token, created_at, updated_at)
                 VALUES (?1, 'worker', '{\"kind\":\"user\"}', 'p', ?1, '{}',
                    'claude', 'claude-sonnet-4-6', 'auto', 'idle', '/tmp', ?2, ?3, ?3)",
                params![sid, resume_token, LAST_ACTIVITY],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES (?1, 't-1', 'root', 'completed', ?2, ?2)",
                params![sid, LAST_ACTIVITY],
            )?;
            Ok(())
        })
        .expect("insert session");
        if let Some(tok) = resume_token {
            db.set_session_resume_account_id(sid, tok, None)
                .expect("record resume account");
        }
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: sid.to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "root".to_string(),
            provider: "claude".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            role: "worker".to_string(),
            source: "user".to_string(),
            input_tokens: 10,
            output_tokens: 10,
            last_context_tokens: Some(context_tokens),
            usage_observed: true,
            ts: Some(LAST_ACTIVITY.to_string()),
            ..Default::default()
        })
        .expect("record usage");
    };

    seed("s-manual", None, 120_000);
    let manual_session = db.get_session("s-manual").expect("manual session");
    let ResolvedSessionResume {
        decision: manual_decision,
        drop_baseline_tokens: manual_baseline,
        ..
    } = resolve_session_resume_decision(&db, &data_dir, &manual_session, "t-2", None)
        .await
        .expect("manual decision");
    assert_eq!(manual_decision.effective_resume_token, None);
    assert_eq!(manual_baseline, None);

    seed("s-threshold", Some("resume-threshold"), 120_000);
    let threshold_session = db.get_session("s-threshold").expect("threshold session");
    let ResolvedSessionResume {
        decision: threshold_decision,
        drop_baseline_tokens: threshold_baseline,
        ..
    } = resolve_session_resume_decision(&db, &data_dir, &threshold_session, "t-2", None)
        .await
        .expect("threshold decision");
    assert_eq!(
        threshold_decision.reseed_reason,
        Some(SessionReseedReason::ContextThresholdExceeded)
    );
    assert_eq!(threshold_baseline, None);

    seed("s-resumed", Some("resume-keep"), 50_000);
    let resumed_session = db.get_session("s-resumed").expect("resumed session");
    let ResolvedSessionResume {
        decision: resumed_decision,
        drop_baseline_tokens: resumed_baseline,
        ..
    } = resolve_session_resume_decision(&db, &data_dir, &resumed_session, "t-2", None)
        .await
        .expect("resumed decision");
    assert_eq!(
        resumed_decision.effective_resume_token.as_deref(),
        Some("resume-keep")
    );
    assert_eq!(resumed_baseline, Some(50_000));

    std::fs::remove_dir_all(&data_dir).expect("cleanup");
}

#[tokio::test]
async fn manual_compact_keeps_structured_handoff_without_class_b_marker() {
    let data_dir = std::env::temp_dir().join(format!("af-manual-b-off-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).expect("create data dir");

    let db = Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db"),
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope,
                provider, model, autonomy, status, cwd, resume_token, created_at, updated_at)
             VALUES ('s-manual-b-off', 'worker', '{\"kind\":\"user\"}', 'p', 's-manual-b-off', '{}',
                'claude', 'claude-sonnet-4-6', 'auto', 'idle', '/tmp', NULL, ?1, ?1)",
            params![LAST_ACTIVITY],
        )?;
        Ok(())
    })
    .expect("insert session");

    db.record_session_compaction_event(
        "s-manual-b-off",
        true,
        "manual_compact",
        "manual",
        None,
        None,
    )
    .expect("record manual compact");
    assert!(!crate::work_items::has_session_compaction_pending(
        &db,
        "s-manual-b-off"
    ));

    let session = db.get_session("s-manual-b-off").expect("session");
    let ResolvedSessionResume {
        decision: before_clear,
        ..
    } = resolve_session_resume_decision(&db, &data_dir, &session, "t-2", None)
        .await
        .expect("before clear");
    assert!(before_clear.use_structured_handoff);

    assert!(
        db.clear_session_manual_compact_handoff_pending("s-manual-b-off")
            .expect("clear pending")
    );
    let ResolvedSessionResume {
        decision: after_clear,
        ..
    } = resolve_session_resume_decision(&db, &data_dir, &session, "t-3", None)
        .await
        .expect("after clear");
    assert!(!after_clear.use_structured_handoff);

    assert!(
        !db.clear_session_manual_compact_handoff_pending("s-untouched")
            .expect("clear untouched")
    );
    let untouched_rows: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key = 'session_compact_counts:s-untouched'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count untouched");
    assert_eq!(untouched_rows, 0);

    std::fs::remove_dir_all(&data_dir).expect("cleanup");
}
