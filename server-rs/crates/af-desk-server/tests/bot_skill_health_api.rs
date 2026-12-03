#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::RecordTurnUsageInput;
use af_desk_db::rusqlite::params;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use chrono::{Duration, Utc};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-bot-health-api-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

async fn send_request_raw(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, String, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let payload = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let raw_text = String::from_utf8_lossy(&bytes).into_owned();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, raw_text, parsed)
}

async fn spawn_server(
    label: &str,
    host_mode: HostMode,
) -> (PathBuf, u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-health-api".to_string(),
        host_mode,
        attach_port: None,
        headless_host: true,
        instance_id: format!("inst-health-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (root, port, state, task)
}

async fn pair_session_token(
    port: u16,
    scope: &str,
    project_ids: &[&str],
    device_name: &str,
) -> String {
    let mut pair_req = json!({ "scope": scope, "allowLoopback": true });
    if scope == "qa:node" {
        pair_req["nodeId"] = json!("node-health-test");
        pair_req["projectIds"] = json!(project_ids);
        pair_req["platforms"] = json!(["android"]);
    }
    let (st, _, issued) = send_request_raw(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&pair_req),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair issuance failed: {issued}");
    let code = issued["code"].as_str().expect("pair code").to_string();

    let (st, _, exchanged) = send_request_raw(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": code,
            "deviceName": device_name,
            "scope": scope,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

fn seed_health_fixtures(state: &ServerState, bundled_skill_id: &str) -> (String, String, String) {
    let now = Utc::now();
    let recent_ms = (now - Duration::hours(12)).timestamp_millis();
    let old_ms = (now - Duration::days(18)).timestamp_millis();
    let recent_iso = (now - Duration::hours(6)).to_rfc3339();
    let old_iso = (now - Duration::days(20)).to_rfc3339();
    let soul_sha = "b".repeat(64);
    let git_commit = "c".repeat(40);
    let tree_sha = "d".repeat(64);

    let resume_canary = "rtok-live-secret-canary-987654321".to_string();
    let binding_canary = "bindhash-secret-canary-abcdef123".to_string();
    let body_canary = "TOP-SECRET-BOT-CHAT-CONTENT-DO-NOT-EXPOSE".to_string();

    let db = state.db.as_ref().expect("server db");
    db.with_conn(|conn| {
        for (id, slug, name, bot_state, created) in [
            (
                "bot-a",
                "alpha-bot",
                "Alpha Bot",
                "active",
                recent_ms - 4000,
            ),
            (
                "bot-b",
                "bravo-bot",
                "Bravo Bot",
                "active",
                recent_ms - 3000,
            ),
            (
                "bot-c",
                "charlie-bot",
                "Charlie Bot",
                "active",
                recent_ms - 2000,
            ),
            (
                "bot-d",
                "delta-bot",
                "Delta Bot",
                "active",
                recent_ms - 1000,
            ),
        ] {
            conn.execute(
                "INSERT INTO bots (
                        bot_id, slug, display_name, kind, role, soul_sha256,
                        autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, 'specialist', 'worker', ?4, 0, 1, 1, ?5, ?6, ?6)",
                params![id, slug, name, soul_sha, bot_state, created],
            )?;
        }

        for (bot_id, skill_id) in [
            ("bot-a", bundled_skill_id),
            ("bot-a", "unbundled-local-skill"),
            ("bot-b", bundled_skill_id),
            ("bot-c", "unbundled-local-skill"),
        ] {
            conn.execute(
                "INSERT INTO bot_skills (
                        bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at
                     ) VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
                params![bot_id, skill_id, git_commit, tree_sha, recent_ms],
            )?;
        }

        for (conv_id, bot_id, rtok, bhash, epoch) in [
            (
                "conv-a",
                "bot-a",
                resume_canary.as_str(),
                binding_canary.as_str(),
                4i64,
            ),
            (
                "conv-b",
                "bot-b",
                "rtok-bravo-secret-111",
                "bhash-bravo-222",
                2i64,
            ),
            (
                "conv-c",
                "bot-c",
                "rtok-charlie-secret-333",
                "bhash-charlie-444",
                1i64,
            ),
        ] {
            conn.execute(
                "INSERT INTO bot_conversations (
                        conversation_id, bot_id, title, created_at, updated_at,
                        resume_token, resume_binding_hash, resume_epoch
                     ) VALUES (?1, ?2, 'Conv', ?3, ?3, ?4, ?5, ?6)",
                params![conv_id, bot_id, recent_ms, rtok, bhash, epoch],
            )?;
        }

        let messages = [
            (
                "ma1",
                "conv-a",
                "bot-a",
                1i64,
                "assistant",
                "done",
                body_canary.as_str(),
                recent_ms,
            ),
            (
                "ma2",
                "conv-a",
                "bot-a",
                2,
                "assistant",
                "done",
                "ok",
                recent_ms,
            ),
            (
                "ma3",
                "conv-a",
                "bot-a",
                3,
                "assistant",
                "done",
                "ok",
                recent_ms,
            ),
            (
                "ma-old",
                "conv-a",
                "bot-a",
                4,
                "assistant",
                "failed",
                "old-fail",
                old_ms,
            ),
            (
                "mb1",
                "conv-b",
                "bot-b",
                1,
                "assistant",
                "done",
                "ok",
                recent_ms,
            ),
            (
                "mb2",
                "conv-b",
                "bot-b",
                2,
                "assistant",
                "done",
                "ok",
                recent_ms,
            ),
            (
                "mb3",
                "conv-b",
                "bot-b",
                3,
                "assistant",
                "failed",
                "err",
                recent_ms,
            ),
            (
                "mb4",
                "conv-b",
                "bot-b",
                4,
                "assistant",
                "pending",
                "",
                recent_ms,
            ),
            (
                "mc1",
                "conv-c",
                "bot-c",
                1,
                "assistant",
                "failed",
                "err",
                recent_ms,
            ),
            (
                "mc2",
                "conv-c",
                "bot-c",
                2,
                "assistant",
                "failed",
                "err",
                recent_ms,
            ),
            (
                "mc3",
                "conv-c",
                "bot-c",
                3,
                "assistant",
                "pass1",
                "",
                recent_ms,
            ),
        ];
        for (mid, cid, bid, seq, role, phase, content, ts) in messages {
            conn.execute(
                "INSERT INTO bot_chat_messages (
                        message_id, conversation_id, bot_id, seq, role, content, phase, created_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![mid, cid, bid, seq, role, content, phase, ts],
            )?;
        }
        Ok(())
    })
    .expect("seed bot fixtures");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-a".to_string(),
        turn_id: "turn-a-recent".to_string(),
        thread_id: "conv-a".to_string(),
        project_id: None,
        provider: "claude".to_string(),
        account_id: None,
        model: "claude-sonnet-4-6".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        automation_id: None,
        input_tokens: 1000,
        output_tokens: 300,
        cache_read_tokens: 4000,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        reported_cost_usd: Some(0.25),
        ts: Some(recent_iso),
        ..Default::default()
    })
    .expect("record recent usage");

    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "bot:bot-a".to_string(),
        turn_id: "turn-a-old".to_string(),
        thread_id: "conv-a".to_string(),
        project_id: None,
        provider: "claude".to_string(),
        account_id: None,
        model: "claude-sonnet-4-6".to_string(),
        role: "bot".to_string(),
        source: "bot".to_string(),
        automation_id: None,
        input_tokens: 4000,
        output_tokens: 100,
        cache_read_tokens: 0,
        cache_write_tokens: 1000,
        reasoning_tokens: 0,
        reported_cost_usd: Some(0.4),
        ts: Some(old_iso),
        ..Default::default()
    })
    .expect("record old usage");

    (resume_canary, binding_canary, body_canary)
}

