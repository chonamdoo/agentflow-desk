use std::fs;
use std::path::PathBuf;

use af_desk_db::migrate::DeskDb;
use af_desk_db::read::UsageReportFilters;
use af_desk_db::write_usage::RecordTurnUsageInput;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn csv_header_and_rows(csv: &str) -> (Vec<&str>, Vec<Vec<&str>>) {
    let mut lines = csv.lines();
    let header: Vec<&str> = lines.next().expect("csv header").split(',').collect();
    let rows = lines
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split(',').collect())
        .collect();
    (header, rows)
}

#[test]
fn latest_bot_conversation_input_tokens_reads_latest_row_and_prefers_last_context_tokens() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let bot_id = "bot-reseed";
    let conv_id = "conv-1";
    let session_id = format!("bot:{bot_id}:{conv_id}");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: session_id.clone(),
        turn_id: "t-1".to_string(),
        thread_id: conv_id.to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 5_000,
        output_tokens: 500,
        cache_read_tokens: 80_000,
        cache_write_tokens: 10_000,
        ts: Some("2026-12-03T10:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("turn 1");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: session_id.clone(),
        turn_id: "t-2".to_string(),
        thread_id: conv_id.to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 4_000,
        output_tokens: 500,
        cache_read_tokens: 78_000,
        cache_write_tokens: 10_000,
        ts: Some("2026-12-03T10:01:00Z".to_string()),
        ..Default::default()
    })
    .expect("turn 2");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: session_id.clone(),
        turn_id: "t-3-reseeded".to_string(),
        thread_id: conv_id.to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 2_000,
        output_tokens: 300,
        cache_read_tokens: 6_000,
        cache_write_tokens: 2_000,
        ts: Some("2026-12-03T10:02:00Z".to_string()),
        last_context_tokens: Some(10_000),
        ..Default::default()
    })
    .expect("turn 3");

    assert_eq!(
        db.latest_bot_conversation_input_tokens(bot_id, conv_id)
            .expect("after reseed"),
        10_000
    );

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: session_id.clone(),
        turn_id: "t-4-multistep".to_string(),
        thread_id: conv_id.to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 3_000,
        output_tokens: 1_500,
        cache_read_tokens: 90_000,
        cache_write_tokens: 12_000,
        ts: Some("2026-12-03T10:03:00Z".to_string()),
        api_request_count: Some(3),
        last_context_tokens: Some(35_000),
        ..Default::default()
    })
    .expect("turn 4");

    assert_eq!(
        db.latest_bot_conversation_input_tokens(bot_id, conv_id)
            .expect("multistep last_context_tokens"),
        35_000
    );

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: session_id.clone(),
        turn_id: "t-5-legacy".to_string(),
        thread_id: conv_id.to_string(),
        provider: "codex".to_string(),
        model: "gpt-5.4".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 12_000,
        output_tokens: 500,
        cache_read_tokens: 20_000,
        cache_write_tokens: 3_000,
        ts: Some("2026-12-03T10:04:00Z".to_string()),
        last_context_tokens: None,
        ..Default::default()
    })
    .expect("turn 5");

    assert_eq!(
        db.latest_bot_conversation_input_tokens(bot_id, conv_id)
            .expect("legacy fallback codex deduplicates cache_write"),
        32_000
    );

    for (idx, provider) in ["claude", "agy", "grok"].into_iter().enumerate() {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: session_id.clone(),
            turn_id: format!("t-6-legacy-{provider}"),
            thread_id: conv_id.to_string(),
            provider: provider.to_string(),
            model: "test-model".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            input_tokens: 12_000,
            output_tokens: 500,
            cache_read_tokens: 20_000,
            cache_write_tokens: 3_000,
            ts: Some(format!("2026-12-03T10:0{}:00Z", 5 + idx)),
            last_context_tokens: None,
            ..Default::default()
        })
        .expect("non-codex turn");
        assert_eq!(
            db.latest_bot_conversation_input_tokens(bot_id, conv_id)
                .expect("legacy fallback non-codex unchanged"),
            35_000,
            "{provider}"
        );
    }

    db.record_turn_usage(RecordTurnUsageInput {
        session_id,
        turn_id: "t-9-codex-underflow".to_string(),
        thread_id: conv_id.to_string(),
        provider: "codex".to_string(),
        model: "gpt-5.4".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 1_000,
        output_tokens: 500,
        cache_read_tokens: 20_000,
        cache_write_tokens: 3_000,
        ts: Some("2026-12-03T10:09:00Z".to_string()),
        last_context_tokens: None,
        ..Default::default()
    })
    .expect("codex underflow turn");
    assert_eq!(
        db.latest_bot_conversation_input_tokens(bot_id, conv_id)
            .expect("legacy fallback codex clamps uncached input at 0"),
        23_000
    );
}

