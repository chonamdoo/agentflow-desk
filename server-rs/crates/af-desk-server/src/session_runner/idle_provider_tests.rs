use std::path::Path;
use std::sync::Arc;

use af_desk_db::rusqlite::params;
use af_desk_db::{DeskDb, RecordTurnUsageInput};

use super::{SessionReseedReason, resolve_session_resume_decision};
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
    let (decision, drop_baseline_tokens, pending) =
        resolve_session_resume_decision(&db, data_dir, &session, "t-2", None)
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
