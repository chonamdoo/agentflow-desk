#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use af_desk_db::migrate::{DbError, DeskDb};
    use af_desk_db::write_usage::*;
    use chrono::{DateTime, Duration, SecondsFormat, Utc};
    use rusqlite::params;

    fn migrations_dir() -> PathBuf {
        af_desk_db::test_support::migrations_dir()
    }

    fn format_utc_secs(dt: DateTime<Utc>) -> String {
        dt.to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    fn future_reset_iso(days_from_now: i64) -> String {
        format_utc_secs(Utc::now() + Duration::days(days_from_now))
    }

    fn insert_test_provider_account(
        db: &DeskDb,
        id: &str,
        provider_kind: &str,
        auth_generation: i64,
        archived_at: Option<&str>,
    ) {
        let ts = "2026-12-22T00:00:00Z";
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO provider_accounts (
                    id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                    vault_secret_ref, endpoint_url, enabled, priority, default_model,
                    default_effort, created_at, updated_at, archived_at,
                    default_display_number, display_alias, auth_generation
                ) VALUES (?1, ?2, ?1, 'subscription_cli', 'host_default', NULL, NULL, NULL, 1, 0, NULL, NULL, ?3, ?3, ?4, 1, NULL, ?5)",
                params![id, provider_kind, ts, archived_at, auth_generation],
            )?;
            Ok(())
        })
        .expect("insert provider account");
    }

    fn sample_window(
        provider: &str,
        account_id: &str,
        window_id: &str,
        used_percent: f64,
        observed_at: &str,
    ) -> RecordRateLimitWindowInput {
        RecordRateLimitWindowInput {
            account_id: account_id.to_string(),
            provider: provider.to_string(),
            window_id: window_id.to_string(),
            status: "ok".to_string(),
            used_percent: Some(used_percent),
            resets_at: Some(future_reset_iso(7)),
            window_minutes: None,
            observed_at: Some(observed_at.to_string()),
            session_id: Some("s-scoped".to_string()),
        }
    }

    #[test]
    fn write_usage_scoped_isolates_distinct_accounts_same_provider() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-a", "codex", 1, None);
        insert_test_provider_account(&db, "codex-b", "codex", 1, None);
        let scope_a = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-a".to_string(),
            auth_generation: 1,
        };
        let scope_b = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-b".to_string(),
            auth_generation: 1,
        };

        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope_a,
                sample_window("codex", "codex-a", "weekly", 20.0, "2026-12-22T01:00:00Z"),
            )
            .expect("write A")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope_b,
                sample_window("codex", "codex-b", "weekly", 75.0, "2026-12-22T01:01:00Z"),
            )
            .expect("write B")
        );
        assert_eq!(
            db.bump_provider_account_auth_generation("codex-a")
                .expect("bump A"),
            2
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &scope_a,
                sample_window("codex", "codex-a", "weekly", 99.0, "2026-12-22T01:02:00Z"),
            )
            .expect("stale write A")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope_b,
                sample_window("codex", "codex-b", "weekly", 80.0, "2026-12-22T01:03:00Z"),
            )
            .expect("update B")
        );

        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].account_id, "codex-b");
        assert_eq!(limits.windows[0].used_percent, Some(80.0));
        let retired: (i64, Option<f64>, String) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT auth_generation, used_percent, retired_reason
                     FROM rate_limit_window_history
                     WHERE account_id = 'codex-a'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(Into::into)
            })
            .expect("retired window A");
        assert_eq!(
            retired,
            (1, Some(20.0), "auth_generation_changed".to_string())
        );
    }

    #[test]
    fn write_usage_scoped_rejects_stale_and_future_auth_generations() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-gen", "codex", 1, None);
        let gen1 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-gen".to_string(),
            auth_generation: 1,
        };
        let gen2 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-gen".to_string(),
            auth_generation: 2,
        };
        let gen3 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-gen".to_string(),
            auth_generation: 3,
        };

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                sample_window("codex", "codex-gen", "5h", 15.0, "2026-12-22T01:00:00Z"),
            )
            .expect("gen 1 write")
        );
        assert_eq!(
            db.bump_provider_account_auth_generation("codex-gen")
                .expect("bump"),
            2
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &gen1,
                sample_window("codex", "codex-gen", "5h", 90.0, "2026-12-22T01:05:00Z"),
            )
            .expect("stale gen 1")
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &gen3,
                sample_window("codex", "codex-gen", "5h", 95.0, "2026-12-22T01:06:00Z"),
            )
            .expect("future gen 3")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen2,
                sample_window("codex", "codex-gen", "5h", 30.0, "2026-12-22T01:07:00Z"),
            )
            .expect("current gen 2")
        );

        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].used_percent, Some(30.0));
    }

    #[test]
    fn write_usage_scoped_rejects_provider_mismatch_and_invalid_scope() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-only", "codex", 1, None);
        insert_test_provider_account(&db, "agy-acc", "agy", 1, None);

        let wrong_provider = RateLimitWriteScope {
            provider: "claude".to_string(),
            account_id: "codex-only".to_string(),
            auth_generation: 1,
        };
        let err = db
            .upsert_rate_limit_window_scoped(
                &wrong_provider,
                sample_window("claude", "codex-only", "5h", 10.0, "2026-12-22T01:00:00Z"),
            )
            .expect_err("wrong provider for registered account");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let codex_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-only".to_string(),
            auth_generation: 1,
        };
        let err = db
            .upsert_rate_limit_window_scoped(
                &codex_scope,
                sample_window("claude", "codex-only", "5h", 10.0, "2026-12-22T01:00:00Z"),
            )
            .expect_err("window provider disagrees with scope");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let err = db
            .upsert_rate_limit_window_scoped(
                &codex_scope,
                sample_window("codex", "other-acc", "5h", 10.0, "2026-12-22T01:00:00Z"),
            )
            .expect_err("window account disagrees with scope");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let bad_host = RateLimitWriteScope {
            provider: "claude".to_string(),
            account_id: "default:codex".to_string(),
            auth_generation: 0,
        };
        let err = db
            .upsert_rate_limit_window_scoped(
                &bad_host,
                sample_window(
                    "claude",
                    "default:codex",
                    "5h",
                    10.0,
                    "2026-12-22T01:00:00Z",
                ),
            )
            .expect_err("host alias disagrees with provider");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        for invalid in [
            RateLimitWriteScope {
                provider: " ".to_string(),
                account_id: "codex-only".to_string(),
                auth_generation: 1,
            },
            RateLimitWriteScope {
                provider: "unknown".to_string(),
                account_id: "codex-only".to_string(),
                auth_generation: 1,
            },
            RateLimitWriteScope {
                provider: "codex".to_string(),
                account_id: "".to_string(),
                auth_generation: 1,
            },
            RateLimitWriteScope {
                provider: "codex".to_string(),
                account_id: "codex-only".to_string(),
                auth_generation: -1,
            },
        ] {
            let err = db
                .upsert_rate_limit_window_scoped(
                    &invalid,
                    sample_window("codex", "codex-only", "5h", 1.0, "2026-12-22T01:00:00Z"),
                )
                .expect_err("invalid scope rejected");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_rate_limit_scope",
                    ..
                }
            ));
        }

        let alias_scope = RateLimitWriteScope {
            provider: "antigravity".to_string(),
            account_id: "agy-acc".to_string(),
            auth_generation: 1,
        };
        assert!(
            db.upsert_rate_limit_window_scoped(
                &alias_scope,
                sample_window("agy", "agy-acc", "weekly", 42.0, "2026-12-22T01:00:00Z"),
            )
            .expect("normalized antigravity matches agy")
        );
    }

    #[test]
    fn write_usage_scoped_rejects_deleted_and_archived_accounts_without_host_fallback() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "deleted-acc", "codex", 1, None);
        insert_test_provider_account(
            &db,
            "archived-acc",
            "codex",
            1,
            Some("2026-12-22T00:10:00Z"),
        );
        db.with_write_tx(|tx| {
            tx.execute("DELETE FROM provider_accounts WHERE id = 'deleted-acc'", [])?;
            Ok(())
        })
        .expect("delete account");

        assert!(
            !db.upsert_rate_limit_window_scoped(
                &RateLimitWriteScope {
                    provider: "codex".to_string(),
                    account_id: "deleted-acc".to_string(),
                    auth_generation: 1,
                },
                sample_window("codex", "deleted-acc", "5h", 12.0, "2026-12-22T01:00:00Z"),
            )
            .expect("deleted account ignored")
        );
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &RateLimitWriteScope {
                    provider: "codex".to_string(),
                    account_id: "archived-acc".to_string(),
                    auth_generation: 1,
                },
                sample_window("codex", "archived-acc", "5h", 12.0, "2026-12-22T01:00:00Z"),
            )
            .expect("archived account ignored")
        );
        assert!(db.usage_limits().expect("limits").windows.is_empty());

        insert_test_provider_account(&db, "default:codex", "codex", 1, None);
        db.with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM provider_accounts WHERE id = 'default:codex'",
                [],
            )?;
            Ok(())
        })
        .expect("delete registered default:codex");
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &RateLimitWriteScope {
                    provider: "codex".to_string(),
                    account_id: "default:codex".to_string(),
                    auth_generation: 1,
                },
                sample_window("codex", "default:codex", "5h", 88.0, "2026-12-22T00:55:00Z"),
            )
            .expect("deleted registered default:codex gen 1 rejected")
        );
        assert!(db.usage_limits().expect("limits").windows.is_empty());

        let host_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "default:codex".to_string(),
            auth_generation: 0,
        };
        assert!(
            db.upsert_rate_limit_window_scoped(
                &host_scope,
                sample_window("codex", "default:codex", "5h", 5.0, "2026-12-22T01:00:00Z"),
            )
            .expect("unregistered host alias allowed")
        );

        insert_test_provider_account(&db, "default:codex", "codex", 2, None);
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &host_scope,
                sample_window("codex", "default:codex", "5h", 99.0, "2026-12-22T01:05:00Z"),
            )
            .expect("registered row overrides host alias")
        );
        let limits = db.usage_limits().expect("limits");
        assert!(
            limits.windows.is_empty(),
            "registered default:codex gen 2 must not surface unregistered host gen 0 row"
        );
        let host_stored: Option<f64> = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT used_percent FROM rate_limit_windows
                     WHERE provider = 'codex' AND account_id = 'default:codex' AND auth_generation = 0 AND window_id = '5h'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("host row untouched");
        assert_eq!(host_stored, Some(5.0));
    }

    #[test]
    fn write_usage_scoped_turn_usage_preserved_when_limit_scope_rejected() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-turn", "codex", 1, None);
        assert_eq!(
            db.bump_provider_account_auth_generation("codex-turn")
                .expect("bump"),
            2
        );

        let stale_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-turn".to_string(),
            auth_generation: 1,
        };
        let current_scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-turn".to_string(),
            auth_generation: 2,
        };

        db.with_write_tx(|tx| {
            record_turn_usage_and_limits_scoped_on_conn(
                tx,
                &stale_scope,
                Some(RecordTurnUsageInput {
                    session_id: "s-keep".to_string(),
                    turn_id: "t-1".to_string(),
                    thread_id: "th-keep".to_string(),
                    provider: "codex".to_string(),
                    account_id: Some("codex-turn".to_string()),
                    model: "gpt-5.4".to_string(),
                    role: "agent".to_string(),
                    source: "user".to_string(),
                    input_tokens: 500,
                    output_tokens: 200,
                    usage_observed: true,
                    ts: Some("2026-12-22T02:00:00Z".to_string()),
                    ..Default::default()
                }),
                None,
                &[sample_window(
                    "codex",
                    "codex-turn",
                    "5h",
                    99.0,
                    "2026-12-22T02:00:00Z",
                )],
            )
        })
        .expect("stale limit scope must still persist turn usage");

        let report = db
            .usage_report("2026-12-22", "2026-12-22", None)
            .expect("report");
        assert_eq!(report.totals.turns, 1);
        assert_eq!(report.totals.input_tokens, 500);
        assert_eq!(report.totals.output_tokens, 200);
        assert!(db.usage_limits().expect("limits").windows.is_empty());

        db.with_write_tx(|tx| {
            record_turn_usage_and_limits_scoped_on_conn(
                tx,
                &current_scope,
                Some(RecordTurnUsageInput {
                    session_id: "s-keep".to_string(),
                    turn_id: "t-2".to_string(),
                    thread_id: "th-keep".to_string(),
                    provider: "codex".to_string(),
                    account_id: Some("codex-turn".to_string()),
                    model: "gpt-5.4".to_string(),
                    role: "agent".to_string(),
                    source: "user".to_string(),
                    input_tokens: 300,
                    output_tokens: 100,
                    usage_observed: true,
                    ts: Some("2026-12-22T02:01:00Z".to_string()),
                    ..Default::default()
                }),
                None,
                &[sample_window(
                    "codex",
                    "codex-turn",
                    "5h",
                    35.0,
                    "2026-12-22T02:01:00Z",
                )],
            )
        })
        .expect("current scope persists both");

        let report_after = db
            .usage_report("2026-12-22", "2026-12-22", None)
            .expect("report after");
        assert_eq!(report_after.totals.turns, 2);
        assert_eq!(report_after.totals.input_tokens, 800);
        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].used_percent, Some(35.0));

        let mismatch_err = db
            .with_write_tx(|tx| {
                record_turn_usage_and_limits_scoped_on_conn(
                    tx,
                    &RateLimitWriteScope {
                        provider: "claude".to_string(),
                        account_id: "codex-turn".to_string(),
                        auth_generation: 2,
                    },
                    Some(RecordTurnUsageInput {
                        session_id: "s-keep".to_string(),
                        turn_id: "t-3".to_string(),
                        thread_id: "th-keep".to_string(),
                        provider: "codex".to_string(),
                        account_id: Some("codex-turn".to_string()),
                        model: "gpt-5.4".to_string(),
                        role: "agent".to_string(),
                        source: "user".to_string(),
                        input_tokens: 999,
                        output_tokens: 999,
                        usage_observed: true,
                        ts: Some("2026-12-22T02:02:00Z".to_string()),
                        ..Default::default()
                    }),
                    None,
                    &[sample_window(
                        "claude",
                        "codex-turn",
                        "5h",
                        50.0,
                        "2026-12-22T02:02:00Z",
                    )],
                )
            })
            .expect_err("provider mismatch fails before writing turn usage");
        assert!(matches!(
            mismatch_err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));
        let report_mismatch = db
            .usage_report("2026-12-22", "2026-12-22", None)
            .expect("report after mismatch");
        assert_eq!(report_mismatch.totals.turns, 2);
        assert_eq!(report_mismatch.totals.input_tokens, 800);
    }

    #[test]
    fn legacy_missing_non_default_account_creates_zero_orphan_rows_and_host_alias_is_aligned() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.upsert_rate_limit_window(sample_window(
            "codex",
            "deleted-legacy-acc",
            "weekly",
            44.0,
            "2026-12-22T10:00:00Z",
        ))
        .expect("unknown legacy account ignored");
        db.upsert_rate_limit_window(sample_window(
            "codex",
            "host:codex",
            "weekly",
            45.0,
            "2026-12-22T10:00:00Z",
        ))
        .expect("host prefix alias ignored");
        let orphan_count: i64 = db
            .with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM rate_limit_windows", [], |r| r.get(0))
                    .map_err(Into::into)
            })
            .expect("count rows");
        assert_eq!(orphan_count, 0);

        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO rate_limit_windows (
                    account_id, provider, auth_generation, window_id, status,
                    used_percent, observed_at, observation_source
                ) VALUES
                    ('host:codex', 'codex', 0, '5h', 'ok', 10.0, '2026-12-22T10:00:00Z', 'legacy_unverified'),
                    ('host:claude', 'codex', 0, '5h', 'ok', 77.0, '2026-12-22T10:00:00Z', 'legacy_unverified'),
                    ('host:codex', 'codex', 1, 'weekly', 'ok', 88.0, '2026-12-22T10:00:00Z', 'legacy_unverified'),
                    ('deleted-legacy-acc', 'codex', 0, '5h', 'ok', 99.0, '2026-12-22T10:00:00Z', 'legacy_unverified')",
                [],
            )?;
            Ok(())
        })
        .expect("seed host:codex and invalid legacy rows");
        let host_limits = db
            .usage_limits()
            .expect("limits include matching host:codex only");
        assert_eq!(host_limits.windows.len(), 1);
        assert_eq!(host_limits.windows[0].account_id, "host:codex");
        assert_eq!(host_limits.windows[0].used_percent, Some(10.0));

        db.upsert_rate_limit_window(sample_window(
            "codex",
            "default:codex",
            "5h",
            12.0,
            "2026-12-22T10:01:00Z",
        ))
        .expect("default:codex allowed at gen 0");
        let limits = db
            .usage_limits()
            .expect("limits include default:codex and host:codex");
        assert_eq!(limits.windows.len(), 2);
        assert_eq!(limits.windows[0].account_id, "default:codex");
        assert_eq!(limits.windows[0].used_percent, Some(12.0));
        assert_eq!(limits.windows[1].account_id, "host:codex");
        assert_eq!(limits.windows[1].used_percent, Some(10.0));
    }

    #[test]
    fn write_usage_scoped_codex_probe_checks_probe_and_auth_generations_independently() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-probe", "codex", 1, None);
        let gen1 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-probe".to_string(),
            auth_generation: 1,
        };
        let gen2 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-probe".to_string(),
            auth_generation: 2,
        };

        assert!(
            !db.apply_quota_probe_scoped(
                "codex",
                &gen1,
                1,
                "2026-12-22T01:00:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    10.0,
                    "2026-12-22T01:00:00Z",
                )],
            )
            .expect("missing probe table returns false")
        );

        let err = db
            .apply_quota_probe_scoped(
                "codex",
                &RateLimitWriteScope {
                    provider: "claude".to_string(),
                    account_id: "codex-probe".to_string(),
                    auth_generation: 1,
                },
                1,
                "2026-12-22T01:00:00Z",
                vec![],
            )
            .expect_err("non-codex probe rejected");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "rate_limit_scope_mismatch",
                ..
            }
        ));

        let probe_1 = db
            .begin_quota_probe("codex", "codex-probe")
            .expect("probe 1");
        let probe_2 = db
            .begin_quota_probe("codex", "codex-probe")
            .expect("probe 2");
        assert!(
            db.apply_quota_probe_scoped(
                "codex",
                &gen1,
                probe_2,
                "2026-12-22T01:01:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    25.0,
                    "2026-12-22T01:01:00Z",
                )],
            )
            .expect("probe 2 gen 1")
        );
        assert!(
            !db.apply_quota_probe_scoped(
                "codex",
                &gen1,
                probe_1,
                "2026-12-22T01:02:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    99.0,
                    "2026-12-22T01:02:00Z",
                )],
            )
            .expect("stale probe 1 gen 1")
        );

        assert_eq!(
            db.bump_provider_account_auth_generation("codex-probe")
                .expect("bump"),
            2
        );
        let probe_3 = db
            .begin_quota_probe("codex", "codex-probe")
            .expect("probe 3");
        assert!(
            !db.apply_quota_probe_scoped(
                "codex",
                &gen1,
                probe_3,
                "2026-12-22T01:05:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    88.0,
                    "2026-12-22T01:05:00Z",
                )],
            )
            .expect("fresh probe 3 stale auth gen 1")
        );
        let after_stale = db.usage_limits().expect("limits after stale auth gen");
        assert!(
            after_stale.windows.is_empty(),
            "gen 1 window must be retired from active list after bump to gen 2"
        );
        let retired_gen1: (i64, Option<f64>, String, String) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT auth_generation, used_percent, observation_source, retired_reason
                     FROM rate_limit_window_history
                     WHERE account_id = 'codex-probe' AND window_id = 'weekly'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .map_err(Into::into)
            })
            .expect("retired gen 1 probe row");
        assert_eq!(
            retired_gen1,
            (
                1,
                Some(25.0),
                "official_cli".to_string(),
                "auth_generation_changed".to_string()
            )
        );

        assert!(
            db.apply_quota_probe_scoped(
                "codex",
                &gen2,
                probe_3,
                "2026-12-22T01:06:00Z",
                vec![sample_window(
                    "codex",
                    "codex-probe",
                    "weekly",
                    40.0,
                    "2026-12-22T01:06:00Z",
                )],
            )
            .expect("fresh probe 3 current auth gen 2")
        );
        let after_ok = db.usage_limits().expect("limits after gen 2");
        assert_eq!(after_ok.windows[0].used_percent, Some(40.0));
    }

    #[test]
    fn rate_limit_windows_enforce_monotonic_timestamps_and_epoch_reuse_guard() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let created = db
            .create_provider_account(&serde_json::json!({
                "id": "codex-life",
                "providerKind": "codex",
                "label": "Life Codex",
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
                "enabled": true,
            }))
            .expect("create account");
        assert_eq!(created["authGeneration"], 1);

        let gen1 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-life".to_string(),
            auth_generation: 1,
        };
        let invalid_ts_err = db
            .upsert_rate_limit_window_scoped(
                &gen1,
                sample_window("codex", "codex-life", "weekly", 10.0, "not-a-timestamp"),
            )
            .expect_err("invalid observed_at rejected");
        assert!(matches!(
            invalid_ts_err,
            DbError::InvalidInput {
                code: "invalid_rate_limit_window",
                ..
            }
        ));

        let reset_base = Utc::now() + Duration::days(7);
        let reset_iso = format_utc_secs(reset_base);
        let reset_same_period_iso = format_utc_secs(reset_base + Duration::seconds(30));
        let next_reset_iso = format_utc_secs(reset_base + Duration::days(7));

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "warning".to_string(),
                    used_percent: Some(40.0),
                    resets_at: Some(reset_iso.clone()),
                    window_minutes: None,
                    observed_at: Some("2026-12-22T11:00:00Z".to_string()),
                    session_id: Some("s1".to_string()),
                },
            )
            .expect("initial 11:00 write")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(90.0),
                    resets_at: Some(reset_iso.clone()),
                    window_minutes: None,
                    observed_at: Some("2026-12-22T10:00:00Z".to_string()),
                    session_id: Some("s-old".to_string()),
                },
            )
            .expect("older 10:00 ignored")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(95.0),
                    resets_at: Some(reset_iso),
                    window_minutes: None,
                    observed_at: Some("2026-12-22T11:00:00Z".to_string()),
                    session_id: Some("s-tie".to_string()),
                },
            )
            .expect("same-timestamp 11:00 ignored")
        );
        let after_ooo = db.usage_limits().expect("limits after out-of-order");
        assert_eq!(after_ooo.windows.len(), 1);
        assert_eq!(after_ooo.windows[0].used_percent, Some(40.0));
        assert_eq!(after_ooo.windows[0].status, "warning");
        assert_eq!(after_ooo.windows[0].observed_at, "2026-12-22T11:00:00Z");

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "limited".to_string(),
                    used_percent: None,
                    resets_at: Some(reset_same_period_iso),
                    window_minutes: None,
                    observed_at: Some("2026-12-22T11:05:00Z".to_string()),
                    session_id: Some("s1".to_string()),
                },
            )
            .expect("same-period status-only")
        );
        let same_period = db.usage_limits().expect("same period limits");
        assert_eq!(same_period.windows[0].used_percent, Some(40.0));
        assert_eq!(
            same_period.windows[0].used_percent_at.as_deref(),
            Some("2026-12-22T11:00:00Z")
        );

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "weekly".to_string(),
                    status: "ok".to_string(),
                    used_percent: None,
                    resets_at: Some(next_reset_iso),
                    window_minutes: None,
                    observed_at: Some("2026-12-22T11:10:00Z".to_string()),
                    session_id: Some("s1".to_string()),
                },
            )
            .expect("new reset period")
        );
        let new_period = db.usage_limits().expect("new period limits");
        assert_eq!(new_period.windows[0].used_percent, None);
        assert_eq!(new_period.windows[0].used_percent_at, None);

        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "account".to_string(),
                    status: "limited".to_string(),
                    used_percent: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: Some("2026-12-22T12:00:00Z".to_string()),
                    session_id: None,
                },
            )
            .expect("synthetic account limit")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "account".to_string(),
                    status: "ok".to_string(),
                    used_percent: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: Some("2026-12-22T11:30:00Z".to_string()),
                    session_id: None,
                },
            )
            .expect("stale account ok ignored")
        );
        assert!(
            db.usage_limits()
                .expect("still limited")
                .windows
                .iter()
                .any(|w| w.window_id == "account" && w.status == "limited")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen1,
                RecordRateLimitWindowInput {
                    account_id: "codex-life".to_string(),
                    provider: "codex".to_string(),
                    window_id: "account".to_string(),
                    status: "ok".to_string(),
                    used_percent: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: Some("2026-12-22T12:01:00Z".to_string()),
                    session_id: None,
                },
            )
            .expect("newer account ok clears")
        );
        assert!(
            !db.usage_limits()
                .expect("cleared")
                .windows
                .iter()
                .any(|w| w.window_id == "account")
        );

        assert_eq!(
            db.bump_provider_account_auth_generation("codex-life")
                .expect("bump to 2"),
            2
        );
        let gen2 = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-life".to_string(),
            auth_generation: 2,
        };
        assert!(
            db.upsert_rate_limit_window_scoped(
                &gen2,
                sample_window("codex", "codex-life", "5h", 22.0, "2026-12-22T12:05:00Z"),
            )
            .expect("gen 2 write")
        );
        let impact_before_delete = db
            .get_provider_account_impact("codex-life", false)
            .expect("impact");
        assert_eq!(impact_before_delete.preserved_records.usage_record_count, 2);

        db.delete_provider_account("codex-life")
            .expect("delete account");
        let recreated = db
            .create_provider_account(&serde_json::json!({
                "id": "codex-life",
                "providerKind": "codex",
                "label": "Life Codex Reborn",
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
                "enabled": true,
            }))
            .expect("recreate same id");
        assert_eq!(recreated["authGeneration"], 3);
        assert!(
            !db.upsert_rate_limit_window_scoped(
                &gen2,
                sample_window("codex", "codex-life", "5h", 99.0, "2026-12-22T13:00:00Z"),
            )
            .expect("old gen 2 write rejected after recreate")
        );
        let history_reasons: Vec<String> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT retired_reason FROM rate_limit_window_history
                     WHERE account_id = 'codex-life' ORDER BY auth_generation ASC",
                )?;
                let rows = stmt
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .expect("history reasons");
        assert_eq!(
            history_reasons,
            vec![
                "auth_generation_changed".to_string(),
                "account_deleted".to_string()
            ]
        );
    }

    #[test]
    fn codex_probe_strict_monotonic_excludes_reported_windows_from_stale_and_validates_observed_at()
    {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-eq", "codex", 1, None);
        let scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-eq".to_string(),
            auth_generation: 1,
        };
        let ts = "2026-12-22T10:00:00Z";
        let older_ts = "2026-12-22T09:59:00Z";
        let newer_ts = "2026-12-22T10:05:00Z";
        let omit_ts = "2026-12-22T10:10:00Z";
        let probe_1 = db.begin_quota_probe("codex", "codex-eq").expect("probe 1");
        assert!(
            db.apply_quota_probe_scoped(
                "codex",
                &scope,
                probe_1,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 20.0, ts)],
            )
            .expect("initial probe")
        );
        let probe_2 = db.begin_quota_probe("codex", "codex-eq").expect("probe 2");
        assert!(
            db.apply_quota_probe_scoped(
                "codex",
                &scope,
                probe_2,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 35.0, ts)],
            )
            .expect("same-timestamp probe")
        );
        let after_eq = db.usage_limits().expect("limits after same-ts probe");
        assert_eq!(after_eq.windows.len(), 1);
        assert_eq!(after_eq.windows[0].status, "ok");
        assert_eq!(after_eq.windows[0].used_percent, Some(20.0));

        let probe_3 = db.begin_quota_probe("codex", "codex-eq").expect("probe 3");
        let err = db
            .apply_quota_probe_scoped(
                "codex",
                &scope,
                probe_3,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 50.0, "bad-ts")],
            )
            .expect_err("invalid observed_at rejected before tx");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "invalid_rate_limit_window",
                ..
            }
        ));
        let after_invalid = db.usage_limits().expect("limits unchanged after bad ts");
        assert_eq!(after_invalid.windows[0].status, "ok");
        assert_eq!(after_invalid.windows[0].used_percent, Some(20.0));

        let probe_4 = db.begin_quota_probe("codex", "codex-eq").expect("probe 4");
        assert!(
            db.apply_quota_probe_scoped(
                "codex",
                &scope,
                probe_4,
                ts,
                vec![sample_window("codex", "codex-eq", "weekly", 90.0, older_ts)],
            )
            .expect("strictly older probe window ignored")
        );
        let after_older = db
            .usage_limits()
            .expect("limits after older reported window");
        assert_eq!(after_older.windows[0].status, "ok");
        assert_eq!(after_older.windows[0].used_percent, Some(20.0));

        let probe_5 = db.begin_quota_probe("codex", "codex-eq").expect("probe 5");
        assert!(
            db.apply_quota_probe_scoped(
                "codex",
                &scope,
                probe_5,
                newer_ts,
                vec![sample_window("codex", "codex-eq", "weekly", 35.0, newer_ts)],
            )
            .expect("strictly newer probe updates")
        );
        let after_newer = db.usage_limits().expect("limits after newer probe");
        assert_eq!(after_newer.windows[0].status, "ok");
        assert_eq!(after_newer.windows[0].used_percent, Some(35.0));

        let probe_6 = db.begin_quota_probe("codex", "codex-eq").expect("probe 6");
        assert!(
            db.apply_quota_probe_scoped("codex", &scope, probe_6, omit_ts, vec![])
                .expect("omitted window marked stale")
        );
        let after_omit = db.usage_limits().expect("limits after omission");
        assert_eq!(after_omit.windows[0].status, "stale");
        assert_eq!(after_omit.windows[0].used_percent, Some(35.0));
    }

    #[test]
    fn older_quota_probe_cannot_resurrect_an_omitted_window() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let id = "subscribed";
        insert_test_provider_account(&db, id, "codex", 1, None);
        let observed = "2026-12-01T00:00:00Z";
        let older = db.begin_quota_probe("codex", id).unwrap();
        let newer = db.begin_quota_probe("codex", id).unwrap();
        assert!(
            db.apply_quota_probe("codex", id, newer, observed, vec![])
                .unwrap()
        );
        let weekly = RecordRateLimitWindowInput {
            account_id: id.into(),
            provider: "codex".into(),
            window_id: "weekly".into(),
            status: "ok".into(),
            used_percent: Some(1.0),
            resets_at: None,
            window_minutes: None,
            observed_at: Some(observed.into()),
            session_id: None,
        };
        assert!(
            !db.apply_quota_probe("codex", id, older, observed, vec![weekly])
                .unwrap()
        );
        assert!(db.usage_limits().unwrap().windows.is_empty());
    }

    #[test]
    fn rate_limit_window_minutes_roundtrips_and_coalesces_on_omit() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        insert_test_provider_account(&db, "codex-wm", "codex", 1, None);
        let scope = RateLimitWriteScope {
            provider: "codex".to_string(),
            account_id: "codex-wm".to_string(),
            auth_generation: 1,
        };

        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope,
                RecordRateLimitWindowInput {
                    window_minutes: Some(300),
                    ..sample_window("codex", "codex-wm", "5h", 25.0, "2026-12-28T01:00:00Z")
                },
            )
            .expect("insert with window_minutes")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope,
                RecordRateLimitWindowInput {
                    window_minutes: None,
                    ..sample_window("codex", "codex-wm", "5h", 30.0, "2026-12-28T01:05:00Z")
                },
            )
            .expect("update without window_minutes")
        );
        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope,
                RecordRateLimitWindowInput {
                    window_minutes: Some(0),
                    ..sample_window("codex", "codex-wm", "unknown", 10.0, "2026-12-28T01:00:00Z")
                },
            )
            .expect("insert with non-positive window_minutes")
        );

        let windows = db.usage_limits().expect("read limits").windows;
        let w_5h = windows
            .iter()
            .find(|w| w.account_id == "codex-wm" && w.window_id == "5h")
            .expect("5h window");
        assert_eq!(w_5h.window_minutes, Some(300));
        let json_5h = serde_json::to_value(w_5h).expect("serialize 5h");
        assert_eq!(json_5h.get("windowMinutes").and_then(|v| v.as_i64()), Some(300));

        let w_unknown = windows
            .iter()
            .find(|w| w.account_id == "codex-wm" && w.window_id == "unknown")
            .expect("unknown window");
        assert_eq!(w_unknown.window_minutes, None);
        let json_unknown = serde_json::to_value(w_unknown).expect("serialize unknown");
        assert!(json_unknown.get("windowMinutes").is_none());

        assert!(
            db.upsert_rate_limit_window_scoped(
                &scope,
                RecordRateLimitWindowInput {
                    window_minutes: Some(10_080),
                    ..sample_window("codex", "codex-wm", "5h", 40.0, "2026-12-28T01:10:00Z")
                },
            )
            .expect("update with explicit window_minutes")
        );
        let updated = db
            .usage_limits()
            .expect("read updated limits")
            .windows
            .into_iter()
            .find(|w| w.account_id == "codex-wm" && w.window_id == "5h")
            .expect("updated 5h window");
        assert_eq!(updated.window_minutes, Some(10_080));
    }
}