#[test]
fn usage_ledger_persists_cache_metrics_idle_gap_and_exports_csv_columns() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-metrics".to_string(),
        turn_id: "turn-1".to_string(),
        thread_id: "th-main".to_string(),
        project_id: Some("p-1".to_string()),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "pm".to_string(),
        source: "user".to_string(),
        input_tokens: 3_000,
        output_tokens: 1_500,
        cache_read_tokens: 90_000,
        cache_write_tokens: 12_000,
        ts: Some("2026-12-03T10:00:00Z".to_string()),
        turn_kind: Some("normal".to_string()),
        api_request_count: Some(3),
        last_context_tokens: Some(35_000),
        cache_write_5m_tokens: Some(3_000),
        cache_write_1h_tokens: Some(9_000),
        idle_gap_ms: None,
        prefix_sha256: Some("A1B2C3D4E5F6".to_string()),
        peak_context_tokens: Some(42_000),
        started_at: Some(1_796_292_000_000),
        ..Default::default()
    })
    .expect("turn 1");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-metrics".to_string(),
        turn_id: "turn-2".to_string(),
        thread_id: "th-main".to_string(),
        project_id: Some("p-1".to_string()),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "pm".to_string(),
        source: "user".to_string(),
        input_tokens: 1_000,
        output_tokens: 400,
        cache_read_tokens: 34_000,
        cache_write_tokens: 2_000,
        ts: Some("2026-12-03T10:02:30Z".to_string()),
        turn_kind: Some("compaction".to_string()),
        api_request_count: Some(1),
        last_context_tokens: Some(37_000),
        cache_write_5m_tokens: None,
        cache_write_1h_tokens: None,
        idle_gap_ms: None,
        prefix_sha256: Some("a1b2c3d4e5f6".to_string()),
        peak_context_tokens: Some(37_000),
        started_at: Some(1_796_292_150_000),
        ..Default::default()
    })
    .expect("turn 2");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-metrics".to_string(),
        turn_id: "turn-3".to_string(),
        thread_id: "th-other".to_string(),
        project_id: Some("p-1".to_string()),
        provider: "codex".to_string(),
        model: "gpt-5.4".to_string(),
        role: "agent".to_string(),
        source: "automation".to_string(),
        input_tokens: 500,
        output_tokens: 100,
        ts: Some("2026-12-03T10:05:00Z".to_string()),
        ..Default::default()
    })
    .expect("turn 3");

    let csv = db
        .usage_csv_with_tz("2026-12-03", "2026-12-03", None, 0)
        .expect("csv");
    let (header, rows) = csv_header_and_rows(&csv);
    let expected_cols = [
        "ts",
        "sessionId",
        "turnId",
        "projectId",
        "provider",
        "model",
        "role",
        "inputTokens",
        "outputTokens",
        "cacheReadTokens",
        "cacheWriteTokens",
        "reasoningTokens",
        "reportedCostUsd",
        "costUsd",
        "costSource",
        "source",
        "threadId",
        "turnKind",
        "apiRequestCount",
        "lastContextTokens",
        "cacheWrite5mTokens",
        "cacheWrite1hTokens",
        "idleGapMs",
        "prefixSha256",
        "peakContextTokens",
        "startedAt",
    ];
    assert_eq!(header, expected_cols);
    assert_eq!(rows.len(), 3);

    let col = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .expect("column exists")
    };

    assert_eq!(rows[0][col("turnId")], "turn-1");
    assert_eq!(rows[0][col("source")], "user");
    assert_eq!(rows[0][col("threadId")], "th-main");
    assert_eq!(rows[0][col("turnKind")], "normal");
    assert_eq!(rows[0][col("apiRequestCount")], "3");
    assert_eq!(rows[0][col("lastContextTokens")], "35000");
    assert_eq!(rows[0][col("cacheWrite5mTokens")], "3000");
    assert_eq!(rows[0][col("cacheWrite1hTokens")], "9000");
    assert_eq!(rows[0][col("idleGapMs")], "");
    assert_eq!(rows[0][col("prefixSha256")], "a1b2c3d4e5f6");
    assert_eq!(rows[0][col("peakContextTokens")], "42000");
    assert_eq!(rows[0][col("startedAt")], "1796292000000");

    assert_eq!(rows[1][col("turnId")], "turn-2");
    assert_eq!(rows[1][col("source")], "user");
    assert_eq!(rows[1][col("threadId")], "th-main");
    assert_eq!(rows[1][col("turnKind")], "compaction");
    assert_eq!(rows[1][col("apiRequestCount")], "1");
    assert_eq!(rows[1][col("lastContextTokens")], "37000");
    assert_eq!(rows[1][col("cacheWrite5mTokens")], "2000");
    assert_eq!(rows[1][col("cacheWrite1hTokens")], "0");
    assert_eq!(rows[1][col("idleGapMs")], "150000");
    assert_eq!(rows[1][col("prefixSha256")], "a1b2c3d4e5f6");
    assert_eq!(rows[1][col("peakContextTokens")], "37000");
    assert_eq!(rows[1][col("startedAt")], "1796292150000");

    assert_eq!(rows[2][col("turnId")], "turn-3");
    assert_eq!(rows[2][col("source")], "automation");
    assert_eq!(rows[2][col("threadId")], "th-other");
    assert_eq!(rows[2][col("turnKind")], "normal");
    assert_eq!(rows[2][col("apiRequestCount")], "1");
    assert_eq!(rows[2][col("lastContextTokens")], "0");
    assert_eq!(rows[2][col("cacheWrite5mTokens")], "0");
    assert_eq!(rows[2][col("cacheWrite1hTokens")], "0");
    assert_eq!(rows[2][col("idleGapMs")], "");
    assert_eq!(rows[2][col("prefixSha256")], "");
    assert_eq!(rows[2][col("peakContextTokens")], "");
    assert_eq!(rows[2][col("startedAt")], "");
}

