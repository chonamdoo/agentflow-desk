#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration as StdDuration, SystemTime, UNIX_EPOCH};

use af_desk_db::doctor_probe::probe_readonly;
use af_desk_db::rusqlite::{Connection, params};
use af_desk_db::write_usage::{
    CodexCumulativeContext, RecordRateLimitWindowInput, RecordTurnUsageInput,
};
use af_desk_db::{DeskDb, SessionLatestUsage};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::{
    SessionReseedReason, evaluate_session_resume_policy, extract_cli_usage_snapshot,
};
use bytes::Bytes;
use chrono::{Duration, Utc};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "c37-usage-unknown-vs-zero-install-token-9876543210abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-c37-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct ServerFixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
}

impl ServerFixture {
    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "c37-e2e".to_string(),
                instance_id: format!("inst-{label}"),
                attach_port: None,
                headless_host: true,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
        Self {
            server,
            root,
            data_dir,
        }
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    async fn req_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, String) {
        let port = self.server.port();
        let socket = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"));
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn req_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let (status, raw) = self.req_raw(method, path, body).await;
        let parsed = serde_json::from_str(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_session_idle(&self, session_id: &str, min_turns: usize) -> Value {
        tokio::time::timeout(StdDuration::from_secs(15), async {
            loop {
                let (status, snap) = self
                    .req_json(
                        Method::GET,
                        &format!("/api/sessions/{session_id}/snapshot"),
                        None,
                    )
                    .await;
                assert_eq!(status, StatusCode::OK);
                let done_turns = snap["turns"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter(|t| {
                                t["status"] != "running"
                                    && t["status"] != "starting"
                                    && t["status"] != "queued"
                            })
                            .count()
                    })
                    .unwrap_or(0);
                if snap["session"]["status"] == "idle" && done_turns >= min_turns {
                    return snap;
                }
                tokio::time::sleep(StdDuration::from_millis(25)).await;
            }
        })
        .await
        .expect("wait session idle")
    }

    async fn restart(self, label: &str, fake_cli: Option<PathBuf>) -> Self {
        let root = self.root;
        let data_dir = self.data_dir;
        self.server.shutdown().await;
        let lock_dir = root.join("lock");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "c37-e2e".to_string(),
                instance_id: format!("inst-{label}-restarted"),
                attach_port: None,
                headless_host: true,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("respawn server");
        if let Some(cli) = fake_cli {
            server.set_test_provider_bin(Some(cli));
        }
        Self {
            server,
            root,
            data_dir,
        }
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn fresh_db_distinguishes_no_data_from_observed_zero_across_usage_and_budgets() {
    let fx = ServerFixture::start("fresh-db").await;
    let (st, _) = fx
        .req_json(
            Method::PUT,
            "/api/usage/settings",
            Some(json!({
                "timezone": "UTC",
                "prices": [],
                "budgets": [{
                    "id": "b-daily-fresh",
                    "projectId": null,
                    "period": "daily",
                    "limitUsd": 10.0,
                    "warnAtPercent": 80,
                    "enabled": true
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let today = Utc::now().format("%Y-%m-%d").to_string();
    let (st, report) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(report["totals"]["turns"], 0);
    assert_eq!(report["totals"]["costUsd"], 0.0);
    assert!(report["totals"]["resolvedCostUsd"].is_null());
    assert_eq!(report["totals"]["costStatus"], "no_data");
    assert!(report["averages"]["perSessionUsd"].is_null());
    assert!(report["averages"]["perMergedPrUsd"].is_null());
    assert_eq!(report["averages"]["costStatus"], "no_data");

    let (st, breakdown) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/breakdown?groupBy=provider&from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(breakdown["totals"]["costUsd"].is_null());
    assert!(breakdown["totals"]["resolvedCostUsd"].is_null());
    assert_eq!(breakdown["totals"]["costStatus"], "no_data");
    assert!(breakdown["afRunSummary"]["costUsd"].is_null());

    let (st, budgets) = fx.req_json(Method::GET, "/api/usage/budgets", None).await;
    assert_eq!(st, StatusCode::OK);
    let b0 = &budgets["budgets"][0];
    assert_eq!(b0["spentUsd"], 0.0);
    assert_eq!(b0["knownSpentUsd"], 0.0);
    assert!(b0["resolvedSpentUsd"].is_null());
    assert!(b0["resolvedPercent"].is_null());
    assert_eq!(b0["turns"], 0);
    assert_eq!(b0["unpricedTurns"], 0);
    assert_eq!(b0["costStatus"], "no_data");
    assert_eq!(b0["evaluationStatus"], "no_usage");
    assert_eq!(b0["state"], "ok");

    let (st, sess) = fx
        .req_json(Method::GET, "/api/usage/sessions/never-ran", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sess["turns"], 0);
    assert!(sess["totals"]["resolvedCostUsd"].is_null());
    assert_eq!(sess["totals"]["costStatus"], "no_data");

    fx.finish().await;
}

#[tokio::test]
async fn observed_zero_is_distinct_from_unpriced_and_partial_across_all_three_providers() {
    let fx = ServerFixture::start("zero-vs-unpriced").await;
    let db = fx.open_db();
    let now_ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let today = Utc::now().format("%Y-%m-%d").to_string();

    let (st, _) = fx
        .req_json(
            Method::PUT,
            "/api/usage/settings",
            Some(json!({
                "timezone": "UTC",
                "prices": [],
                "budgets": [
                    {
                        "id": "b-proj-zero",
                        "projectId": "p-zero",
                        "period": "daily",
                        "limitUsd": 5.0,
                        "warnAtPercent": 80,
                        "enabled": true
                    },
                    {
                        "id": "b-proj-unpriced",
                        "projectId": "p-unpriced",
                        "period": "daily",
                        "limitUsd": 5.0,
                        "warnAtPercent": 80,
                        "enabled": true
                    },
                    {
                        "id": "b-proj-partial",
                        "projectId": "p-partial",
                        "period": "daily",
                        "limitUsd": 5.0,
                        "warnAtPercent": 80,
                        "enabled": true
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    db.with_conn(|conn| {
        for (pid, name) in [
            ("p-zero", "Zero Observed"),
            ("p-unpriced", "Unpriced Only"),
            ("p-partial", "Partial Priced"),
        ] {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at)
                 VALUES (?1, 'local', ?2, ?1, '/tmp', 1, ?3, ?3)",
                params![pid, name, now_ts],
            )?;
        }
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, pr, created_at, updated_at)
             VALUES ('s-unpriced-merged', 'p-unpriced', 'agent', '{\"kind\":\"user\"}', 'Unpriced PR', 'Unpriced PR', 'wk-u', '{}', 'agy', 'auto', 'idle', '/tmp', '{\"number\":7,\"url\":\"https://example.invalid/pr/7\",\"state\":\"merged\"}', ?1, ?1)",
            params![now_ts],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, pr, created_at, updated_at)
             VALUES ('s-zero-merged', 'p-zero', 'agent', '{\"kind\":\"user\"}', 'Zero PR', 'Zero PR', 'wk-z', '{}', 'claude', 'auto', 'idle', '/tmp', '{\"number\":8,\"url\":\"https://example.invalid/pr/8\",\"state\":\"merged\"}', ?1, ?1)",
            params![now_ts],
        )?;
        Ok(())
    })
    .expect("seed projects and sessions");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-zero-merged".to_string(),
        turn_id: "t-zero".to_string(),
        thread_id: "th-zero".to_string(),
        project_id: Some("p-zero".to_string()),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 0,
        output_tokens: 0,
        reported_cost_usd: Some(0.0),
        ts: Some(now_ts.clone()),
        ..Default::default()
    })
    .expect("record observed zero");

    for (idx, (provider, model)) in [
        ("claude", "default"),
        ("codex", "mystery-codex-99"),
        ("agy", "mystery-agy-99"),
    ]
    .iter()
    .enumerate()
    {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-unpriced-merged".to_string(),
            turn_id: format!("t-unpriced-{idx}"),
            thread_id: "th-unpriced".to_string(),
            project_id: Some("p-unpriced".to_string()),
            provider: (*provider).to_string(),
            model: (*model).to_string(),
            role: "agent".to_string(),
            source: "automation".to_string(),
            automation_id: Some("auto-unpriced".to_string()),
            input_tokens: 50_000,
            output_tokens: 5_000,
            reported_cost_usd: None,
            ts: Some(now_ts.clone()),
            ..Default::default()
        })
        .expect("record unpriced");
    }

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-partial".to_string(),
        turn_id: "t-partial-known".to_string(),
        thread_id: "th-partial".to_string(),
        project_id: Some("p-partial".to_string()),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 1000,
        output_tokens: 500,
        reported_cost_usd: Some(1.25),
        ts: Some(now_ts.clone()),
        ..Default::default()
    })
    .expect("record partial known");
    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-partial".to_string(),
        turn_id: "t-partial-unknown".to_string(),
        thread_id: "th-partial".to_string(),
        project_id: Some("p-partial".to_string()),
        provider: "codex".to_string(),
        model: "mystery-codex-99".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 20_000,
        output_tokens: 5_000,
        reported_cost_usd: None,
        ts: Some(now_ts.clone()),
        ..Default::default()
    })
    .expect("record partial unknown");

    let (st, zero_report) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}&projectId=p-zero"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(zero_report["totals"]["turns"], 1);
    assert_eq!(zero_report["totals"]["unpricedTurns"], 0);
    assert_eq!(zero_report["totals"]["resolvedCostUsd"], 0.0);
    assert_eq!(zero_report["totals"]["costStatus"], "reported");
    assert_eq!(zero_report["averages"]["perSessionUsd"], 0.0);
    assert_eq!(zero_report["averages"]["perMergedPrUsd"], 0.0);
    assert_eq!(zero_report["topSessions"][0]["resolvedCostUsd"], 0.0);
    assert_eq!(zero_report["topSessions"][0]["costStatus"], "reported");
    assert_eq!(zero_report["series"]["provider"][0]["resolvedCostUsd"], 0.0);
    assert_eq!(
        zero_report["series"]["provider"][0]["dailyResolvedCostUsd"][0],
        0.0
    );

    let (st, mixed) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mixed["totals"]["costStatus"], "partial");
    assert_eq!(mixed["averages"]["mergedPrs"], 2);
    for key in ["perSessionUsd", "perMergedPrUsd"] {
        assert_eq!(mixed["averages"].get(key), Some(&serde_json::Value::Null));
    }

    let (st, unpriced_report) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}&projectId=p-unpriced"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(unpriced_report["totals"]["turns"], 3);
    assert_eq!(unpriced_report["totals"]["unpricedTurns"], 3);
    assert!(unpriced_report["totals"]["resolvedCostUsd"].is_null());
    assert_eq!(unpriced_report["totals"]["costStatus"], "unknown");
    assert!(unpriced_report["averages"]["perSessionUsd"].is_null());
    assert!(unpriced_report["averages"]["perMergedPrUsd"].is_null());
    assert_eq!(unpriced_report["topSessions"][0]["unpricedTurns"], 3);
    assert!(unpriced_report["topSessions"][0]["resolvedCostUsd"].is_null());
    assert_eq!(unpriced_report["topSessions"][0]["costStatus"], "unknown");
    assert!(unpriced_report["automations"]["automationResolvedCostUsd"].is_null());
    assert_eq!(unpriced_report["automations"]["automationUnpricedTurns"], 3);
    assert!(unpriced_report["automations"]["byAutomation"][0]["resolvedCostUsd"].is_null());
    assert_eq!(
        unpriced_report["automations"]["byAutomation"][0]["costStatus"],
        "unknown"
    );
    for entry in unpriced_report["series"]["provider"]
        .as_array()
        .expect("provider series")
    {
        assert!(entry["resolvedCostUsd"].is_null());
        assert_eq!(entry["costStatus"], "unknown");
        assert_eq!(entry["unpricedTurns"], 1);
        assert!(entry["dailyResolvedCostUsd"][0].is_null());
    }

    let (st, budgets) = fx.req_json(Method::GET, "/api/usage/budgets", None).await;
    assert_eq!(st, StatusCode::OK);
    let list = budgets["budgets"].as_array().expect("budgets");
    let find_b = |id: &str| {
        list.iter()
            .find(|b| b["budget"]["id"] == id)
            .unwrap_or_else(|| panic!("missing budget {id}"))
    };
    let b_zero = find_b("b-proj-zero");
    assert_eq!(b_zero["resolvedSpentUsd"], 0.0);
    assert_eq!(b_zero["resolvedPercent"], 0.0);
    assert_eq!(b_zero["costStatus"], "reported");
    assert_eq!(b_zero["evaluationStatus"], "evaluated");
    assert_eq!(b_zero["unpricedTurns"], 0);

    let b_unpriced = find_b("b-proj-unpriced");
    assert_eq!(b_unpriced["spentUsd"], 0.0);
    assert!(b_unpriced["resolvedSpentUsd"].is_null());
    assert!(b_unpriced["resolvedPercent"].is_null());
    assert_eq!(b_unpriced["costStatus"], "unknown");
    assert_eq!(b_unpriced["evaluationStatus"], "unknown_unpriced");
    assert_eq!(b_unpriced["unpricedTurns"], 3);
    assert_eq!(b_unpriced["pricedTurns"], 0);

    let b_partial = find_b("b-proj-partial");
    assert_eq!(b_partial["spentUsd"], 1.25);
    assert_eq!(b_partial["knownSpentUsd"], 1.25);
    assert!(b_partial["resolvedSpentUsd"].is_null());
    assert!(b_partial["resolvedPercent"].is_null());
    assert_eq!(b_partial["costStatus"], "partial");
    assert_eq!(b_partial["evaluationStatus"], "partial_unpriced");
    assert_eq!(b_partial["pricedTurns"], 1);
    assert_eq!(b_partial["unpricedTurns"], 1);

    let (st, csv) = fx
        .req_raw(
            Method::GET,
            &format!("/api/usage/export.csv?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let zero_line = csv
        .lines()
        .find(|line| line.contains(",t-zero,"))
        .expect("zero csv line");
    assert!(zero_line.contains(",0.000000,0.000000,reported,"));
    for idx in 0..3 {
        let tid = format!(",t-unpriced-{idx},");
        let line = csv
            .lines()
            .find(|line| line.contains(&tid))
            .expect("unpriced csv line");
        assert!(line.contains(",,,unpriced,"));
    }

    fx.finish().await;
}

#[tokio::test]
async fn deduplicates_retransmits_respects_month_boundary_model_switch_and_limit_recovery() {
    let fx = ServerFixture::start("dedup-boundary-limits").await;
    let db = fx.open_db();

    for _ in 0..3 {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-retransmit".to_string(),
            turn_id: "t-dup-1".to_string(),
            thread_id: "th-1".to_string(),
            provider: "claude".to_string(),
            model: "claude-sonnet-5-5".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 1_000,
            output_tokens: 200,
            reported_cost_usd: Some(0.15),
            ts: Some("2026-11-30T14:59:59Z".to_string()),
            ..Default::default()
        })
        .expect("upsert duplicate claude turn");
    }

    let codex_ctx = CodexCumulativeContext {
        codex_thread_id: "codex-retransmit-th".to_string(),
        is_resumed: false,
        is_cumulative: true,
    };
    for _ in 0..2 {
        db.record_turn_usage_and_limits(
            Some(RecordTurnUsageInput {
                session_id: "s-retransmit".to_string(),
                turn_id: "t-switch-2".to_string(),
                thread_id: "th-1".to_string(),
                provider: "codex".to_string(),
                model: "mystery-switched-model".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                input_tokens: 500,
                output_tokens: 100,
                reported_cost_usd: None,
                ts: Some("2026-11-30T15:00:00Z".to_string()),
                ..Default::default()
            }),
            Some(codex_ctx.clone()),
            Vec::new(),
        )
        .expect("upsert duplicate codex turn");
    }

    let (st, nov_kst) = fx
        .req_json(
            Method::GET,
            "/api/usage/report?from=2026-11-01&to=2026-11-30&tzOffsetMinutes=540",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(nov_kst["totals"]["turns"], 1);
    assert_eq!(nov_kst["totals"]["inputTokens"], 1_000);
    assert_eq!(nov_kst["totals"]["resolvedCostUsd"], 0.15);
    assert_eq!(nov_kst["totals"]["costStatus"], "reported");

    let (st, dec_kst) = fx
        .req_json(
            Method::GET,
            "/api/usage/report?from=2026-12-01&to=2026-12-31&tzOffsetMinutes=540",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dec_kst["totals"]["turns"], 1);
    assert_eq!(dec_kst["totals"]["inputTokens"], 500);
    assert_eq!(dec_kst["totals"]["unpricedTurns"], 1);
    assert!(dec_kst["totals"]["resolvedCostUsd"].is_null());
    assert_eq!(dec_kst["totals"]["costStatus"], "unknown");

    let (st, sess) = fx
        .req_json(Method::GET, "/api/usage/sessions/s-retransmit", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sess["turns"], 2);
    assert_eq!(sess["totals"]["unpricedTurns"], 1);
    assert!(sess["totals"]["resolvedCostUsd"].is_null());
    assert_eq!(sess["totals"]["costStatus"], "partial");

    for (id, provider) in [("acc-claude-rec", "claude"), ("acc-codex-zero", "codex")] {
        let (st, created) = fx
            .req_json(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": id,
                    "label": id,
                    "providerKind": provider,
                    "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir",
                    "profileDir": format!("profiles/{id}")
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let past_reset =
        (Utc::now() - Duration::minutes(10)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let next_reset =
        (Utc::now() + Duration::hours(5)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let obs_past =
        (Utc::now() - Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let obs_now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

    db.upsert_rate_limit_window(RecordRateLimitWindowInput {
        account_id: "acc-claude-rec".to_string(),
        provider: "claude".to_string(),
        window_id: "5h".to_string(),
        status: "limited".to_string(),
        used_percent: Some(100.0),
        resets_at: Some(past_reset),
        observed_at: Some(obs_past),
        session_id: None,
    })
    .expect("seed expired limit");

    let (st, limits_expired) = fx.req_json(Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st, StatusCode::OK);
    let w_exp = limits_expired["windows"]
        .as_array()
        .expect("windows")
        .iter()
        .find(|w| w["accountId"] == "acc-claude-rec")
        .expect("expired window");
    assert_eq!(w_exp["status"], "expired");
    assert_eq!(w_exp["stale"], true);
    assert_eq!(w_exp["usedPercent"], 100.0);

    db.upsert_rate_limit_window(RecordRateLimitWindowInput {
        account_id: "acc-claude-rec".to_string(),
        provider: "claude".to_string(),
        window_id: "5h".to_string(),
        status: "ok".to_string(),
        used_percent: None,
        resets_at: Some(next_reset.clone()),
        observed_at: Some(obs_now.clone()),
        session_id: None,
    })
    .expect("recover without percent");
    db.upsert_rate_limit_window(RecordRateLimitWindowInput {
        account_id: "acc-codex-zero".to_string(),
        provider: "codex".to_string(),
        window_id: "5h".to_string(),
        status: "ok".to_string(),
        used_percent: Some(0.0),
        resets_at: Some(next_reset),
        observed_at: Some(obs_now),
        session_id: None,
    })
    .expect("recover with observed zero percent");

    let (st, limits_after) = fx.req_json(Method::GET, "/api/usage/limits", None).await;
    assert_eq!(st, StatusCode::OK);
    let windows = limits_after["windows"].as_array().expect("windows");
    let w_unknown_pct = windows
        .iter()
        .find(|w| w["accountId"] == "acc-claude-rec")
        .expect("claude recovered");
    assert_eq!(w_unknown_pct["status"], "ok");
    assert_eq!(w_unknown_pct["stale"], false);
    assert!(w_unknown_pct["usedPercent"].is_null());

    let w_zero_pct = windows
        .iter()
        .find(|w| w["accountId"] == "acc-codex-zero")
        .expect("codex zero pct");
    assert_eq!(w_zero_pct["status"], "ok");
    assert_eq!(w_zero_pct["usedPercent"], 0.0);

    fx.finish().await;
}

#[tokio::test]
async fn diagnostics_incidents_and_exports_redact_tokens_and_omit_user_input() {
    let fx = ServerFixture::start("diag-export-redact").await;
    let db = fx.open_db();
    let anthropic_secret = format!("{}{}", "sk-ant-api03-", "secret_c37_token_value_1234567890");
    let github_secret = format!("{}{}", "ghp_", "0123456789abcdef0123456789abcdef0123");
    let user_prompt = "PRIVATE_USER_INPUT_NEVER_EXPOSE_IN_DIAGNOSTICS";

    let (st, render_resp) = fx
        .req_json(
            Method::POST,
            "/api/af/diagnostics/render",
            Some(json!({
                "projectId": "p1",
                "note": format!("bearer {TOKEN} and {anthropic_secret}"),
                "apiKey": github_secret,
                "userInput": user_prompt,
                "prompt": user_prompt
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let render_text = serde_json::to_string(&render_resp).expect("serialize render");
    assert!(!render_text.contains(TOKEN));
    assert!(!render_text.contains(&anthropic_secret));
    assert!(!render_text.contains(&github_secret));
    assert!(!render_text.contains(user_prompt));

    let (st, diag_resp) = fx.req_json(Method::GET, "/api/af/diagnostics", None).await;
    assert_eq!(st, StatusCode::OK);
    let diag_text = serde_json::to_string(&diag_resp).expect("serialize diag");
    assert!(!diag_text.contains(TOKEN));
    assert!(!diag_text.contains(&anthropic_secret));
    assert!(!diag_text.contains(&github_secret));
    assert!(!diag_text.contains(user_prompt));

    let (st, inc_resp) = fx
        .req_json(
            Method::POST,
            "/api/af/incidents/report",
            Some(json!({
                "title": "Diagnostic incident",
                "summary": format!("Failed with {anthropic_secret} and {TOKEN}"),
                "accessToken": github_secret,
                "userInput": user_prompt
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let inc_text = serde_json::to_string(&inc_resp).expect("serialize incident");
    assert!(!inc_text.contains(TOKEN));
    assert!(!inc_text.contains(&anthropic_secret));
    assert!(!inc_text.contains(&github_secret));
    assert!(!inc_text.contains(user_prompt));

    let (st, inc_list) = fx.req_json(Method::GET, "/api/af/incidents", None).await;
    assert_eq!(st, StatusCode::OK);
    let inc_list_text = serde_json::to_string(&inc_list).expect("serialize incident list");
    assert!(!inc_list_text.contains(TOKEN));
    assert!(!inc_list_text.contains(&anthropic_secret));
    assert!(!inc_list_text.contains(&github_secret));
    assert!(!inc_list_text.contains(user_prompt));

    let disk_incidents =
        fs::read_to_string(fx.data_dir.join("af-incidents.json")).expect("read incidents disk");
    assert!(!disk_incidents.contains(TOKEN));
    assert!(!disk_incidents.contains(&anthropic_secret));
    assert!(!disk_incidents.contains(&github_secret));
    assert!(!disk_incidents.contains(user_prompt));

    let today = Utc::now().format("%Y-%m-%d").to_string();
    let now_ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    db.record_turn_usage(RecordTurnUsageInput {
        session_id: format!("sess:{anthropic_secret}"),
        turn_id: "t-secret-meta".to_string(),
        thread_id: "th-secret".to_string(),
        provider: "claude".to_string(),
        model: "default".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 100,
        output_tokens: 50,
        reported_cost_usd: None,
        ts: Some(now_ts),
        ..Default::default()
    })
    .expect("record turn with secret session id");

    let (st, csv) = fx
        .req_raw(
            Method::GET,
            &format!("/api/usage/export.csv?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!csv.contains(&anthropic_secret));

    db.create_automation(&json!({
        "id": "auto-sec-1",
        "name": "Export check",
        "description": format!("Check release with {github_secret} and {TOKEN}"),
        "enabled": false,
        "trigger": { "kind": "manual" },
        "action": {
            "kind": "agent",
            "prompt": format!("Run audit with {github_secret}"),
            "apiKey": anthropic_secret
        },
        "target": {},
        "guards": {}
    }))
    .expect("create automation");

    let (st, auto_export) = fx
        .req_json(Method::GET, "/api/automations/export", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let auto_text = serde_json::to_string(&auto_export).expect("serialize auto export");
    assert!(!auto_text.contains(TOKEN));
    assert!(!auto_text.contains(&github_secret));
    assert!(!auto_text.contains(&anthropic_secret));

    let files = af_desk_server::automation_engine::extract_import_source_files(&auto_export)
        .expect("decode exported ZIP");
    let (_, body) = files
        .iter()
        .find(|(name, _)| name == "export-check.md")
        .expect("export check");
    assert!(body.contains("Run audit with "));
    assert!(!body.contains(TOKEN));
    assert!(!body.contains(&github_secret));
    assert!(!body.contains(&anthropic_secret));
    assert!(!body.contains("apiKey"));
    let (st, single) = fx
        .req_json(Method::GET, "/api/automations/auto-sec-1/export", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        single,
        json!({"fileName": "export-check.md", "markdown": body})
    );

    fx.finish().await;
}

#[test]
fn bot_skill_health_distinguishes_no_data_unknown_and_priced_cost() {
    let root = temp_dir("bot-health-unknown-vs-zero");
    let db = DeskDb::open(
        &root.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let now_ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let now_ms = Utc::now().timestamp_millis();

    db.with_conn(|conn| {
        let soul_sha = "0".repeat(64);
        for (id, slug, name) in [
            ("bot-empty", "empty-bot", "Empty Bot"),
            ("bot-unpriced", "unpriced-bot", "Unpriced Bot"),
            ("bot-priced", "priced-bot", "Priced Bot"),
        ] {
            conn.execute(
                "INSERT INTO bots (
                    bot_id, slug, display_name, kind, role, soul_sha256,
                    autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, 'specialist', 'worker', ?4, 0, 1, 1, 'active', ?5, ?5)",
                params![id, slug, name, soul_sha, now_ms],
            )?;
        }
        Ok(())
    })
    .expect("seed bots");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-unpriced".to_string(),
        turn_id: "t-bu-1".to_string(),
        thread_id: "th-bu".to_string(),
        provider: "agy".to_string(),
        model: "mystery-bot-model".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 10_000,
        output_tokens: 1_000,
        reported_cost_usd: None,
        ts: Some(now_ts.clone()),
        ..Default::default()
    })
    .expect("record unpriced bot turn");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-priced".to_string(),
        turn_id: "t-bp-1".to_string(),
        thread_id: "th-bp".to_string(),
        provider: "codex".to_string(),
        model: "gpt-5.4".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        input_tokens: 100_000,
        output_tokens: 10_000,
        reported_cost_usd: None,
        ts: Some(now_ts),
        ..Default::default()
    })
    .expect("record priced bot turn");

    let summary = db.bot_skill_health_summary(7).expect("bot skill health");
    let find_bot = |id: &str| {
        summary
            .bots
            .iter()
            .find(|b| b.bot_id == id)
            .unwrap_or_else(|| panic!("missing bot {id}"))
    };
    let empty = find_bot("bot-empty");
    assert_eq!(empty.usage_turns, 0);
    assert_eq!(empty.unpriced_turns, 0);
    assert_eq!(empty.resolved_cost_usd, None);
    assert_eq!(empty.cost_status, "no_data");

    let unpriced = find_bot("bot-unpriced");
    assert_eq!(unpriced.usage_turns, 1);
    assert_eq!(unpriced.unpriced_turns, 1);
    assert_eq!(unpriced.resolved_cost_usd, None);
    assert_eq!(unpriced.cost_status, "unknown");

    let priced = find_bot("bot-priced");
    assert_eq!(priced.usage_turns, 1);
    assert_eq!(priced.unpriced_turns, 0);
    assert_eq!(priced.resolved_cost_usd, Some(0.4));
    assert_eq!(priced.cost_status, "estimated");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn doctor_probe_distinguishes_missing_unmigrated_and_empty_migrated_dbs() {
    let root = temp_dir("doctor-unknown-vs-zero");
    let mig_dir = af_desk_db::test_support::migrations_dir();

    let missing_path = root.join("missing.db");
    let missing = probe_readonly(&missing_path, Some(&mig_dir));
    assert!(!missing.exists);
    assert_eq!(missing.observed_schema_version, None);
    assert_eq!(missing.observed_applied_migrations, None);
    assert_eq!(missing.tables_observed, None);
    assert_eq!(missing.storage.db_bytes_observed, None);

    let unmigrated_path = root.join("unmigrated.db");
    let raw_conn = Connection::open(&unmigrated_path).expect("create bare sqlite");
    raw_conn
        .execute_batch("CREATE TABLE unrelated_stub (id INTEGER PRIMARY KEY);")
        .expect("create stub");
    drop(raw_conn);
    let unmigrated = probe_readonly(&unmigrated_path, Some(&mig_dir));
    assert!(unmigrated.exists);
    assert!(unmigrated.readable);
    assert_eq!(unmigrated.observed_schema_version, Some(0));
    assert_eq!(unmigrated.observed_applied_migrations, None);
    let unmig_tables = unmigrated.tables_observed.expect("observed tables struct");
    assert_eq!(unmig_tables.bots, None);
    assert_eq!(unmig_tables.usage_ledger_rows, None);
    assert!(unmigrated.storage.db_bytes_observed.is_some());

    let empty_migrated_path = root.join("migrated-empty.db");
    let migrated_db = DeskDb::open(&empty_migrated_path, Some(&mig_dir)).expect("migrate empty");
    migrated_db.close().expect("close empty migrated db");
    let empty_migrated = probe_readonly(&empty_migrated_path, Some(&mig_dir));
    assert!(empty_migrated.exists);
    assert!(empty_migrated.readable);
    assert!(
        empty_migrated
            .observed_applied_migrations
            .is_some_and(|n| n > 0)
    );
    let mig_tables = empty_migrated
        .tables_observed
        .expect("observed tables on migrated db");
    assert_eq!(mig_tables.bots, Some(0));
    assert_eq!(mig_tables.usage_ledger_rows, Some(0));
    assert_eq!(mig_tables.conversations, Some(0));

    let _ = fs::remove_dir_all(&root);
}

fn write_c58_fake_cli(path: &Path, args_log: &Path) {
    let log_path = args_log.display();
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
case "$*" in
  *--output-format\ stream-json*|*--output-format\ json*)
    flat_args=$(printf '%s' "$*" | tr '\n' ' ')
    printf 'CALL:%s\n' "$flat_args" >> "{log_path}"
    case "$*" in
      *"[USAGE:compact-follow]"*)
        printf '%s\n' '{{"type":"assistant","message":{{"id":"msg-cf-1","model":"claude-sonnet-4-6","usage":{{"input_tokens":25000,"cache_read_input_tokens":5000,"output_tokens":400}}}}}}'
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-2","result":"claude compact follow ok","usage":{{"input_tokens":25000,"cache_read_input_tokens":5000,"output_tokens":400}}}}'
        ;;
      *"[USAGE:high]"*)
        printf '%s\n' '{{"type":"assistant","message":{{"id":"msg-high-1","model":"claude-sonnet-4-6","usage":{{"input_tokens":20000,"cache_read_input_tokens":10000,"output_tokens":500}}}}}}'
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude high reply","usage":{{"input_tokens":20000,"cache_read_input_tokens":10000,"output_tokens":500}}}}'
        ;;
      *"[USAGE:cost-only]"*)
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-cost","result":"claude cost only reply","total_cost_usd":0.04}}'
        ;;
      *"[USAGE:unknown]"*)
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude unknown reply"}}'
        ;;
      *"[USAGE:zero]"*)
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude zero reply","usage":{{"input_tokens":0,"output_tokens":0}}}}'
        ;;
      *)
        printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude real reply","usage":{{"input_tokens":2400,"output_tokens":600}}}}'
        ;;
    esac
    ;;
  *exec*)
    case "$*" in
      *"[USAGE:unknown]"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"cx-c58-1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"cx-u1","type":"agent_message","text":"codex unknown reply"}}}}'
        printf '%s\n' '{{"type":"turn.completed"}}'
        ;;
      *"[USAGE:zero]"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"cx-c58-1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"cx-z1","type":"agent_message","text":"codex zero reply"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":0,"output_tokens":0}}}}'
        ;;
      *)
        printf '%s\n' '{{"type":"thread.started","thread_id":"cx-c58-1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"cx-r1","type":"agent_message","text":"codex real reply"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":2400,"output_tokens":600}}}}'
        ;;
    esac
    ;;
  acp\ --stdio\ --process-per-session*)
    while IFS= read -r line; do
      id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
      case "$line" in
        *'"method":"initialize"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
        *'"method":"session/new"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-c58-1","modes":{{"availableModes":[{{"id":"default"}}]}},"models":{{"currentModelId":"gemini-2.5-pro"}}}}}}\n' "$id" ;;
        *'"method":"session/load"'*|*'"method":"session/resume"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-c58-1"}}}}\n' "$id" ;;
        *'"method":"session/set_mode"'*|*'"method":"session/set_config_option"'*|*'"method":"session/set_model"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
        *'"method":"session/prompt"'*)
          case "$line" in
            *"[USAGE:unknown]"*)
              printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-c58-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy unknown reply"}}}}}}}}\n'
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
            *"[USAGE:zero]"*)
              printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-c58-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy zero reply"}}}}}}}}\n'
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":0,"outputTokens":0}}}}}}\n' "$id" ;;
            *)
              printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-c58-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy real reply"}}}}}}}}\n'
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":2400,"outputTokens":600}}}}}}\n' "$id" ;;
          esac ;;
        *'"method":"session/close"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
          exit 0 ;;
      esac
    done
    ;;