#[tokio::test]
async fn bot_health_summary_http_contract_validation_auth_and_redaction() {
    let (root, port, state, task) = spawn_server("contract", HostMode::Normal).await;
    let releases = af_skill_bundle::registry::reviewed_releases().expect("reviewed releases");
    let expected_bundled_ids: BTreeSet<String> = releases
        .iter()
        .filter(|r| !r.release.revoked)
        .map(|r| r.id.clone())
        .collect();
    assert!(!expected_bundled_ids.is_empty());
    let sample_bundled_skill = expected_bundled_ids
        .iter()
        .next()
        .expect("at least one bundled skill")
        .clone();

    let (resume_canary, binding_canary, body_canary) =
        seed_health_fixtures(&state, &sample_bundled_skill);

    let (st, raw_7d, body_7d) = send_request_raw(
        port,
        "GET",
        "/api/bots/health-summary",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "health summary failed: {raw_7d}");
    assert_eq!(body_7d["schemaVersion"], "bot-skill-health/1");
    assert_eq!(body_7d["windowDays"], 7);
    assert_eq!(body_7d["bundledSkillCount"], expected_bundled_ids.len());
    assert_eq!(body_7d["summary"]["windowDays"], 7);
    assert_eq!(body_7d["summary"]["totalBots"], 4);
    assert_eq!(body_7d["summary"]["healthyBots"], 1);
    assert_eq!(body_7d["summary"]["degradedBots"], 1);
    assert_eq!(body_7d["summary"]["failingBots"], 1);
    assert_eq!(body_7d["summary"]["idleBots"], 1);
    assert_eq!(body_7d["summary"]["totalPinnedSkills"], 4);
    assert_eq!(body_7d["summary"]["openOrphanedMessages"], 2);
    assert_eq!(body_7d["summary"]["overallCacheHitRatio"], 0.8);

    let bots = body_7d["bots"].as_array().expect("bots array");
    let bot_a = bots.iter().find(|b| b["botId"] == "bot-a").expect("bot-a");
    assert_eq!(bot_a["healthStatus"], "healthy");
    assert_eq!(bot_a["doneCount"], 3);
    assert_eq!(bot_a["failedCount"], 0);
    assert_eq!(bot_a["openCount"], 0);
    assert_eq!(bot_a["successRate"], 1.0);
    assert_eq!(bot_a["usageTurns"], 1);
    assert_eq!(bot_a["cacheHitRatio"], 0.8);
    assert_eq!(bot_a["estimatedCostUsd"], 0.25);

    let bot_b = bots.iter().find(|b| b["botId"] == "bot-b").expect("bot-b");
    assert_eq!(bot_b["healthStatus"], "degraded");
    assert_eq!(bot_b["openCount"], 1);

    let bot_c = bots.iter().find(|b| b["botId"] == "bot-c").expect("bot-c");
    assert_eq!(bot_c["healthStatus"], "failing");
    assert_eq!(bot_c["successRate"], 0.0);
    assert_eq!(bot_c["openCount"], 1);

    let bot_d = bots.iter().find(|b| b["botId"] == "bot-d").expect("bot-d");
    assert_eq!(bot_d["healthStatus"], "idle");
    assert!(bot_d["successRate"].is_null());

    let skills = body_7d["skills"].as_array().expect("skills array");
    let bundled_entry = skills
        .iter()
        .find(|s| s["skillId"] == sample_bundled_skill)
        .expect("bundled skill entry");
    assert_eq!(bundled_entry["bundledPresent"], true);
    assert_eq!(bundled_entry["pinnedBotCount"], 2);
    assert_eq!(bundled_entry["healthyBots"], 1);
    assert_eq!(bundled_entry["failingBots"], 0);

    let unbundled_entry = skills
        .iter()
        .find(|s| s["skillId"] == "unbundled-local-skill")
        .expect("unbundled skill entry");
    assert_eq!(unbundled_entry["bundledPresent"], false);
    assert_eq!(unbundled_entry["pinnedBotCount"], 2);
    assert_eq!(unbundled_entry["healthyBots"], 1);
    assert_eq!(unbundled_entry["failingBots"], 1);

    assert!(!raw_7d.contains(&resume_canary));
    assert!(!raw_7d.contains(&binding_canary));
    assert!(!raw_7d.contains(&body_canary));
    assert!(!raw_7d.contains("resumeToken"));
    assert!(!raw_7d.contains("resumeBindingHash"));
    assert!(!raw_7d.contains("resumeEpoch"));
    af_redact::inspect_text_clean(&raw_7d).expect("http json clean of secrets");

    let (st_30d, raw_30d, body_30d) = send_request_raw(
        port,
        "GET",
        "/api/bots/health-summary?days=30",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_30d, StatusCode::OK, "30d failed: {raw_30d}");
    assert_eq!(body_30d["windowDays"], 30);
    let bot_a_30d = body_30d["bots"]
        .as_array()
        .expect("bots 30d")
        .iter()
        .find(|b| b["botId"] == "bot-a")
        .expect("bot-a 30d");
    assert_eq!(bot_a_30d["failedCount"], 1);
    assert_eq!(bot_a_30d["successRate"], 0.75);
    assert_eq!(bot_a_30d["healthStatus"], "degraded");
    assert_eq!(bot_a_30d["usageTurns"], 2);

    for bad_query in ["days=0", "days=91", "days=-3", "days=abc", "days="] {
        let (st_bad, _, bad_body) = send_request_raw(
            port,
            "GET",
            &format!("/api/bots/health-summary?{bad_query}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(
            st_bad,
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_query}, got {st_bad}: {bad_body}"
        );
        assert_eq!(bad_body["error"]["code"], "invalid_window_days");
    }

    let (st_post, _, post_body) = send_request_raw(
        port,
        "POST",
        "/api/bots/health-summary",
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_post, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(post_body["error"]["code"], "method_not_allowed");

    let (st_unauth, _, _) =
        send_request_raw(port, "GET", "/api/bots/health-summary", None, None).await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let repo_path = root.join("repo");
    let (st_proj, _, proj) = send_request_raw(
        port,
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "path": repo_path.display().to_string(), "name": "HealthProj" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let qa_node_token = pair_session_token(port, "qa:node", &[pid.as_str()], "qa-node-1").await;
    let (st_qa_node, _, _) = send_request_raw(
        port,
        "GET",
        "/api/bots/health-summary",
        Some(&qa_node_token),
        None,
    )
    .await;
    assert_eq!(st_qa_node, StatusCode::FORBIDDEN);

    let mobile_ro_token = pair_session_token(port, "mobile:readonly", &[], "phone-ro").await;
    let (st_mobile_ro, _, mobile_body) = send_request_raw(
        port,
        "GET",
        "/api/bots/health-summary?days=7",
        Some(&mobile_ro_token),
        None,
    )
    .await;
    assert_eq!(st_mobile_ro, StatusCode::OK);
    assert_eq!(mobile_body["schemaVersion"], "bot-skill-health/1");

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn bot_health_summary_remains_readable_during_boot_hold() {
    let (root, port, _state, task) = spawn_server("boot-hold", HostMode::BootHold).await;
    let (st, raw, body) = send_request_raw(
        port,
        "GET",
        "/api/bots/health-summary?days=7",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "expected 200 in boot-hold: {raw}");
    assert_eq!(body["schemaVersion"], "bot-skill-health/1");
    assert_eq!(body["summary"]["totalBots"], 0);

    task.abort();
    let _ = fs::remove_dir_all(&root);
}