#[test]
fn cache_write_1h_tokens_priced_at_2x_base_input_rate() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-1h-price".to_string(),
        turn_id: "t-1h".to_string(),
        thread_id: "th-1h".to_string(),
        project_id: Some("p-1h".to_string()),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "pm".to_string(),
        source: "user".to_string(),
        input_tokens: 1_000_000,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 1_000_000,
        cache_write_5m_tokens: Some(200_000),
        cache_write_1h_tokens: Some(800_000),
        reported_cost_usd: None,
        ts: Some("2026-12-03T11:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("record 1h turn");

    let expected_usd = 5.7;
    let report = db
        .usage_report("2026-12-03", "2026-12-03", None)
        .expect("report");
    assert!(
        (report.totals.cost_usd - expected_usd).abs() < 1e-9,
        "expected {expected_usd} with 1h at 2x input, got {}",
        report.totals.cost_usd
    );

    let session = db.usage_session("s-1h-price").expect("session");
    assert!((session.totals.cost_usd - expected_usd).abs() < 1e-9);

    let project = db.usage_project("p-1h").expect("project");
    assert!((project.totals.cost_usd - expected_usd).abs() < 1e-9);

    let csv = db
        .usage_csv_with_tz("2026-12-03", "2026-12-03", None, 0)
        .expect("csv");
    assert!(csv.contains(",5.700000,estimated,"), "{csv}");
}