esac
"#
    );
    fs::write(path, script).expect("write c58 fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod c58 fake cli");
}

#[test]
fn c58_codex_nested_and_zero_clobber_usage_counterexamples() {
    let nested_turn = concat!(
        r#"{"type":"thread.started","thread_id":"cx-nested-1"}"#,
        "\n",
        r#"{"type":"turn.completed","turn":{"model":"gpt-5.4-mini","usage":{"prompt_tokens":2400,"completion_tokens":600}}}"#
    );
    let snap = extract_cli_usage_snapshot("codex", nested_turn).expect("nested turn usage");
    assert!(snap.usage_observed);
    assert_eq!(snap.input_tokens, 2400);
    assert_eq!(snap.output_tokens, 600);
    assert_eq!(snap.model.as_deref(), Some("gpt-5.4-mini"));

    let response_completed = r#"{"type":"response.completed","response":{"model":"gpt-5.4-mini","usage":{"input_tokens":1800,"output_tokens":450}}}"#;
    let snap_resp =
        extract_cli_usage_snapshot("codex", response_completed).expect("response.completed usage");
    assert!(snap_resp.usage_observed);
    assert_eq!(snap_resp.input_tokens, 1800);
    assert_eq!(snap_resp.output_tokens, 450);

    let token_count_then_zero_completed = concat!(
        r#"{"type":"token_count","info":{"total_token_usage":{"input_tokens":2400,"output_tokens":600}}}"#,
        "\n",
        r#"{"type":"turn.completed","usage":{"input_tokens":0,"output_tokens":0}}"#
    );
    let snap_keep = extract_cli_usage_snapshot("codex", token_count_then_zero_completed)
        .expect("keep token_count over zero completed");
    assert_eq!(snap_keep.input_tokens, 2400);
    assert_eq!(snap_keep.output_tokens, 600);

    let zero_completed_then_token_count = concat!(
        r#"{"type":"turn.completed","usage":{"input_tokens":0,"output_tokens":0}}"#,
        "\n",
        r#"{"type":"token_count","info":{"last_token_usage":{"input_tokens":2400,"output_tokens":600}}}"#
    );
    let snap_late = extract_cli_usage_snapshot("codex", zero_completed_then_token_count)
        .expect("allow late token_count when completed had zero tokens");
    assert_eq!(snap_late.input_tokens, 2400);
    assert_eq!(snap_late.output_tokens, 600);

    let explicit_zero = r#"{"type":"turn.completed","usage":{"input_tokens":0,"output_tokens":0}}"#;
    let snap_zero = extract_cli_usage_snapshot("codex", explicit_zero).expect("explicit zero");
    assert!(snap_zero.usage_observed);
    assert!(snap_zero.has_usage());
    assert_eq!(snap_zero.input_tokens, 0);
    assert_eq!(snap_zero.output_tokens, 0);

    let unknown = r#"{"type":"turn.completed"}"#;
    assert_eq!(extract_cli_usage_snapshot("codex", unknown), None);
}

#[tokio::test]
async fn c58_unknown_vs_zero_and_codex_model_switch_real_tokens_across_providers() {
    let fx = ServerFixture::start("c58-providers").await;
    let fake_cli = fx.root.join("c58-fake-cli.sh");
    let args_log = fx.root.join("c58-args.log");
    write_c58_fake_cli(&fake_cli, &args_log);
    fx.server.set_test_provider_bin(Some(fake_cli));

    let ws = fx.root.join("ws");
    fs::create_dir_all(&ws).expect("mkdir ws");
    let (st, proj) = fx
        .req_json(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "C58 Proj", "path": ws.to_string_lossy() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let cases = [
        ("claude", "claude-sonnet-4-6", "claude-opus-4-6", 200_000i64),
        ("codex", "gpt-5.4", "gpt-5.4-mini", 272_000i64),
        ("agy", "gemini-2.5-pro", "gemini-2.5-flash", 1_000_000i64),
    ];

    for (provider, init_model, switched_model, switched_window) in cases {
        let (st, sess) = fx
            .req_json(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": pid,
                    "provider": provider,
                    "model": init_model,
                    "role": "worker",
                    "autonomy": "full",
                    "cwd": ws.display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "create {provider} session: {sess}");
        let sid = sess["sessionId"]
            .as_str()
            .or_else(|| sess["session"]["id"].as_str())
            .expect("sid")
            .to_string();

        let (st, msg1) = fx
            .req_json(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "[USAGE:unknown] turn 1" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider} unknown turn: {msg1}");
        fx.wait_session_idle(&sid, 1).await;

        let (st, u_unknown) = fx
            .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
            .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(u_unknown["turns"], 0, "{provider} unknown turns");
        assert_eq!(
            u_unknown["totals"]["usageStatus"], "no_data",
            "{provider} unknown totals.usageStatus"
        );
        assert_eq!(
            u_unknown["contextUsage"]["usageStatus"], "unknown",
            "{provider} unknown contextUsage.usageStatus"
        );
        assert!(
            u_unknown["contextUsage"]["usedTokens"].is_null(),
            "{provider} unknown usedTokens must be null"
        );
        assert!(
            u_unknown["contextUsage"]["remainingTokens"].is_null(),
            "{provider} unknown remainingTokens must be null"
        );

        let (st, msg2) = fx
            .req_json(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "[USAGE:zero] turn 2" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider} zero turn: {msg2}");
        fx.wait_session_idle(&sid, 2).await;

        let (st, u_zero) = fx
            .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
            .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(u_zero["turns"], 1, "{provider} zero turn must be recorded");
        assert_eq!(
            u_zero["totals"]["usageStatus"], "observed",
            "{provider} zero totals.usageStatus"
        );
        assert_eq!(u_zero["totals"]["inputTokens"], 0);
        assert_eq!(u_zero["totals"]["outputTokens"], 0);
        assert_eq!(
            u_zero["contextUsage"]["usageStatus"], "observed",
            "{provider} zero contextUsage.usageStatus"
        );
        assert_eq!(u_zero["contextUsage"]["usedTokens"], 0);
        assert_eq!(
            u_zero["contextUsage"]["remainingTokens"],
            u_zero["contextUsage"]["contextWindowTokens"]
        );

        let (st, _) = fx
            .req_json(
                Method::PATCH,
                &format!("/api/sessions/{sid}"),
                Some(json!({ "model": switched_model })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider} model switch");

        let (st, msg3) = fx
            .req_json(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "[USAGE:real] turn 3 after model switch" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider} real turn: {msg3}");
        fx.wait_session_idle(&sid, 3).await;

        let (st, u_real) = fx
            .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
            .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(u_real["turns"], 2, "{provider} real turn count");
        assert_eq!(
            u_real["totals"]["inputTokens"], 2400,
            "{provider} inputTokens after model switch"
        );
        assert_eq!(
            u_real["totals"]["outputTokens"], 600,
            "{provider} outputTokens after model switch"
        );
        assert_eq!(u_real["contextUsage"]["model"], switched_model);
        assert_eq!(
            u_real["contextUsage"]["contextWindowTokens"],
            switched_window
        );
        assert_eq!(u_real["contextUsage"]["usedTokens"], 2400);
        assert_eq!(
            u_real["contextUsage"]["remainingTokens"],
            switched_window - 2400
        );

        if provider == "codex" {
            let (st, _) = fx
                .req_json(
                    Method::PATCH,
                    &format!("/api/sessions/{sid}"),
                    Some(json!({ "model": "gpt-5.4" })),
                )
                .await;
            assert_eq!(st, StatusCode::OK);
            let (st, msg4) = fx
                .req_json(
                    Method::POST,
                    &format!("/api/sessions/{sid}/messages"),
                    Some(json!({ "text": "[USAGE:real] turn 4 equal count after switch" })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "codex turn 4: {msg4}");
            fx.wait_session_idle(&sid, 4).await;

            let (st, u_codex_4) = fx
                .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
                .await;
            assert_eq!(st, StatusCode::OK);
            assert_eq!(u_codex_4["turns"], 3);
            assert_eq!(u_codex_4["totals"]["inputTokens"], 4800);
            assert_eq!(u_codex_4["totals"]["outputTokens"], 1200);
        }
    }

    fx.finish().await;
}

#[tokio::test]
async fn c58_auto_compaction_threshold_owner_inheritance_override_clear_and_restart_e2e() {
    let fx = ServerFixture::start("c58-compaction").await;
    let fake_cli = fx.root.join("c58-compaction-cli.sh");
    let args_log = fx.root.join("c58-compaction-args.log");
    write_c58_fake_cli(&fake_cli, &args_log);
    fx.server.set_test_provider_bin(Some(fake_cli.clone()));

    let ws = fx.root.join("ws");
    fs::create_dir_all(&ws).expect("mkdir ws");
    let (st, proj) = fx
        .req_json(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "C58 Compact Proj", "path": ws.to_string_lossy() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, sess) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"]
        .as_str()
        .or_else(|| sess["session"]["id"].as_str())
        .expect("sid")
        .to_string();

    let (st, u0) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(u0["contextUsage"]["compaction"]["owner"], "provider");
    assert_eq!(
        u0["contextUsage"]["compaction"]["source"],
        "provider_default"
    );
    assert_eq!(
        u0["contextUsage"]["compaction"]["inheritedFrom"],
        "provider"
    );
    assert!(u0["contextUsage"]["compaction"]["thresholdPercent"].is_null());
    assert_eq!(u0["contextUsage"]["compaction"]["autoCompactCount"], 0);
    assert_eq!(u0["contextUsage"]["compaction"]["manualCompactCount"], 0);
    assert_eq!(u0["contextUsage"]["compaction"]["totalCompactCount"], 0);

    let (st, _) = fx
        .req_json(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": { "autoCompactThresholdPercent": 50 } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, u_global) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(u_global["contextUsage"]["compaction"]["owner"], "user");
    assert_eq!(
        u_global["contextUsage"]["compaction"]["source"],
        "user_setting"
    );
    assert_eq!(
        u_global["contextUsage"]["compaction"]["inheritedFrom"],
        "global"
    );
    assert_eq!(
        u_global["contextUsage"]["compaction"]["thresholdPercent"],
        50
    );
    assert_eq!(
        u_global["contextUsage"]["compaction"]["thresholdTokens"],
        100_000
    );

    let (st, msg1) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:unknown] turn 1" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg1}");
    fx.wait_session_idle(&sid, 1).await;

    let (st, msg2) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:high] turn 2 after unknown" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    fx.wait_session_idle(&sid, 2).await;

    let lines_after_2 = fs::read_to_string(&args_log).expect("read args log");
    let calls_2: Vec<&str> = lines_after_2.lines().collect();
    assert_eq!(calls_2.len(), 2);
    assert!(
        calls_2[1].contains("--resume cl-c58-1"),
        "unknown usage must NOT trigger premature compaction: {}",
        calls_2[1]
    );

    let (st, _) = fx
        .req_json(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "autoCompactThresholdPercent": 10 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, u_override) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(u_override["contextUsage"]["compaction"]["owner"], "session");
    assert_eq!(
        u_override["contextUsage"]["compaction"]["source"],
        "session_override"
    );
    assert!(u_override["contextUsage"]["compaction"]["inheritedFrom"].is_null());
    assert_eq!(
        u_override["contextUsage"]["compaction"]["thresholdPercent"],
        10
    );
    assert_eq!(
        u_override["contextUsage"]["compaction"]["thresholdTokens"],
        20_000
    );
    assert_eq!(
        u_override["contextUsage"]["compaction"]["wouldTrigger"],
        true
    );
    assert_eq!(
        u_override["contextUsage"]["compaction"]["autoCompactCount"],
        0
    );

    let (st, msg3) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:compact-follow] turn 3 exceeds 10pct" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg3}");
    fx.wait_session_idle(&sid, 3).await;

    let lines_after_3 = fs::read_to_string(&args_log).expect("read args log 3");
    let calls_3: Vec<&str> = lines_after_3.lines().collect();
    assert_eq!(calls_3.len(), 3);
    assert!(
        !calls_3[2].contains("--resume"),
        "exceeding session threshold must reseed without --resume: {}",
        calls_3[2]
    );

    let (st, u_after_compact) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        u_after_compact["contextUsage"]["compaction"]["autoCompactCount"],
        1
    );
    assert_eq!(
        u_after_compact["contextUsage"]["compaction"]["manualCompactCount"],
        0
    );
    assert_eq!(
        u_after_compact["contextUsage"]["compaction"]["totalCompactCount"],
        1
    );

    let (st, _) = fx
        .req_json(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "autoCompactThresholdPercent": null })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, u_cleared) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(u_cleared["contextUsage"]["compaction"]["owner"], "user");
    assert_eq!(
        u_cleared["contextUsage"]["compaction"]["inheritedFrom"],
        "global"
    );
    assert_eq!(
        u_cleared["contextUsage"]["compaction"]["thresholdPercent"],
        50
    );
    assert_eq!(
        u_cleared["contextUsage"]["compaction"]["wouldTrigger"],
        false
    );

    let (st, msg4) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:compact-follow] turn 4 below 50pct" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg4}");
    fx.wait_session_idle(&sid, 4).await;

    let lines_after_4 = fs::read_to_string(&args_log).expect("read args log 4");
    let calls_4: Vec<&str> = lines_after_4.lines().collect();
    assert_eq!(calls_4.len(), 4);
    assert!(
        calls_4[3].contains("--resume cl-c58-2"),
        "after clearing override, 30k < 100k must keep --resume: {}",
        calls_4[3]
    );

    let (st, _) = fx
        .req_json(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "autoCompactMode": "provider" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, u_prov) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(u_prov["contextUsage"]["compaction"]["owner"], "provider");
    assert_eq!(
        u_prov["contextUsage"]["compaction"]["source"],
        "session_provider_delegation"
    );
    assert!(u_prov["contextUsage"]["compaction"]["inheritedFrom"].is_null());

    let (st, _) = fx
        .req_json(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": { "autoCompactThresholdPercent": null } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = fx
        .req_json(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "autoCompactMode": "inherit" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, compact_resp) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/compact"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{compact_resp}");

    let fx = fx.restart("c58-compaction", Some(fake_cli)).await;
    let (st, u_restarted) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        u_restarted["contextUsage"]["compaction"]["owner"],
        "provider"
    );
    assert_eq!(
        u_restarted["contextUsage"]["compaction"]["source"],
        "provider_default"
    );
    assert_eq!(
        u_restarted["contextUsage"]["compaction"]["inheritedFrom"],
        "provider"
    );
    assert_eq!(
        u_restarted["contextUsage"]["compaction"]["autoCompactCount"],
        1
    );
    assert_eq!(
        u_restarted["contextUsage"]["compaction"]["manualCompactCount"],
        1
    );
    assert_eq!(
        u_restarted["contextUsage"]["compaction"]["totalCompactCount"],
        2
    );

    fx.finish().await;
}