#[test]
fn usage_cache_metrics_migration_reopens_cleanly() {
    let dir = std::env::temp_dir().join(format!("af-db-cache-mig-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("desk.sqlite");

    let db1 = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open 1");
    db1.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-reopen".to_string(),
        turn_id: "t-reopen".to_string(),
        thread_id: "th-reopen".to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 100,
        output_tokens: 50,
        ts: Some("2026-12-03T12:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("insert");
    db1.close().expect("close");
    drop(db1);

    let db2 = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen");
    let row: (String, i64, i64, i64, i64, Option<i64>) = db2
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT turn_kind, api_request_count, last_context_tokens, cache_write_5m_tokens, cache_write_1h_tokens, idle_gap_ms
                 FROM usage_ledger
                 WHERE session_id = 's-reopen' AND turn_id = 't-reopen'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )?)
        })
        .expect("query reopened");
    assert_eq!(row, ("normal".to_string(), 1, 0, 0, 0, None));

    drop(db2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn usage_ledger_upgrades_pre_migration_db_and_preserves_legacy_rows_and_upsert_invariants() {
    let dir = std::env::temp_dir().join(format!("af-db-premig-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("desk.sqlite");

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("initial open");
        db.with_conn(|conn| {
            conn.execute_batch(
                "DROP TABLE usage_ledger;
                 CREATE TABLE usage_ledger (
                     session_id TEXT NOT NULL,
                     turn_id TEXT NOT NULL,
                     thread_id TEXT NOT NULL,
                     project_id TEXT,
                     provider TEXT NOT NULL,
                     account_id TEXT,
                     model TEXT NOT NULL,
                     role TEXT NOT NULL,
                     source TEXT NOT NULL,
                     automation_id TEXT,
                     input_tokens INTEGER NOT NULL DEFAULT 0,
                     output_tokens INTEGER NOT NULL DEFAULT 0,
                     cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                     cache_write_tokens INTEGER NOT NULL DEFAULT 0,
                     reasoning_tokens INTEGER NOT NULL DEFAULT 0,
                     reported_cost_usd REAL,
                     ts TEXT NOT NULL,
                     updated_at TEXT NOT NULL,
                     turn_kind TEXT NOT NULL DEFAULT 'normal',
                     api_request_count INTEGER NOT NULL DEFAULT 1,
                     last_context_tokens INTEGER NOT NULL DEFAULT 0,
                     cache_write_5m_tokens INTEGER NOT NULL DEFAULT 0,
                     cache_write_1h_tokens INTEGER NOT NULL DEFAULT 0,
                     idle_gap_ms INTEGER,
                     PRIMARY KEY (session_id, turn_id)
                 );
                 INSERT INTO usage_ledger (
                     session_id, turn_id, thread_id, provider, model, role, source,
                     input_tokens, output_tokens, ts, updated_at
                 ) VALUES (
                     's-legacy', 't-legacy', 'th-legacy', 'claude', 'claude-sonnet-5-5',
                     'pm', 'user', 1200, 300, '2026-12-03T09:00:00Z', '2026-12-03T09:00:00Z'
                 );",
            )?;
            Ok(())
        })
        .expect("simulate pre-migration table");
        db.close().expect("close pre-migration db");
    }

    let upgraded =
        DeskDb::open(&db_path, Some(&migrations_dir())).expect("upgrade pre-migration db");
    upgraded
        .record_turn_usage(RecordTurnUsageInput {
            session_id: "s-upgraded".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            provider: "claude".to_string(),
            model: "claude-sonnet-5-5".to_string(),
            role: "pm".to_string(),
            source: "user".to_string(),
            input_tokens: 1_500,
            output_tokens: 400,
            last_context_tokens: Some(30_000),
            peak_context_tokens: Some(50_000),
            prefix_sha256: Some("deadbeef".to_string()),
            started_at: Some(1_796_290_000_000),
            ts: Some("2026-12-03T09:05:00Z".to_string()),
            ..Default::default()
        })
        .expect("insert upgraded row");

    upgraded
        .record_turn_usage(RecordTurnUsageInput {
            session_id: "s-upgraded".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            provider: "claude".to_string(),
            model: "claude-sonnet-5-5".to_string(),
            role: "pm".to_string(),
            source: "user".to_string(),
            input_tokens: 1_500,
            output_tokens: 450,
            last_context_tokens: Some(20_000),
            peak_context_tokens: Some(25_000),
            prefix_sha256: None,
            started_at: Some(1_796_290_005_000),
            ts: Some("2026-12-03T09:05:05Z".to_string()),
            ..Default::default()
        })
        .expect("upsert replaces non-null fields and preserves omitted nullable fields");

    let csv = upgraded
        .usage_csv_with_tz("2026-12-03", "2026-12-03", None, 0)
        .expect("export upgraded csv");
    let (header, rows) = csv_header_and_rows(&csv);
    let col = |name: &str| header.iter().position(|h| *h == name).expect("column");
    assert_eq!(rows.len(), 2);

    assert_eq!(rows[0][col("turnId")], "t-legacy");
    assert_eq!(rows[0][col("prefixSha256")], "");
    assert_eq!(rows[0][col("peakContextTokens")], "");
    assert_eq!(rows[0][col("startedAt")], "");

    assert_eq!(rows[1][col("turnId")], "t-1");
    assert_eq!(rows[1][col("prefixSha256")], "deadbeef");
    assert_eq!(rows[1][col("peakContextTokens")], "25000");
    assert_eq!(rows[1][col("startedAt")], "1796290005000");

    upgraded.close().expect("close upgraded");
    drop(upgraded);
    let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("idempotent reopen");
    drop(reopened);
    let _ = fs::remove_dir_all(&dir);
}

fn record_two_usage_rows(db: &DeskDb) {
    for (index, input_tokens, output_tokens) in [(1, 1_200, 300), (2, 2_000, 500)] {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: format!("s-usage-{index}"),
            turn_id: format!("t-{index}"),
            thread_id: format!("th-{index}"),
            provider: "claude".to_string(),
            model: "claude-sonnet-5-5".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens,
            output_tokens,
            ts: Some(format!("2026-12-03T1{index}:00:00Z")),
            ..Default::default()
        })
        .expect("record usage");
    }
}