#[test]
fn c58_codex_non_cumulative_retained_across_zero_completed_preserves_flag() {
    let stream = concat!(
        r#"{"type":"thread.started","thread_id":"cx-nc-preserve-1"}"#,
        "\n",
        r#"{"type":"token_count","info":{"last_token_usage":{"input_tokens":150,"output_tokens":40}}}"#,
        "\n",
        r#"{"type":"turn.completed","usage":{"input_tokens":0,"output_tokens":0}}"#
    );
    let snap = extract_cli_usage_snapshot("codex", stream).expect("retained non-cumulative usage");
    assert!(snap.usage_observed);
    assert_eq!(snap.input_tokens, 150);
    assert_eq!(snap.output_tokens, 40);
    assert!(!snap.is_cumulative);

    let cum_stream = concat!(
        r#"{"type":"thread.started","thread_id":"cx-cum-preserve-1"}"#,
        "\n",
        r#"{"type":"token_count","info":{"total_token_usage":{"input_tokens":500,"output_tokens":100}}}"#,
        "\n",
        r#"{"type":"turn.completed","usage":{"input_tokens":0,"output_tokens":0}}"#
    );
    let snap_cum =
        extract_cli_usage_snapshot("codex", cum_stream).expect("retained cumulative usage");
    assert!(snap_cum.usage_observed);
    assert_eq!(snap_cum.input_tokens, 500);
    assert_eq!(snap_cum.output_tokens, 100);
    assert!(snap_cum.is_cumulative);
}

#[tokio::test]
async fn c58_default_model_threshold_settings_sync_validation_and_account_reseed_count() {
    let fx = ServerFixture::start("c58-r2-fixes").await;
    let fake_cli = fx.root.join("c58-r2-cli.sh");
    let args_log = fx.root.join("c58-r2-args.log");
    write_c58_fake_cli(&fake_cli, &args_log);
    fx.server.set_test_provider_bin(Some(fake_cli));

    let ws = fx.root.join("ws");
    fs::create_dir_all(&ws).expect("mkdir ws");
    let (st, proj) = fx
        .req_json(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "C58 R2 Proj", "path": ws.to_string_lossy() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, bad_create_custom) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string(),
                "autoCompactMode": "custom"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_create_custom}");

    let (st, bad_create_range) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string(),
                "autoCompactThresholdPercent": 0
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_create_range}");

    let (st, sess) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "model": "default",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"]
        .as_str()
        .or_else(|| sess["session"]["id"].as_str())
        .expect("sid")
        .to_string();

    let (st, bad_patch_custom) = fx
        .req_json(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "autoCompactMode": "custom" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_patch_custom}");

    let (st, _) = fx
        .req_json(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": { "autoCompactThresholdPercent": 50 } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = fx
        .req_json(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "autoCompactThresholdPercent": 10 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, msg1) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:high] turn 1 default model" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg1}");
    fx.wait_session_idle(&sid, 1).await;

    let (st, u_before) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(u_before["contextUsage"]["model"], "claude-sonnet-4-6");
    assert_eq!(
        u_before["contextUsage"]["compaction"]["thresholdPercent"],
        10
    );
    assert_eq!(
        u_before["contextUsage"]["compaction"]["thresholdTokens"],
        20_000
    );
    assert_eq!(u_before["contextUsage"]["compaction"]["wouldTrigger"], true);

    let (st, msg2) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:compact-follow] turn 2 triggers reseed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    fx.wait_session_idle(&sid, 2).await;

    let calls_2: Vec<String> = fs::read_to_string(&args_log)
        .expect("read args log")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(calls_2.len(), 2);
    assert!(
        !calls_2[1].contains("--resume"),
        "default model session must resolve latest_turn_model and reseed: {}",
        calls_2[1]
    );

    let (st, u_after_auto) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        u_after_auto["contextUsage"]["compaction"]["autoCompactCount"],
        1
    );

    let db = fx.open_db();
    db.with_conn(|conn| {
        let key = format!("session_account_reseed:{sid}");
        let now_ms = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, '1', ?2)
             ON CONFLICT(key) DO UPDATE SET value = '1', updated_at = excluded.updated_at",
            params![key, now_ms],
        )?;
        Ok(())
    })
    .expect("mark account reseed");

    let (st, msg3) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:compact-follow] turn 3 account reseed overrides" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg3}");
    fx.wait_session_idle(&sid, 3).await;

    let (st, u_after_acct) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        u_after_acct["contextUsage"]["compaction"]["autoCompactCount"], 1,
        "AccountChanged reseed must NOT increment autoCompactCount"
    );

    let (st, _) = fx
        .req_json(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "autoCompactThresholdPercent": null })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, u_cleared_top) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        u_cleared_top["contextUsage"]["compaction"]["owner"],
        "provider"
    );
    assert!(u_cleared_top["contextUsage"]["compaction"]["thresholdPercent"].is_null());

    fx.finish().await;
}