fn assert_usage_reads_see_two_rows(db: &DeskDb) {
    let day = "2026-12-03";
    let report = db
        .usage_report_with_filters(day, day, 0, UsageReportFilters::default())
        .expect("usage report");
    assert_eq!(report.totals.total_tokens, 4_000);
    assert_eq!(report.totals.sessions, 2);
    let breakdown = db
        .usage_af_run_breakdown_with_filters(day, day, 0, UsageReportFilters::default())
        .expect("run breakdown");
    assert!(breakdown.runs.is_empty());
    let csv = db
        .usage_csv_for_projects(day, day, None, None, 0)
        .expect("usage csv");
    assert_eq!(csv_header_and_rows(&csv).1.len(), 2);
}

#[test]
fn file_db_usage_reads_run_while_main_conn_is_held() {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    let dir = std::env::temp_dir().join(format!("af-usage-report-gate-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations_dir())).expect("open file db");
    record_two_usage_rows(&db);

    let reader = db.clone();
    let finished = db
        .with_conn(|_conn| {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                assert_usage_reads_see_two_rows(&reader);
                let _ = tx.send(());
            });
            Ok(rx.recv_timeout(Duration::from_secs(5)))
        })
        .expect("hold main connection");

    db.close().expect("close db");
    drop(db);
    let _ = fs::remove_dir_all(&dir);
    finished.expect("usage reads must finish while the main connection is held");
}