#[tokio::test]
async fn c37_cost_only_keeps_context_unknown_and_zero_estimated_af_row_stays_estimated() {
    let fx = ServerFixture::start("c37-cost-only-af-est").await;
    let fake_cli = fx.root.join("c37-cost-only-cli.sh");
    let args_log = fx.root.join("c37-cost-only-args.log");
    write_c58_fake_cli(&fake_cli, &args_log);
    fx.server.set_test_provider_bin(Some(fake_cli));

    let ws = fx.root.join("ws");
    fs::create_dir_all(&ws).expect("mkdir ws");
    let (st, proj) = fx
        .req_json(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "C37 CostOnly Proj", "path": ws.to_string_lossy() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, sess) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string(),
                "autoCompactThresholdPercent": 50
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"]
        .as_str()
        .or_else(|| sess["session"]["id"].as_str())
        .expect("sid")
        .to_string();

    let (st, msg1) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "[USAGE:cost-only] cost without token fields" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg1}");
    fx.wait_session_idle(&sid, 1).await;

    let (st, u_cost_only) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(u_cost_only["turns"], 1);
    assert_eq!(u_cost_only["totals"]["resolvedCostUsd"], 0.04);
    assert_eq!(u_cost_only["totals"]["costStatus"], "reported");
    assert_eq!(u_cost_only["contextUsage"]["usageStatus"], "unknown");
    assert!(u_cost_only["contextUsage"]["usedTokens"].is_null());
    assert!(u_cost_only["contextUsage"]["remainingTokens"].is_null());
    assert!(u_cost_only["contextUsage"]["usedPercent"].is_null());
    assert!(u_cost_only["contextUsage"]["compaction"]["wouldTrigger"].is_null());

    let db = fx.open_db();
    let now_ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let today = Utc::now().format("%Y-%m-%d").to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, af_run, af_task, created_at, updated_at)
             VALUES ('s-af-zero-est', ?1, 'worker', '{\"kind\":\"user\"}', 'AF Zero Est', 'AF Zero Est', 'wk-afz', '{}', 'codex', 'auto', 'idle', '/tmp', 'run-zero-est', 'task-zero-est', ?2, ?2)",
            params![pid, now_ts],
        )?;
        Ok(())
    })
    .expect("seed af zero est session");
    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-af-zero-est".to_string(),
        turn_id: "t-af-zero-est".to_string(),
        thread_id: "th-af-zero-est".to_string(),
        project_id: Some(pid.clone()),
        provider: "codex".to_string(),
        model: "gpt-5.4".to_string(),
        role: "worker".to_string(),
        source: "user".to_string(),
        input_tokens: 0,
        output_tokens: 0,
        reported_cost_usd: None,
        usage_observed: true,
        ts: Some(now_ts),
        ..Default::default()
    })
    .expect("record zero-token estimated af turn");

    let (st, bd_run) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/breakdown?groupBy=af_run&from={today}&to={today}&projectId={pid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bd_run["buckets"][0]["totals"]["costUsd"], 0.0);
    assert_eq!(bd_run["buckets"][0]["totals"]["costStatus"], "estimated");
    assert_eq!(bd_run["afRuns"][0]["costStatus"], "estimated");

    let (st, bd_task) = fx
        .req_json(
            Method::GET,
            &format!(
                "/api/usage/breakdown?groupBy=af_task&from={today}&to={today}&projectId={pid}"
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bd_task["buckets"][0]["totals"]["costStatus"], "estimated");
    assert_eq!(bd_task["afTasks"][0]["costStatus"], "estimated");

    fx.finish().await;
}

#[tokio::test]
async fn c58_pm_gpt54_default_threshold_aligns_reporting_and_runtime_policy() {
    let fx = ServerFixture::start("c58-pm-gpt54-align").await;
    let db = fx.open_db();
    let now_ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-pm-gpt54', NULL, 'pm', '{\"kind\":\"user\"}', 'PM Align', 'PM Align', 'wk-pm-54', '{}', 'codex', 'gpt-5.4', 'read_only', 'idle', '/tmp', ?1, ?1)",
            params![now_ts],
        )?;
        Ok(())
    })
    .expect("seed pm gpt-5.4 session");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-pm-gpt54".to_string(),
        turn_id: "t-pm-200k".to_string(),
        thread_id: "th-pm-54".to_string(),
        provider: "codex".to_string(),
        model: "gpt-5.4".to_string(),
        role: "pm".to_string(),
        source: "user".to_string(),
        input_tokens: 200_000,
        output_tokens: 1_000,
        last_context_tokens: Some(200_000),
        peak_context_tokens: Some(200_000),
        usage_observed: true,
        ts: Some(now_ts),
        ..Default::default()
    })
    .expect("record 200k pm turn");

    let (st, summary) = fx
        .req_json(Method::GET, "/api/usage/sessions/s-pm-gpt54", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(summary["contextUsage"]["contextWindowTokens"], 400_000);
    assert_eq!(
        summary["contextUsage"]["compaction"]["thresholdPercent"],
        75
    );
    assert_eq!(
        summary["contextUsage"]["compaction"]["thresholdTokens"],
        300_000
    );
    assert_eq!(summary["contextUsage"]["compaction"]["wouldTrigger"], false);

    let usage_200k = SessionLatestUsage {
        last_context_tokens: 200_000,
        peak_context_tokens: 200_000,
        input_tokens: 200_000,
        output_tokens: 1_000,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
    };
    let decision_200k = evaluate_session_resume_policy(
        "pm",
        "codex",
        Some("gpt-5.4"),
        Some("tok-pm-54"),
        Some(&usage_200k),
        Some(("completed", None)),
    );
    assert_eq!(
        decision_200k.effective_resume_token.as_deref(),
        Some("tok-pm-54")
    );
    assert_eq!(decision_200k.reseed_reason, None);

    let usage_300k = SessionLatestUsage {
        last_context_tokens: 300_000,
        peak_context_tokens: 300_000,
        ..usage_200k
    };
    let decision_300k = evaluate_session_resume_policy(
        "pm",
        "codex",
        Some("gpt-5.4"),
        Some("tok-pm-54"),
        Some(&usage_300k),
        Some(("completed", None)),
    );
    assert_eq!(decision_300k.effective_resume_token, None);
    assert_eq!(
        decision_300k.reseed_reason,
        Some(SessionReseedReason::ContextThresholdExceeded)
    );

    fx.finish().await;
}

fn write_c58_threshold_fake_cli(path: &Path, args_log: &Path) {
    let log_path = args_log.display();
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
case "$*" in
  *exec*)
    printf 'PROC codex\n' >> "{log_path}"
    flat_args=$(printf '%s' "$*" | tr '\n' ' ')
    case "$flat_args" in
      *"exec resume "*)
        rid=$(printf '%s' "$flat_args" | sed -n 's/.*exec resume \([^ ]*\) .*/\1/p')
        printf 'OPEN resume %s\n' "$rid" >> "{log_path}" ;;
      *)
        printf 'OPEN new\n' >> "{log_path}" ;;
    esac
    case "$*" in
      *"[USAGE:compact-follow]"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"cx-c58-2"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"cx-cf","type":"agent_message","text":"codex compact follow ok"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":20000,"output_tokens":400}}}}'
        ;;
      *"[USAGE:high]"*)
        printf '%s\n' '{{"type":"thread.started","thread_id":"cx-c58-1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"cx-h","type":"agent_message","text":"codex high reply"}}}}'
        printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":50000,"output_tokens":500}}}}'
        ;;
      *)
        printf '%s\n' '{{"type":"thread.started","thread_id":"cx-c58-1"}}'
        printf '%s\n' '{{"type":"item.completed","item":{{"id":"cx-u","type":"agent_message","text":"codex unknown reply"}}}}'
        printf '%s\n' '{{"type":"turn.completed"}}'
        ;;
    esac
    ;;
  acp\ --stdio\ --process-per-session*)
    printf 'PROC agy\n' >> "{log_path}"
    while IFS= read -r line; do
      id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
      sid=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      case "$line" in
        *'"method":"initialize"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":true,"sessionCapabilities":{{"resume":{{}},"close":{{}}}}}}}}}}\n' "$id" ;;
        *'"method":"session/new"'*)
          n=$(grep -c '^OPEN new' "{log_path}" || true)
          n=$((n + 1))
          printf 'OPEN new agy-c58-%s\n' "$n" >> "{log_path}"
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-c58-%s","modes":{{"availableModes":[{{"id":"default"}}]}},"models":{{"currentModelId":"gemini-2.5-pro"}}}}}}\n' "$id" "$n" ;;
        *'"method":"session/resume"'*|*'"method":"session/load"'*)
          case "$line" in
            *'"method":"session/resume"'*) printf 'OPEN resume %s\n' "$sid" >> "{log_path}" ;;
            *) printf 'OPEN load %s\n' "$sid" >> "{log_path}" ;;
          esac
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"%s"}}}}\n' "$id" "$sid" ;;
        *'"method":"session/prompt"'*)
          printf 'PROMPT %s\n' "$sid" >> "{log_path}"
          case "$line" in
            *"[USAGE:compact-follow]"*)
              printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"%s","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy compact follow ok"}}}}}}}}\n' "$sid"
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":60000,"outputTokens":400}}}}}}\n' "$id" ;;
            *"[USAGE:high]"*)
              printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"%s","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy high reply"}}}}}}}}\n' "$sid"
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":150000,"outputTokens":500}}}}}}\n' "$id" ;;
            *)
              printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"%s","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy unknown reply"}}}}}}}}\n' "$sid"
              printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
          esac ;;
        *'"method":"session/close"'*)
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
          exit 0 ;;
        *)
          if [ -n "$id" ]; then
            printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
          fi ;;
      esac
    done
    ;;
esac
"#
    );
    fs::write(path, script).expect("write c58 threshold fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("chmod c58 threshold fake cli");
}

fn c58_read_log(args_log: &Path, kind: &str) -> Vec<String> {
    let prefix = format!("{kind} ");
    fs::read_to_string(args_log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .map(ToString::to_string)
        .collect()
}

async fn c58_compaction(fx: &ServerFixture, sid: &str) -> Value {
    let (st, usage) = fx
        .req_json(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{usage}");
    usage["contextUsage"]["compaction"].clone()
}

async fn c58_send_turn(fx: &ServerFixture, sid: &str, text: &str, settled: usize) {
    let (st, msg) = fx
        .req_json(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": text })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{text}: {msg}");
    fx.wait_session_idle(sid, settled).await;
}

#[tokio::test]
async fn c58_threshold_compaction_call_counts_and_resume_for_codex_and_agy_e2e() {
    let cases = [
        (
            "codex",
            "gpt-5.4",
            200_000i64,
            40_000i64,
            [
                "new",
                "resume cx-c58-1",
                "resume cx-c58-1",
                "new",
                "resume cx-c58-2",
            ],
            Vec::<&str>::new(),
        ),
        (
            "agy",
            "gemini-2.5-pro",
            500_000i64,
            100_000i64,
            [
                "new agy-c58-1",
                "resume agy-c58-1",
                "resume agy-c58-1",
                "new agy-c58-2",
                "resume agy-c58-2",
            ],
            vec![
                "agy-c58-1",
                "agy-c58-1",
                "agy-c58-1",
                "agy-c58-2",
                "agy-c58-2",
            ],
        ),
    ];

    for (provider, model, global_tokens, override_tokens, expected_opens, expected_prompts) in cases
    {
        let fx = ServerFixture::start(&format!("c58-threshold-{provider}")).await;
        let fake_cli = fx.root.join("c58-threshold-cli.sh");
        let args_log = fx.root.join("c58-threshold-args.log");
        write_c58_threshold_fake_cli(&fake_cli, &args_log);
        fx.server.set_test_provider_bin(Some(fake_cli));

        let ws = fx.root.join("ws");
        fs::create_dir_all(&ws).expect("mkdir ws");
        let (st, proj) = fx
            .req_json(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": "C58 Threshold Proj", "path": ws.to_string_lossy() })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{proj}");
        let pid = proj["project"]["id"].as_str().expect("pid").to_string();

        let (st, sess) = fx
            .req_json(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": pid,
                    "provider": provider,
                    "model": model,
                    "role": "worker",
                    "autonomy": "full",
                    "cwd": ws.display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{provider} create: {sess}");
        let sid = sess["sessionId"]
            .as_str()
            .or_else(|| sess["session"]["id"].as_str())
            .expect("sid")
            .to_string();

        let (st, _) = fx
            .req_json(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "compaction": { "autoCompactThresholdPercent": 50 } })),
            )
            .await;
        assert_eq!(st, StatusCode::OK);

        let c_global = c58_compaction(&fx, &sid).await;
        assert_eq!(c_global["owner"], "user", "{provider} {c_global}");
        assert_eq!(
            c_global["thresholdTokens"], global_tokens,
            "{provider} global threshold tokens"
        );

        c58_send_turn(&fx, &sid, "[USAGE:unknown] turn 1", 1).await;
        c58_send_turn(&fx, &sid, "[USAGE:high] turn 2 after unknown", 2).await;
        c58_send_turn(&fx, &sid, "[USAGE:high] turn 3 below global threshold", 3).await;

        assert_eq!(
            c58_read_log(&args_log, "OPEN"),
            expected_opens[..3],
            "{provider} unknown usage and usage below the global threshold must keep resume"
        );
        assert_eq!(
            c58_read_log(&args_log, "PROC").len(),
            3,
            "{provider} processes"
        );

        let c_below = c58_compaction(&fx, &sid).await;
        assert_eq!(c_below["wouldTrigger"], false, "{provider} {c_below}");
        assert_eq!(c_below["autoCompactCount"], 0, "{provider} {c_below}");

        let (st, _) = fx
            .req_json(
                Method::PATCH,
                &format!("/api/sessions/{sid}"),
                Some(json!({ "autoCompactThresholdPercent": 10 })),
            )
            .await;
        assert_eq!(st, StatusCode::OK);

        let c_override = c58_compaction(&fx, &sid).await;
        assert_eq!(c_override["owner"], "session", "{provider} {c_override}");
        assert_eq!(
            c_override["thresholdTokens"], override_tokens,
            "{provider} override threshold tokens"
        );
        assert_eq!(c_override["wouldTrigger"], true, "{provider} {c_override}");

        c58_send_turn(&fx, &sid, "[USAGE:compact-follow] turn 4 exceeds 10pct", 4).await;

        assert_eq!(
            c58_read_log(&args_log, "OPEN"),
            expected_opens[..4],
            "{provider} exceeding the session threshold must reseed without resume"
        );
        assert_eq!(
            c58_read_log(&args_log, "PROC").len(),
            4,
            "{provider} processes"
        );

        let c_after = c58_compaction(&fx, &sid).await;
        assert_eq!(c_after["autoCompactCount"], 1, "{provider} {c_after}");
        assert_eq!(c_after["manualCompactCount"], 0, "{provider} {c_after}");
        assert_eq!(c_after["totalCompactCount"], 1, "{provider} {c_after}");

        let (st, _) = fx
            .req_json(
                Method::PATCH,
                &format!("/api/sessions/{sid}"),
                Some(json!({ "autoCompactThresholdPercent": null })),
            )
            .await;
        assert_eq!(st, StatusCode::OK);

        let c_cleared = c58_compaction(&fx, &sid).await;
        assert_eq!(c_cleared["owner"], "user", "{provider} {c_cleared}");
        assert_eq!(
            c_cleared["thresholdTokens"], global_tokens,
            "{provider} cleared override must fall back to the global threshold"
        );
        assert_eq!(c_cleared["wouldTrigger"], false, "{provider} {c_cleared}");

        c58_send_turn(&fx, &sid, "[USAGE:compact-follow] turn 5 below global", 5).await;

        assert_eq!(
            c58_read_log(&args_log, "OPEN"),
            expected_opens,
            "{provider} after clearing the override must resume the reseeded session"
        );
        assert_eq!(
            c58_read_log(&args_log, "PROC").len(),
            5,
            "{provider} processes"
        );
        assert_eq!(
            c58_read_log(&args_log, "PROMPT"),
            expected_prompts,
            "{provider} prompts must target the opened session"
        );

        let c_final = c58_compaction(&fx, &sid).await;
        assert_eq!(
            c_final["autoCompactCount"], 1,
            "{provider} autoCompactCount must not grow on a resumed turn"
        );

        fx.finish().await;
    }
}