#[test]
fn memory_path_usage_reads_use_the_main_conn() {
    let db = DeskDb::open(std::path::Path::new(":memory:"), Some(&migrations_dir()))
        .expect("open memory path db");
    record_two_usage_rows(&db);
    assert_usage_reads_see_two_rows(&db);
}

#[test]
fn usage_report_preserves_account_daily_dates_and_avoids_double_counting() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_accounts (
                id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                vault_secret_ref, endpoint_url, enabled, priority, default_model, default_effort,
                created_at, updated_at, archived_at, auth_generation
            ) VALUES (
                'acc-work', 'claude', 'Work Old', 'subscription_cli', 'isolated_dir', '/tmp/work',
                NULL, NULL, 1, 0, NULL, NULL,
                '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', NULL, 1
            )",
            [],
        )?;
        conn.execute(
            "INSERT INTO provider_accounts (
                id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                vault_secret_ref, endpoint_url, enabled, priority, default_model, default_effort,
                created_at, updated_at, archived_at, auth_generation
            ) VALUES (
                'acc-acme-1', 'acme-future', 'Acme Primary', 'subscription_cli', 'isolated_dir', '/tmp/acme',
                NULL, NULL, 1, 0, NULL, NULL,
                '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', NULL, 1
            )",
            [],
        )?;
        Ok(())
    })
    .expect("seed accounts");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-work".to_string(),
        turn_id: "t-1".to_string(),
        thread_id: "th-1".to_string(),
        provider: "claude".to_string(),
        account_id: Some("acc-work".to_string()),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 1_000,
        output_tokens: 200,
        cache_read_tokens: 300,
        cache_write_tokens: 100,
        cache_write_5m_tokens: Some(100),
        cache_write_1h_tokens: Some(40),
        ts: Some("2026-12-01T14:59:59Z".to_string()),
        ..Default::default()
    })
    .expect("record work day 1");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-work".to_string(),
        turn_id: "t-1".to_string(),
        thread_id: "th-1".to_string(),
        provider: "CLAUDE".to_string(),
        account_id: Some("acc-work".to_string()),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 1_000,
        output_tokens: 200,
        cache_read_tokens: 300,
        cache_write_tokens: 100,
        cache_write_5m_tokens: Some(100),
        cache_write_1h_tokens: Some(40),
        ts: Some("2026-12-01T14:59:59Z".to_string()),
        ..Default::default()
    })
    .expect("replay work day 1");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-work".to_string(),
        turn_id: "t-2".to_string(),
        thread_id: "th-1".to_string(),
        provider: "claude-code".to_string(),
        account_id: Some("acc-work".to_string()),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 400,
        output_tokens: 100,
        ts: Some("2026-12-01T15:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("record work day 2 alias");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-host".to_string(),
        turn_id: "t-h1".to_string(),
        thread_id: "th-h1".to_string(),
        provider: "codex".to_string(),
        account_id: None,
        model: "gpt-5.4".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 500,
        output_tokens: 100,
        reported_cost_usd: Some(0.0),
        ts: Some("2026-12-02T01:00:00+09:00".to_string()),
        ..Default::default()
    })
    .expect("record host codex");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-acme".to_string(),
        turn_id: "t-a1".to_string(),
        thread_id: "th-a1".to_string(),
        provider: "acme-future".to_string(),
        account_id: Some("acc-acme-1".to_string()),
        model: "acme-v1".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 200,
        output_tokens: 50,
        ts: Some("2026-12-02T02:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("record future provider");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE provider_accounts SET label = 'Work Renamed' WHERE id = 'acc-work'",
            [],
        )?;
        Ok(())
    })
    .expect("rename account label");

    let report = db
        .usage_report_with_filters(
            "2026-12-01",
            "2026-12-02",
            540,
            UsageReportFilters::default(),
        )
        .expect("kst report");

    assert_eq!(report.by_provider.len(), 3);
    assert!(report.by_provider.iter().any(|b| b.key == "claude"));
    assert!(report.by_provider.iter().any(|b| b.key == "codex"));
    assert!(report.by_provider.iter().any(|b| b.key == "acme-future"));

    let work_acc = report
        .by_account
        .iter()
        .find(|b| b.provider == "claude" && b.account_id == "acc-work")
        .expect("work account");
    assert_eq!(work_acc.label, "Work Renamed");
    assert_eq!(work_acc.account_source.as_deref(), Some("account"));
    assert_eq!(work_acc.totals.turns, 2);
    assert_eq!(work_acc.totals.input_tokens, 1_400);
    assert_eq!(work_acc.totals.output_tokens, 300);
    assert_eq!(work_acc.totals.cache_read_tokens, 300);
    assert_eq!(work_acc.totals.cache_write_tokens, 100);
    assert_eq!(work_acc.totals.total_tokens, 2_100);

    let host_acc = report
        .by_account
        .iter()
        .find(|b| b.provider == "codex" && b.account_id == "default:codex")
        .expect("host codex account");
    assert_eq!(host_acc.account_source.as_deref(), Some("host"));
    assert_eq!(host_acc.totals.turns, 1);

    let acme_acc = report
        .by_account
        .iter()
        .find(|b| b.provider == "acme-future" && b.account_id == "acc-acme-1")
        .expect("acme account");
    assert_eq!(acme_acc.account_source.as_deref(), Some("account"));
    assert_eq!(acme_acc.totals.cost_status, "unknown");
    assert_eq!(acme_acc.totals.resolved_cost_usd, None);

    let sum_accounts: i64 = report
        .by_account
        .iter()
        .map(|b| b.totals.total_tokens)
        .sum();
    let sum_daily_accounts: i64 = report
        .daily_by_account
        .iter()
        .map(|r| r.totals.total_tokens)
        .sum();
    let sum_providers: i64 = report
        .by_provider
        .iter()
        .map(|b| b.totals.total_tokens)
        .sum();
    let sum_days: i64 = report.by_day.iter().map(|b| b.totals.total_tokens).sum();
    assert_eq!(sum_accounts, report.totals.total_tokens);
    assert_eq!(sum_daily_accounts, report.totals.total_tokens);
    assert_eq!(sum_providers, report.totals.total_tokens);
    assert_eq!(sum_days, report.totals.total_tokens);

    let work_d1 = report
        .daily_by_account
        .iter()
        .find(|r| r.date == "2026-12-01" && r.account_id == "acc-work")
        .expect("work day 1");
    assert_eq!(work_d1.totals.total_tokens, 1_600);
    let work_d2 = report
        .daily_by_account
        .iter()
        .find(|r| r.date == "2026-12-02" && r.account_id == "acc-work")
        .expect("work day 2");
    assert_eq!(work_d2.totals.total_tokens, 500);

    let series_keys: Vec<&str> = report.series.keys().map(String::as_str).collect();
    assert_eq!(
        series_keys,
        vec!["model", "project", "provider", "role", "source"]
    );
    for s in &report.account_series {
        let sum_daily: i64 = s.daily_tokens.iter().sum();
        assert_eq!(sum_daily, s.tokens, "series mismatch for {}", s.key);
    }

    let filtered = db
        .usage_report_with_filters(
            "2026-12-01",
            "2026-12-02",
            540,
            UsageReportFilters {
                account_id: Some("acc-work"),
                ..Default::default()
            },
        )
        .expect("filtered report");
    assert_eq!(filtered.query.account_id.as_deref(), Some("acc-work"));
    assert_eq!(filtered.totals.total_tokens, 2_100);
    assert_eq!(filtered.by_account.len(), 1);
    assert_eq!(
        filtered.top_sessions[0].account_id.as_deref(),
        Some("acc-work")
    );

    let cw_cost_details = af_desk_db::read::resolve_turn_cost_details(
        &af_desk_db::read::TurnCostInput {
            provider: "claude",
            model: "claude-sonnet-5-5",
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 100,
            cache_write_5m_tokens: 100,
            cache_write_1h_tokens: 40,
            reasoning_tokens: 0,
            reported_cost_usd: None,
        },
        &[],
    );
    let cw_cost_expected = af_desk_db::read::resolve_turn_cost_details(
        &af_desk_db::read::TurnCostInput {
            provider: "claude",
            model: "claude-sonnet-5-5",
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 100,
            cache_write_5m_tokens: 60,
            cache_write_1h_tokens: 40,
            reasoning_tokens: 0,
            reported_cost_usd: None,
        },
        &[],
    );
    assert_eq!(cw_cost_details, cw_cost_expected);

    let rfc_report = db
        .usage_report_with_filters(
            "2026-12-02T00:00:00+09:00",
            "2026-12-02T02:00:00+09:00",
            0,
            UsageReportFilters::default(),
        )
        .expect("rfc3339 offset report");
    assert_eq!(rfc_report.days, vec!["2026-12-01".to_string()]);
    let provider_series = rfc_report.series.get("provider").expect("provider series");
    for s in provider_series {
        let sum_daily: i64 = s.daily_tokens.iter().sum();
        assert_eq!(sum_daily, s.tokens, "rfc3339 drop for {}", s.key);
    }
    assert_eq!(rfc_report.totals.total_tokens, 1_100);

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-host-alias".to_string(),
        turn_id: "t-ha1".to_string(),
        thread_id: "th-ha1".to_string(),
        provider: "claude".to_string(),
        account_id: Some("default:claude-code".to_string()),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 150,
        output_tokens: 50,
        ts: Some("2026-12-02T03:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("record legacy host alias");
    let alias_report = db
        .usage_report_with_filters(
            "2026-12-01",
            "2026-12-02",
            540,
            UsageReportFilters {
                account_id: Some("default:claude"),
                ..Default::default()
            },
        )
        .expect("alias filtered report");
    assert_eq!(alias_report.totals.total_tokens, 200);
    assert_eq!(alias_report.by_account.len(), 1);
    assert_eq!(alias_report.by_account[0].account_id, "default:claude");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-cost-only".to_string(),
        turn_id: "t-cost-only".to_string(),
        thread_id: "th-cost-only".to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        reported_cost_usd: Some(0.25),
        ts: Some("2026-12-05T03:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("record cost without tokens");
    let cost_only_report = db
        .usage_report_with_filters("2026-12-05", "2026-12-05", 0, UsageReportFilters::default())
        .expect("cost only report");
    assert_eq!(cost_only_report.totals.total_tokens, 0);
    assert_eq!(cost_only_report.totals.unknown_token_turns, 1);
    assert_eq!(cost_only_report.top_sessions[0].unknown_token_turns, 1);

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-reasoning-outside".to_string(),
        turn_id: "t-reasoning-outside".to_string(),
        thread_id: "th-reasoning-outside".to_string(),
        provider: "openai-responses".to_string(),
        model: "gpt-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 1_000,
        output_tokens: 500,
        reasoning_tokens: 300,
        ts: Some("2026-12-06T03:00:00Z".to_string()),
        ..Default::default()
    })
    .expect("record reasoning outside output");
    let outside_totals = db
        .usage_report_with_filters("2026-12-06", "2026-12-06", 0, UsageReportFilters::default())
        .expect("reasoning outside report")
        .totals;
    assert_eq!(outside_totals.output_tokens, 500);
    assert_eq!(outside_totals.display_output_tokens, 800);
    assert_eq!(outside_totals.total_tokens, 1_800);
}