#[tokio::test]
async fn usage_report_labels_match_provider_names_and_keep_stored_ids() {
    let fx = ServerFixture::start("provider-labels").await;
    let (st, _) = fx
        .req_json(
            Method::PUT,
            "/api/usage/settings",
            Some(json!({ "timezone": "UTC", "prices": [], "budgets": [] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let now = Utc::now();
    let now_ts = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let today = now.format("%Y-%m-%d").to_string();
    let db = fx.open_db();
    let mut expected: Vec<(String, String)> = SupportedProvider::ALL
        .into_iter()
        .map(|provider| {
            (
                provider.id().to_string(),
                provider.descriptor().display_name.to_string(),
            )
        })
        .collect();
    expected.push(("future-cli".to_string(), "future-cli".to_string()));
    expected.sort();
    assert!(expected.contains(&("agy".to_string(), "Antigravity".to_string())));

    for (idx, (provider, _)) in expected.iter().enumerate() {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: format!("s-label-{idx}"),
            turn_id: format!("t-label-{idx}"),
            thread_id: format!("th-label-{idx}"),
            provider: provider.clone(),
            model: format!("model-{idx}"),
            role: "agent".to_string(),
            source: "user".to_string(),
            input_tokens: 10,
            output_tokens: 5,
            ts: Some(now_ts.clone()),
            ..Default::default()
        })
        .expect("record usage");
    }

    let (st, report) = fx
        .req_json(
            Method::GET,
            &format!("/api/usage/report?from={today}&to={today}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{report}");
    for (view, buckets) in [
        ("series.provider", &report["series"]["provider"]),
        ("byProvider", &report["byProvider"]),
    ] {
        let mut shown: Vec<(String, String)> = buckets
            .as_array()
            .expect("provider rows")
            .iter()
            .map(|entry| {
                (
                    entry["key"].as_str().expect("key").to_string(),
                    entry["label"].as_str().expect("label").to_string(),
                )
            })
            .collect();
        shown.sort();
        assert_eq!(shown, expected, "{view}");
    }

    fx.finish().await;
}

fn reseed_provider_model(provider: SupportedProvider) -> (&'static str, i64, i64, i64) {
    use af_desk_server::providers::{StreamDialect, TurnOutput};
    match provider.descriptor().turn.output {
        TurnOutput::Stream(StreamDialect::ClaudeStreamJson) => {
            ("claude-sonnet-4-6", 120_000, 121_000, 20_000)
        }
        TurnOutput::Stream(StreamDialect::CodexJsonl) => ("gpt-5.4", 240_000, 242_000, 20_000),
        TurnOutput::AcpEvents => ("gemini-2.5-pro", 600_000, 605_000, 20_000),
    }
}

fn write_reseed_cli(
    path: &Path,
    args_log: &Path,
    model: &str,
    tokens: (i64, i64, i64, i64),
    fail_turn_2: bool,
) {
    let template = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
case "$*" in
  *acp\ --stdio\ --process-per-session*)
    while IFS= read -r line; do
      id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
      sid=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      case "$line" in
        *'"method":"initialize"'*)
          printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{},"close":{}}}}}\n' "$id" ;;
        *'"method":"session/new"'*)
          printf 'OPEN new\n' >> "__LOG_PATH__"
          call_no=$(wc -l < "__LOG_PATH__" | tr -d ' ')
          if [ "__FAIL_TURN_2__" = "1" ] && [ "$call_no" = "2" ]; then
            printf '%s\n' 'simulated reseed turn failure' >&2
            exit 1
          fi
          case "$call_no" in
            1) tok="tok-2689-1" ;;
            2) tok="tok-2689-2" ;;
            *) tok="tok-2689-3" ;;
          esac
          printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s","modes":{"availableModes":[{"id":"default"}]},"models":{"currentModelId":"__MODEL__"}}}\n' "$id" "$tok" ;;
        *'"method":"session/resume"'*|*'"method":"session/load"'*)
          printf 'OPEN resume %s\n' "$sid" >> "__LOG_PATH__"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s"}}\n' "$id" "$sid" ;;
        *'"method":"session/prompt"'*)
          call_no=$(wc -l < "__LOG_PATH__" | tr -d ' ')
          case "$call_no" in
            1) in_tok="__T1__" ;;
            2) in_tok="__T2__" ;;
            3) in_tok="__T3__" ;;
            *) in_tok="__T4__" ;;
          esac
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"turn %s"}}}}\n' "$sid" "$call_no"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn","usage":{"inputTokens":%s,"outputTokens":200}}}\n' "$id" "$in_tok" ;;
        *'"method":"session/close"'*)
          printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
          exit 0 ;;
        *)
          if [ -n "$id" ]; then
            printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
          fi ;;
      esac
    done
    ;;
  *--output-format\ stream-json*|*--output-format\ json*|*--no-tools*)
    flat_args=$(printf '%s' "$*" | tr '\n' ' ')
    case "$flat_args" in
      *"--resume "*) printf 'OPEN resume\n' >> "__LOG_PATH__" ;;
      *) printf 'OPEN new\n' >> "__LOG_PATH__" ;;
    esac
    call_no=$(wc -l < "__LOG_PATH__" | tr -d ' ')
    if [ "__FAIL_TURN_2__" = "1" ] && [ "$call_no" = "2" ]; then
      printf '%s\n' 'simulated reseed turn failure' >&2
      exit 1
    fi
    case "$call_no" in
      1) in_tok="__T1__"; tok="tok-2689-1" ;;
      2) in_tok="__T2__"; tok="tok-2689-2" ;;
      3) in_tok="__T3__"; tok="tok-2689-3" ;;
      *) in_tok="__T4__"; tok="tok-2689-3" ;;
    esac
    printf '{"type":"assistant","message":{"id":"msg-2689-%s","model":"__MODEL__","usage":{"input_tokens":%s,"output_tokens":200}}}\n' "$call_no" "$in_tok"
    printf '{"type":"result","subtype":"success","is_error":false,"session_id":"%s","result":"turn %s","usage":{"input_tokens":%s,"output_tokens":200}}\n' "$tok" "$call_no" "$in_tok"
    ;;
  *exec*)
    flat_args=$(printf '%s' "$*" | tr '\n' ' ')
    case "$flat_args" in
      *"exec resume "*) printf 'OPEN resume\n' >> "__LOG_PATH__" ;;
      *) printf 'OPEN new\n' >> "__LOG_PATH__" ;;
    esac
    call_no=$(wc -l < "__LOG_PATH__" | tr -d ' ')
    if [ "__FAIL_TURN_2__" = "1" ] && [ "$call_no" = "2" ]; then
      printf '%s\n' 'simulated reseed turn failure' >&2
      exit 1
    fi
    case "$call_no" in
      1) in_tok="__T1__"; tok="tok-2689-1" ;;
      2) in_tok="__T2__"; tok="tok-2689-2" ;;
      3) in_tok="__T3__"; tok="tok-2689-3" ;;
      *) in_tok="__T4__"; tok="tok-2689-3" ;;
    esac
    printf '{"type":"thread.started","thread_id":"%s"}\n' "$tok"
    printf '{"type":"item.completed","item":{"id":"item-2689-%s","type":"agent_message","text":"turn %s"}}\n' "$call_no" "$call_no"
    printf '{"type":"turn.completed","usage":{"input_tokens":%s,"output_tokens":200}}\n' "$in_tok"
    ;;
  *)
    exit 0
    ;;
esac
"#;
    let script = template
        .replace("__LOG_PATH__", &args_log.display().to_string())
        .replace("__MODEL__", model)
        .replace("__T1__", &tokens.0.to_string())
        .replace("__T2__", &tokens.1.to_string())
        .replace("__T3__", &tokens.2.to_string())
        .replace("__T4__", &tokens.3.to_string())
        .replace("__FAIL_TURN_2__", if fail_turn_2 { "1" } else { "0" });
    fs::write(path, script).expect("write issue 2689 fake cli");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod fake cli");
}

async fn create_reseed_session(
    fx: &ServerFixture,
    label: &str,
    provider: SupportedProvider,
    model: &str,
) -> String {
    let ws = fx.root.join(format!("ws-{label}"));
    fs::create_dir_all(&ws).expect("mkdir ws");
    let (st, proj) = fx
        .req_json(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": format!("Issue 2689 {label}"), "path": ws.to_string_lossy() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, sess) = fx
        .req_json(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": provider.id(),
                "model": model,
                "role": "worker",
                "autonomy": "full",
                "cwd": ws.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{}: {sess}", provider.id());
    sess["sessionId"]
        .as_str()
        .or_else(|| sess["session"]["id"].as_str())
        .expect("sid")
        .to_string()
}

fn read_reseed_calls(args_log: &Path) -> Vec<String> {
    fs::read_to_string(args_log)
        .expect("read args log")
        .lines()
        .map(ToString::to_string)
        .collect()
}

#[tokio::test]
async fn threshold_reseed_is_counted_once() {
    let fx = ServerFixture::start("issue-2689-reseed").await;
    let (st, _) = fx
        .req_json(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": { "autoCompactThresholdPercent": 55 } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let (model, high1, high2, low) = reseed_provider_model(provider);
        let fake_cli = fx.root.join(format!("issue-2689-reseed-{id}-cli.sh"));
        let args_log = fx.root.join(format!("issue-2689-reseed-{id}-args.log"));
        write_reseed_cli(&fake_cli, &args_log, model, (high1, high2, low, low), false);
        fx.server.set_test_provider_bin(Some(fake_cli));

        let sid = create_reseed_session(&fx, &format!("reseed-{id}"), provider, model).await;
        c58_send_turn(&fx, &sid, "turn 1", 1).await;
        c58_send_turn(&fx, &sid, "turn 2", 2).await;
        c58_send_turn(&fx, &sid, "turn 3", 3).await;
        c58_send_turn(&fx, &sid, "turn 4", 4).await;

        let calls = read_reseed_calls(&args_log);
        assert_eq!(calls.len(), 4, "{id}: {calls:?}");
        assert_eq!(calls[0], "OPEN new", "{id}: {}", calls[0]);
        assert_eq!(calls[1], "OPEN new", "{id}: {}", calls[1]);
        assert_eq!(calls[2], "OPEN new", "{id}: {}", calls[2]);
        assert!(calls[3].starts_with("OPEN resume"), "{id}: {}", calls[3]);

        let compaction = c58_compaction(&fx, &sid).await;
        assert_eq!(compaction["autoCompactCount"], 2, "{id}: {compaction}");
        assert_eq!(compaction["deskCompactCount"], 2, "{id}: {compaction}");
        assert_eq!(compaction["providerCompactCount"], 0, "{id}: {compaction}");
        assert_eq!(compaction["countStatus"], "exact", "{id}: {compaction}");
    }

    fx.finish().await;
}

#[tokio::test]
async fn failed_turn_after_a_reseed_is_counted_once() {
    let fx = ServerFixture::start("issue-2689-failed-reseed").await;
    let (st, _) = fx
        .req_json(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "compaction": { "autoCompactThresholdPercent": 55 } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let (model, high1, high2, low) = reseed_provider_model(provider);
        let fake_cli = fx.root.join(format!("issue-2689-failed-{id}-cli.sh"));
        let args_log = fx.root.join(format!("issue-2689-failed-{id}-args.log"));
        write_reseed_cli(&fake_cli, &args_log, model, (high1, high2, low, low), true);
        fx.server.set_test_provider_bin(Some(fake_cli));

        let sid = create_reseed_session(&fx, &format!("failed-{id}"), provider, model).await;
        c58_send_turn(&fx, &sid, "turn 1", 1).await;

        let (st, msg2) = fx
            .req_json(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "turn 2 fails after reseed" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{id}: {msg2}");
        let turn2_id = msg2["turnId"].as_str().expect("turn2 id").to_string();
        let snap2 = fx.wait_session_idle(&sid, 2).await;
        let turn2_status = snap2["turns"]
            .as_array()
            .expect("turns")
            .iter()
            .find(|t| t["id"].as_str() == Some(turn2_id.as_str()))
            .and_then(|t| t["status"].as_str());
        assert_eq!(turn2_status, Some("failed"), "{id}: {snap2}");

        let (st, msg3) = fx
            .req_json(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": "turn 3 succeeds fresh" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{id}: {msg3}");
        let turn3_id = msg3["turnId"].as_str().expect("turn3 id").to_string();
        let snap3 = fx.wait_session_idle(&sid, 3).await;
        let turn3_status = snap3["turns"]
            .as_array()
            .expect("turns")
            .iter()
            .find(|t| t["id"].as_str() == Some(turn3_id.as_str()))
            .and_then(|t| t["status"].as_str());
        assert_eq!(turn3_status, Some("completed"), "{id}: {snap3}");

        let calls = read_reseed_calls(&args_log);
        assert_eq!(calls.len(), 3, "{id}: {calls:?}");
        assert_eq!(calls[0], "OPEN new", "{id}: {}", calls[0]);
        assert_eq!(calls[1], "OPEN new", "{id}: {}", calls[1]);
        assert_eq!(calls[2], "OPEN new", "{id}: {}", calls[2]);

        let compaction = c58_compaction(&fx, &sid).await;
        assert_eq!(compaction["autoCompactCount"], 1, "{id}: {compaction}");
        assert_eq!(compaction["deskCompactCount"], 1, "{id}: {compaction}");
        assert_eq!(compaction["providerCompactCount"], 0, "{id}: {compaction}");
        assert_eq!(compaction["countStatus"], "exact", "{id}: {compaction}");
    }

    fx.finish().await;
}
