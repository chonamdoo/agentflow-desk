#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::write::now_millis;
use af_desk_db::{
    DeskDb, KNOWN_PROVIDER_IDS, RecordTurnUsageInput, check_endpoint_url_against_hosts,
    read_http_endpoint_hosts, read_settings_json,
};
use af_desk_server::agent_instructions::{
    TOKEN_SAVER_SECTION_HEADER, load_effective_instructions_for_session,
};
use af_desk_server::bot_chat_runner::BotChatRuntime;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::power_gate::PowerGate;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::schedule::{
    RoutineSchedulerState, collect_due_routine_slots_in_dir, run_routine_scheduler_tick,
    run_worktree_cleanup_tick,
};
use af_desk_server::server::spawn_server;
use chrono::{TimeDelta, Utc};
use futures_util::StreamExt;
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "g49-settings-runtime-test-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-g49-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn test_config(data_dir: PathBuf, lock_dir: PathBuf) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.0.0-test".to_string(),
        data_dir: Some(data_dir),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        lock_home: lock_dir,
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        instance_id: "inst-g49-test".to_string(),
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

async fn http_req_with_headers(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, http::HeaderMap, Value) {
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, headers, parsed)
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _, parsed) = http_req_with_headers(port, method, path, body).await;
    (status, parsed)
}

use http::Request;

fn run_git(dir: &Path, args: &[&str]) {
    let out = af_desk_server::git_env::git_std_command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn g49_providers_default_and_roles_mutation_controls_created_session() {
    let root = unique_temp_dir("providers-roles");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, patched1) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "default": SupportedProvider::Codex.id(),
                "roles": {
                    "worker": {
                        "provider": SupportedProvider::Claude.id(),
                        "model": "claude-sonnet-4-5",
                        "effort": "low"
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patched1}");

    let (st, s_default_codex) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "cwd": repo_dir.display().to_string(), "role": "agent" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{s_default_codex}");
    assert_eq!(
        s_default_codex["session"]["provider"],
        SupportedProvider::Codex.id()
    );

    let (st, s_reviewer_claude) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "cwd": repo_dir.display().to_string(), "role": "worker" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{s_reviewer_claude}");
    assert_eq!(s_reviewer_claude["session"]["role"], "worker");
    assert_eq!(
        s_reviewer_claude["session"]["provider"],
        SupportedProvider::Claude.id()
    );
    assert_eq!(s_reviewer_claude["session"]["model"], "claude-sonnet-4-5");
    assert_eq!(s_reviewer_claude["session"]["effort"], "low");

    let (st, patched2) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "default": SupportedProvider::Claude.id(),
                "roles": {
                    "worker": {
                        "provider": SupportedProvider::Codex.id(),
                        "model": "gpt-5.4",
                        "effort": "high"
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patched2}");

    let (st, s_default_claude) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "cwd": repo_dir.display().to_string(), "role": "agent" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{s_default_claude}");
    assert_eq!(
        s_default_claude["session"]["provider"],
        SupportedProvider::Claude.id()
    );

    let (st, s_reviewer_codex) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "cwd": repo_dir.display().to_string(), "role": "worker" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{s_reviewer_codex}");
    assert_eq!(
        s_reviewer_codex["session"]["provider"],
        SupportedProvider::Codex.id()
    );
    assert_eq!(s_reviewer_codex["session"]["model"], "gpt-5.4");
    assert_eq!(s_reviewer_codex["session"]["effort"], "high");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_usage_budgets_and_prices_from_settings_json_affect_usage_endpoints() {
    let root = unique_temp_dir("usage-settings");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let now_ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    db.record_turn_usage(RecordTurnUsageInput {
        session_id: "s-usage-g49".to_string(),
        turn_id: "t-usage-g49".to_string(),
        thread_id: "th-usage-g49".to_string(),
        project_id: None,
        provider: SupportedProvider::Claude.id().to_string(),
        account_id: None,
        model: "custom-priced-model".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        automation_id: None,
        input_tokens: 1_000_000,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        reported_cost_usd: None,
        ts: Some(now_ts),
        ..Default::default()
    })
    .expect("record turn usage");

    let today = Utc::now().format("%Y-%m-%d").to_string();
    let report_path = format!("/api/usage/report?from={today}&to={today}");
    let (st, report_before) = http_req(port, Method::GET, &report_path, None).await;
    assert_eq!(st, StatusCode::OK, "{report_before}");
    assert_eq!(report_before["totals"]["estimatedCostUsd"], json!(0.0));
    assert_eq!(report_before["totals"]["unpricedTurns"], json!(1));

    let (st, patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "usage": {
                "prices": [{
                    "provider": SupportedProvider::Claude.id(),
                    "model": "custom-priced-model",
                    "inputPerMTok": 4.25,
                    "outputPerMTok": 10.0,
                    "cacheReadPerMTok": 0.0,
                    "cacheWritePerMTok": 0.0
                }],
                "budgets": [{
                    "id": "b-settings-daily",
                    "projectId": null,
                    "period": "daily",
                    "limitUsd": 2.0,
                    "warnAtPercent": 80,
                    "enabled": true
                }]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, report_after) = http_req(port, Method::GET, &report_path, None).await;
    assert_eq!(st, StatusCode::OK, "{report_after}");
    assert_eq!(report_after["totals"]["estimatedCostUsd"], json!(4.25));
    assert_eq!(report_after["totals"]["unpricedTurns"], json!(0));

    let (st, budgets_after) = http_req(port, Method::GET, "/api/usage/budgets", None).await;
    assert_eq!(st, StatusCode::OK, "{budgets_after}");
    let budgets = budgets_after["budgets"].as_array().expect("budgets");
    assert_eq!(budgets.len(), 1);
    assert_eq!(budgets[0]["budget"]["id"], "b-settings-daily");
    assert_eq!(budgets[0]["spentUsd"], json!(4.25));
    assert_eq!(budgets[0]["state"], "exceeded");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_token_saver_injects_scoped_instructions_across_global_role_and_project() {
    let root = unique_temp_dir("token-saver");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let proj_dir = root.join("proj");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(proj_dir.join(".git")).expect("proj git");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    assert!(
        load_effective_instructions_for_session(
            &data_dir,
            Some(&proj_dir),
            false,
            false,
            "agent",
            Some("proj-1"),
        )
        .is_some_and(|text| !text.contains(TOKEN_SAVER_SECTION_HEADER))
    );

    let (st, patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "tokenSaver": {
                "default": "lite",
                "roles": {
                    "pm": "full"
                },
                "projects": {
                    "proj-1": { "level": "ultra" }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let agent_default = load_effective_instructions_for_session(
        &data_dir,
        Some(&proj_dir),
        false,
        false,
        "agent",
        None,
    )
    .expect("lite instructions");
    assert!(agent_default.contains(TOKEN_SAVER_SECTION_HEADER));
    assert!(agent_default.contains("Use terse answers."));

    let pm_role = load_effective_instructions_for_session(
        &data_dir,
        Some(&proj_dir),
        false,
        false,
        "pm",
        None,
    )
    .expect("full instructions");
    assert!(pm_role.contains("drop filler words, and allow sentence fragments"));

    let proj_override = load_effective_instructions_for_session(
        &data_dir,
        Some(&proj_dir),
        false,
        false,
        "agent",
        Some("proj-1"),
    )
    .expect("ultra instructions");
    assert!(proj_override.contains("One point per line, favor code over prose"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_automations_enabled_master_switch_gates_routine_scheduler() {
    let root = unique_temp_dir("automations-enabled");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data");
    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );

    let bot = db
        .create_bot(&json!({
            "displayName": "SchedBot",
            "agentHarness": SupportedProvider::Claude.id(),
            "role": "pm"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    db.create_bot_routine(
        &bot_id,
        &json!({
            "routineId": "hourly-check",
            "title": "Hourly check",
            "promptMd": "Check status",
            "scheduleMode": "interval",
            "intervalMinutes": 1,
            "timezone": "UTC",
            "paused": false
        }),
    )
    .expect("create routine");

    let start_ms = now_millis() - 120_000;
    let tick_ms = now_millis();

    db.patch_settings_json(&data_dir, &json!({ "automations": { "enabled": false } }))
        .expect("disable automations");
    let mut state_off = RoutineSchedulerState::new(start_ms);
    let due_off = collect_due_routine_slots_in_dir(&db, &data_dir, &mut state_off, tick_ms)
        .expect("collect off");
    assert!(
        due_off.is_empty(),
        "expected 0 due slots when automations.enabled=false: {due_off:?}"
    );

    let runtime = BotChatRuntime {
        db: Arc::clone(&db),
        state: Arc::clone(&Batch3State::default().bot),
        realtime: Arc::new(Batch4State::default()),
        data_dir: data_dir.clone(),
    };
    let power_gate = Arc::new(PowerGate::new());
    let (_tx, rx) = watch::channel(false);
    let mut async_state = RoutineSchedulerState::new(start_ms);
    run_routine_scheduler_tick(&runtime, &power_gate, &mut async_state, tick_ms, &rx).await;
    let runs_while_off = db.list_bot_runs(&bot_id).expect("runs off");
    assert!(runs_while_off.is_empty(), "{runs_while_off:?}");

    db.patch_settings_json(&data_dir, &json!({ "automations": { "enabled": true } }))
        .expect("enable automations");
    let mut state_on = RoutineSchedulerState::new(start_ms);
    let due_on = collect_due_routine_slots_in_dir(&db, &data_dir, &mut state_on, tick_ms)
        .expect("collect on");
    assert!(
        !due_on.is_empty(),
        "expected due slots once automations.enabled=true"
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_worktrees_cleanup_and_after_days_removes_stale_clean_worktree_only() {
    let root = unique_temp_dir("worktrees-cleanup");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");
    run_git(&repo_dir, &["init"]);
    run_git(&repo_dir, &["config", "user.name", "Tester"]);
    run_git(&repo_dir, &["config", "user.email", "tester@example.com"]);
    fs::write(repo_dir.join("README.md"), "base\n").expect("write readme");
    run_git(&repo_dir, &["add", "README.md"]);
    run_git(&repo_dir, &["commit", "-m", "init"]);

    let wt_stale = root.join("wt-stale");
    let wt_open_pr = root.join("wt-open-pr");
    let wt_recent = root.join("wt-recent");
    let wt_default = root.join("wt-default");
    run_git(
        &repo_dir,
        &[
            "worktree",
            "add",
            wt_default.to_str().unwrap(),
            "-b",
            "br-default",
        ],
    );
    run_git(
        &repo_dir,
        &[
            "worktree",
            "add",
            wt_stale.to_str().unwrap(),
            "-b",
            "br-stale",
        ],
    );
    run_git(
        &repo_dir,
        &[
            "worktree",
            "add",
            wt_open_pr.to_str().unwrap(),
            "-b",
            "br-pr",
        ],
    );
    run_git(
        &repo_dir,
        &[
            "worktree",
            "add",
            wt_recent.to_str().unwrap(),
            "-b",
            "br-recent",
        ],
    );

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    let (proj, _) = db
        .create_project(&json!({
            "name": "CleanupRepo",
            "path": repo_dir.display().to_string()
        }))
        .expect("create project");

    let create_desk_wt_session = |wt_dir: &Path| {
        let canon = fs::canonicalize(wt_dir).expect("canon wt");
        let meta = fs::symlink_metadata(&canon).expect("wt meta");
        let fp = af_desk_db::worktree_claims::worktree_fingerprint(&canon, &meta).expect("wt fp");
        let sid = af_desk_db::write::new_uuid();
        let proof = af_desk_db::worktree_claims::CreatedWorktree {
            session_id: sid.clone(),
            project_id: proj.id.clone(),
            path: canon.display().to_string(),
            fingerprint: fp,
        };
        db.create_derived_session_with_worktree(
            &json!({
                "id": sid,
                "projectId": proj.id,
                "provider": SupportedProvider::Claude.id(),
                "role": "agent",
                "cwd": canon.display().to_string(),
                "worktreePath": canon.display().to_string()
            }),
            None,
            None,
            af_desk_db::UsageInitiatorKind::Unknown,
            &proof,
        )
        .expect("create desk_created session")
        .0
    };
    let s_default = create_desk_wt_session(&wt_default);
    db.set_session_archived(&s_default.id, true)
        .expect("archive default");
    let s_stale = create_desk_wt_session(&wt_stale);
    let s_open_pr = create_desk_wt_session(&wt_open_pr);
    let s_recent = create_desk_wt_session(&wt_recent);
    db.set_session_archived(&s_stale.id, true)
        .expect("archive stale");
    db.set_session_archived(&s_open_pr.id, true)
        .expect("archive open pr");
    db.set_session_archived(&s_recent.id, true)
        .expect("archive recent");

    let stale_iso = (Utc::now() - chrono::Duration::days(10)).to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'done', updated_at = ?2 WHERE id IN (?1, ?3, ?4)",
            af_desk_db::rusqlite::params![s_stale.id, stale_iso, s_open_pr.id, s_default.id],
        )?;
        conn.execute(
            "UPDATE sessions SET pr = '{\"number\":7,\"state\":\"open\"}' WHERE id = ?1",
            af_desk_db::rusqlite::params![s_open_pr.id],
        )?;
        Ok(())
    })
    .expect("backdate stale sessions");

    db.patch_settings_json(
        &data_dir,
        &json!({ "worktrees": { "cleanup": false, "afterDays": 3 } }),
    )
    .expect("disable cleanup");
    assert_eq!(
        run_worktree_cleanup_tick(&db, &data_dir, now_millis(), None, None).await,
        0
    );
    assert!(wt_stale.exists());

    let settings = data_dir.join("settings.json");
    let disabled = fs::read(&settings).expect("disabled cleanup");
    for invalid in ["{", "[]"] {
        fs::write(&settings, invalid).expect("invalidate settings");
        assert_eq!(
            run_worktree_cleanup_tick(&db, &data_dir, now_millis(), None, None).await,
            0
        );
        assert!(wt_stale.exists() && wt_default.exists());
        assert_eq!(fs::read_to_string(&settings).expect("settings"), invalid);
    }
    fs::write(&settings, disabled).expect("restore disabled cleanup");
    assert_eq!(
        run_worktree_cleanup_tick(&db, &data_dir, now_millis(), None, None).await,
        0
    );
    db.set_session_archived(&s_stale.id, false)
        .expect("unarchive");
    fs::remove_file(&settings).expect("fresh defaults");
    assert_eq!(
        run_worktree_cleanup_tick(&db, &data_dir, now_millis(), None, None).await,
        1
    );
    assert!(!wt_default.exists() && wt_stale.exists() && wt_open_pr.exists() && wt_recent.exists());
    assert!(!settings.exists());
    db.set_session_archived(&s_stale.id, true)
        .expect("archive again");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'done', updated_at = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![s_stale.id, stale_iso],
        )?;
        Ok(())
    })
    .expect("backdate again");
    fs::write(&settings, "{}").expect("key missing");
    db.patch_settings_json(&data_dir, &json!({ "worktrees": { "afterDays": 30 } }))
        .expect("extend retention");
    assert_eq!(
        run_worktree_cleanup_tick(&db, &data_dir, now_millis(), None, None).await,
        0
    );
    assert!(wt_stale.exists());
    fs::write(&settings, r#"{"worktrees":{"afterDays":3}}"#)
        .expect("shorter retention, cleanup key missing");
    assert_eq!(
        run_worktree_cleanup_tick(&db, &data_dir, now_millis(), None, None).await,
        1
    );
    assert!(!wt_stale.exists(), "stale clean worktree must be removed");
    assert!(wt_open_pr.exists(), "open PR worktree must be preserved");
    assert!(wt_recent.exists(), "recent worktree must be preserved");
    assert!(
        db.get_session(&s_stale.id)
            .expect("get stale")
            .worktree_removed_at
            .is_some()
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_sessions_auto_retry_retries_transient_error_only_when_enabled() {
    let root = unique_temp_dir("auto-retry-settings-err");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let count_file = root.join("calls.txt");
    let state_file = root.join("attempt1.done");
    let fake_cli = root.join("fake-claude");
    fs::write(
        &fake_cli,
        format!(
            "#!/bin/sh\necho 1 >> '{}'\nif [ ! -f '{}' ]; then\n  touch '{}'\n  if [ -f \"$0.break\" ]; then printf '{{' > '{}'; fi\n  echo '503 Service Unavailable: overloaded' >&2\n  exit 1\nfi\necho '{{\"result\":\"recovered-ok\"}}'\n",
            count_file.display(),
            state_file.display(),
            state_file.display(),
            data_dir.join("settings.json").display()
        ),
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    srv.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(10)]));
    let port = srv.port();
    let settings_path = data_dir.join("settings.json");

    let run_turn_and_wait =
        |text: &'static str, expected_status: &'static str, expected_calls: usize| {
            let repo_dir = repo_dir.clone();
            let state_file = state_file.clone();
            let count_file = count_file.clone();
            async move {
                let _ = fs::remove_file(&state_file);
                let _ = fs::remove_file(&count_file);
                let (st, created) = http_req(
                    port,
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": SupportedProvider::Claude.id(),
                        "cwd": repo_dir.display().to_string(),
                        "text": text
                    })),
                )
                .await;
                assert_eq!(st, StatusCode::CREATED, "{created}");
                let sid = created["session"]["id"].as_str().expect("sid");
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                let error = loop {
                    let (_, detail) =
                        http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
                    let turn_status = detail["turns"]
                        .as_array()
                        .and_then(|arr| arr.first())
                        .and_then(|t| t["status"].as_str())
                        .unwrap_or("");
                    if turn_status == "failed" || turn_status == "completed" {
                        assert_eq!(turn_status, expected_status, "{text}: {detail}");
                        break detail["turns"][0]["error"]["code"].clone();
                    }
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "timed out waiting for {text}: {detail}"
                    );
                    tokio::time::sleep(Duration::from_millis(25)).await;
                };
                assert_eq!(
                    fs::read_to_string(&count_file)
                        .expect("calls")
                        .lines()
                        .count(),
                    expected_calls,
                    "{text}"
                );
                error
            }
        };

    let set_retry = |value: bool| async move {
        let (status, body) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "sessions": { "autoRetry": value } })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    };
    set_retry(false).await;
    let transient = run_turn_and_wait("off", "failed", 1).await;
    assert!(transient.is_string(), "{transient}");
    let disabled = fs::read(&settings_path).expect("disabled retry");
    let marker = root.join("fake-claude.break");
    fs::write(&marker, "").expect("break settings from provider");
    let broken = run_turn_and_wait("broken during provider call", "failed", 1).await;
    assert_eq!(fs::read_to_string(&settings_path).unwrap(), "{");
    fs::remove_file(&marker).unwrap();
    fs::write(&settings_path, disabled).expect("restore disabled retry");
    set_retry(true).await;
    fs::remove_file(&state_file).expect("start another attempt");
    srv.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(900)]));
    let (cancelled, ()) = tokio::join!(
        run_turn_and_wait("disable before retry", "failed", 1),
        async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while !state_file.exists() {
                assert!(tokio::time::Instant::now() < deadline);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(160)).await;
            set_retry(false).await;
        }
    );
    assert_eq!(cancelled, transient);
    assert_eq!(broken, transient);
    srv.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(10)]));
    set_retry(true).await;
    run_turn_and_wait("on", "completed", 2).await;
    fs::write(&settings_path, "{}").expect("missing key");
    run_turn_and_wait("missing key", "completed", 2).await;
    fs::remove_file(&settings_path).expect("fresh settings");
    run_turn_and_wait("fresh", "completed", 2).await;

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_providers_http_endpoint_hosts_rejects_invalid_and_checks_allowlist() {
    let root = unique_temp_dir("http-hosts");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st_bad, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "httpEndpointHosts": ["localhost"] } })),
    )
    .await;
    assert_eq!(st_bad, StatusCode::BAD_REQUEST);

    let (st_ok, patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "httpEndpointHosts": ["remote-llm.example.test"] } })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{patched}");

    let hosts = read_http_endpoint_hosts(&read_settings_json(&data_dir));
    assert_eq!(hosts, vec!["remote-llm.example.test".to_string()]);
    assert!(check_endpoint_url_against_hosts("https://other.example.test/v1", &hosts).is_err());
    assert!(check_endpoint_url_against_hosts("https://remote-llm.example.test/v1", &hosts).is_ok());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_claude_owner_session_on_allowlisted_https_api_key_account_succeeds() {
    let root = unique_temp_dir("claude-api-ep");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    fs::write(
        data_dir.join("secrets.json"),
        r#"{"claude_ep_secret":"sk-ant-ep-ready-123"}"#,
    )
    .expect("write secrets");
    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.create_provider_account(&json!({
        "id": "acc-claude-ep",
        "providerKind": SupportedProvider::Claude.id(),
        "label": "Claude Allowlisted Endpoint",
        "authMode": "api_key",
        "vaultSecretRef": "vault:claude_ep_secret",
        "endpointUrl": "https://claude-ep.example.test/v1",
        "enabled": true
    }))
    .expect("create account");
    drop(db);

    let env_log = root.join("env.log");
    let fake_cli = root.join("fake-claude");
    fs::write(
        &fake_cli,
        format!(
            "#!/bin/sh\nset -eu\nprintf '%s|%s\\n' \"${{ANTHROPIC_API_KEY:-}}\" \"${{ANTHROPIC_BASE_URL:-}}\" >> '{}'\nif [ \"${{ANTHROPIC_API_KEY:-}}\" != \"sk-ant-ep-ready-123\" ] || [ \"${{ANTHROPIC_BASE_URL:-}}\" != \"https://claude-ep.example.test/v1\" ]; then\n  echo 'HTTP 401 Unauthorized login_required' >&2\n  exit 1\nfi\necho '{{\"type\":\"result\",\"result\":\"claude-endpoint-ok\",\"session_id\":\"s-ep-1\"}}'\n",
            env_log.display()
        ),
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "httpEndpointHosts": ["claude-ep.example.test"] } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": SupportedProvider::Claude.id(),
            "accountId": "acc-claude-ep",
            "cwd": repo_dir.display().to_string(),
            "text": "ping endpoint"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"].as_str().expect("sid");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (_, detail) = http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
        let turn_status = detail["turns"]
            .as_array()
            .and_then(|arr| arr.last())
            .and_then(|t| t["status"].as_str())
            .unwrap_or("");
        if turn_status == "completed" || turn_status == "failed" {
            assert_eq!(turn_status, "completed", "{detail}");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for endpoint session turn: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let logged = fs::read_to_string(&env_log).expect("env log");
    assert_eq!(
        logged.trim(),
        "sk-ant-ep-ready-123|https://claude-ep.example.test/v1"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_bot_host_rejection_exposes_reason_code_and_null_status_code() {
    let root = unique_temp_dir("bot-host-reject");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");

    fs::write(
        data_dir.join("secrets.json"),
        r#"{"bot_ep_secret":"sk-bot-ep-123"}"#,
    )
    .expect("write secrets");
    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.create_provider_account(&json!({
        "id": "acc-bot-blocked",
        "providerKind": SupportedProvider::Claude.id(),
        "label": "Blocked Endpoint",
        "authMode": "api_key",
        "vaultSecretRef": "vault:bot_ep_secret",
        "endpointUrl": "https://blocked-bot.example.test/v1",
        "enabled": true
    }))
    .expect("create account");
    db.create_bot(&json!({
        "botId": "bot-host-reject",
        "slug": "bot-host-reject",
        "displayName": "Host Reject Bot",
        "role": "researcher",
        "agentHarness": SupportedProvider::Claude.id(),
        "accountId": "acc-bot-blocked"
    }))
    .expect("create bot");
    drop(db);

    let fake_cli = root.join("fake-claude");
    fs::write(
        &fake_cli,
        "#!/bin/sh\necho unexpected-cli-run >&2\nexit 1\n",
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "httpEndpointHosts": ["allowed-only.example.test"] } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let ws_url = format!("ws://127.0.0.1:{port}/ws");
    let mut ws_req = ws_url.into_client_request().expect("ws req");
    ws_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("connect ws");
    let _ = tokio::time::timeout(Duration::from_secs(2), ws.next()).await;

    let (st, sent) = http_req(
        port,
        Method::POST,
        "/api/bots/bot-host-reject/messages",
        Some(json!({
            "conversationId": "conv-host-reject",
            "content": "should fail host check"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let assistant_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant id")
        .to_string();

    let mut failed_event_payload: Option<Value> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && failed_event_payload.is_none() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(remaining, ws.next()).await
        else {
            break;
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let events: Vec<&Value> = if frame["type"] == "events" {
            frame["events"]
                .as_array()
                .map(|arr| arr.iter().collect())
                .unwrap_or_default()
        } else if frame["type"] == "bot.chat.message" {
            vec![&frame]
        } else {
            Vec::new()
        };
        for ev in events {
            if ev["type"] == "bot.chat.message"
                && ev["payload"]["messageId"].as_str() == Some(&assistant_id)
                && ev["payload"]["phase"] == "failed"
            {
                failed_event_payload = Some(ev["payload"].clone());
                break;
            }
        }
    }

    let ev_payload = failed_event_payload.expect("expected failed bot.chat.message stream event");
    assert_eq!(ev_payload["reasonCode"], "endpoint_host_not_allowed");
    assert_eq!(ev_payload.get("statusCode"), Some(&Value::Null));

    let (st, msgs) = http_req(
        port,
        Method::GET,
        "/api/bots/bot-host-reject/messages?conversationId=conv-host-reject",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{msgs}");
    let final_msg = msgs["messages"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|m| m["messageId"].as_str() == Some(&assistant_id))
        })
        .expect("assistant message in GET /messages");
    assert_eq!(final_msg["phase"], "failed");
    assert_eq!(final_msg["reasonCode"], "endpoint_host_not_allowed");
    assert_eq!(final_msg.get("statusCode"), Some(&Value::Null));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_sessions_auto_retry_schedules_resume_after_near_future_usage_limit() {
    let root = unique_temp_dir("limit-auto-retry");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let near_reset = (Utc::now() + TimeDelta::seconds(20)).to_rfc3339();
    let count_file = root.join("calls.txt");
    let state_file = root.join("limit1.done");
    let fake_cli = root.join("fake-claude");
    fs::write(
        &fake_cli,
        format!(
            "#!/bin/sh\necho 1 >> '{}'\nif [ ! -f '{}' ]; then\n  touch '{}'\n  echo 'HTTP 429 Too Many Requests · resets {}' >&2\n  exit 1\nfi\necho '{{\"type\":\"result\",\"result\":\"resumed-after-limit-ok\",\"session_id\":\"s-lim-ok\"}}'\n",
            count_file.display(),
            state_file.display(),
            state_file.display(),
            near_reset
        ),
    )
    .expect("write fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    srv.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(25)]));
    let port = srv.port();

    let (st, legacy_patch) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "sessions": { "autoRetry": true },
            "providers": { "autoSwitchOnLimit": false }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_patch}");
    assert_eq!(legacy_patch["sessions"]["limitResumeMode"], "notify");

    let (st, created_notify) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": SupportedProvider::Claude.id(),
            "role": "agent",
            "cwd": repo_dir.display().to_string(),
            "text": "notify only task"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_notify}");
    let notify_sid = created_notify["session"]["id"]
        .as_str()
        .expect("notify sid");
    let notify_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (_, detail) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{notify_sid}"),
            None,
        )
        .await;
        if detail["session"]["limitNotification"]["state"] == "notified" {
            assert_eq!(detail["turns"].as_array().map(Vec::len), Some(1));
            assert_eq!(detail["session"]["limitResume"]["reason"], "notify_only");
            break;
        }
        assert!(
            tokio::time::Instant::now() < notify_deadline,
            "timed out waiting for notify-mode notification: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        fs::read_to_string(&count_file)
            .expect("notify calls")
            .lines()
            .count(),
        1
    );

    let (st, manual_patch) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "limitResumeMode": "manual" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{manual_patch}");
    assert_eq!(manual_patch["sessions"]["limitResumeMode"], "manual");
    let _ = fs::remove_file(&state_file);
    let _ = fs::remove_file(&count_file);
    let (st, created_manual) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": SupportedProvider::Claude.id(),
            "role": "agent",
            "cwd": repo_dir.display().to_string(),
            "text": "manual task"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_manual}");
    let manual_sid = created_manual["session"]["id"]
        .as_str()
        .expect("manual sid");
    let manual_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (_, detail) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{manual_sid}"),
            None,
        )
        .await;
        if detail["turns"][0]["status"] == "failed" {
            assert_eq!(detail["session"]["limitResume"]["state"], "not_scheduled");
            assert!(detail["session"].get("limitNotification").is_none());
            break;
        }
        assert!(tokio::time::Instant::now() < manual_deadline, "{detail}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        fs::read_to_string(&count_file)
            .expect("manual calls")
            .lines()
            .count(),
        1
    );

    let (st, auto_patch) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "sessions": { "autoRetry": false, "limitResumeMode": "auto_resume" },
            "providers": { "autoSwitchOnLimit": false }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{auto_patch}");
    assert_eq!(auto_patch["sessions"]["autoRetry"], false);
    assert_eq!(auto_patch["sessions"]["limitResumeMode"], "auto_resume");
    let _ = fs::remove_file(&state_file);
    let _ = fs::remove_file(&count_file);

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": SupportedProvider::Claude.id(),
            "role": "agent",
            "cwd": repo_dir.display().to_string(),
            "text": "run task"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"].as_str().expect("sid");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (_, detail) = http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
        let turns = detail["turns"].as_array().cloned().unwrap_or_default();
        if turns.len() >= 2 && turns[1]["status"] == "completed" {
            assert_eq!(turns[0]["status"], "failed", "{detail}");
            assert_eq!(turns[0]["error"]["code"], "usage_limit_reached", "{detail}");
            assert!(detail["session"].get("limitNotification").is_none());
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for scheduled usage-limit auto-retry: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert_eq!(
        fs::read_to_string(&count_file)
            .expect("calls")
            .lines()
            .count(),
        2
    );
    let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), None).expect("db");
    let limit_inbox_for_auto: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM inbox_items WHERE id LIKE ?1",
                [format!("limit-reset:{sid}:%")],
                |row| row.get(0),
            )?)
        })
        .expect("inbox count");
    assert_eq!(limit_inbox_for_auto, 0);
    let origins: Vec<(String, Option<String>)> = db
        .list_items(sid)
        .expect("items")
        .into_iter()
        .filter(|it| it.item["kind"] == "user_message")
        .map(|it| {
            (
                it.item["input"]["text"].as_str().unwrap_or("").to_string(),
                it.item["input"]["origin"].as_str().map(ToString::to_string),
            )
        })
        .collect();
    let first = origins
        .iter()
        .find(|(t, _)| t == "run task")
        .expect("first turn");
    assert_eq!(first.1.as_deref(), Some("owner"));
    let retry = origins
        .iter()
        .find(|(t, _)| t.contains("continue where you left off"))
        .expect("auto retry item");
    assert_eq!(retry.1, None, "the auto-retry prompt is host input");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_project_pm_slot_override_beats_global_pm_provider_model_and_effort() {
    let root = unique_temp_dir("proj-pm-slot");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let (project, _) = db
        .create_project(&json!({
            "name": "Project PM Override",
            "path": repo_dir.display().to_string(),
            "defaultProvider": SupportedProvider::Claude.id()
        }))
        .expect("create project");
    drop(db);

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "pm": {
                    "provider": SupportedProvider::Claude.id(),
                    "model": "claude-sonnet-4-6",
                    "effort": "low"
                },
                "projects": {
                    &project.id: {
                        "pm": {
                            "provider": SupportedProvider::Codex.id(),
                            "model": "gpt-5.3-codex",
                            "effort": "high"
                        }
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "projectId": project.id, "role": "pm" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(
        created["session"]["provider"],
        SupportedProvider::Codex.id()
    );
    assert_eq!(created["session"]["model"], "gpt-5.3-codex");
    assert_eq!(created["session"]["effort"], "high");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g49_resumed_codex_turn_reinjects_token_saver_when_project_override_cleared_to_lite() {
    let root = unique_temp_dir("codex-resume-ts");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo git");

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let (project, _) = db
        .create_project(&json!({
            "name": "Codex Token Saver",
            "path": repo_dir.display().to_string()
        }))
        .expect("create project");
    drop(db);

    let prompts_dir = root.join("prompts");
    fs::create_dir_all(&prompts_dir).expect("prompts dir");
    let fake_cli = root.join("fake-codex");
    fs::write(
        &fake_cli,
        format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nn=$(ls '{}' | wc -l | tr -d ' ')\nlast=''\nfor arg in \"$@\"; do last=\"$arg\"; done\nprintf '%s' \"$last\" > '{}/turn-'\"$n\"'.txt'\necho '{{\"type\":\"thread.started\",\"thread_id\":\"codex-th-ts-1\"}}'\necho '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"codex-ok\"}}}}'\n",
            prompts_dir.display(),
            prompts_dir.display()
        ),
    )
    .expect("write fake codex");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "tokenSaver": {
                "default": "lite",
                "projects": {
                    &project.id: { "level": "full" }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": SupportedProvider::Codex.id(),
            "projectId": project.id,
            "cwd": repo_dir.display().to_string(),
            "text": "turn one full"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"].as_str().expect("sid").to_string();

    let wait_turn_count = |expected: usize| {
        let sid_c = sid.clone();
        async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let (_, detail) =
                    http_req(port, Method::GET, &format!("/api/sessions/{sid_c}"), None).await;
                let turns = detail["turns"].as_array().cloned().unwrap_or_default();
                if turns.len() == expected && turns.iter().all(|t| t["status"] == "completed") {
                    break detail;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for {expected} completed turns: {detail}"
                );
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
    };

    let d1 = wait_turn_count(1).await;
    assert_eq!(d1["session"]["resumeToken"], "codex-th-ts-1");

    let (st, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "tokenSaver": {
                "projects": {
                    &project.id: null
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sent2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "turn two lite" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent2}");
    wait_turn_count(2).await;

    let turn2_prompt = fs::read_to_string(prompts_dir.join("turn-1.txt")).expect("turn 2 prompt");
    assert!(
        turn2_prompt.contains(TOKEN_SAVER_SECTION_HEADER)
            && turn2_prompt.contains("Use terse answers."),
        "expected lite Token Saver note in resumed turn 2 prompt: {turn2_prompt}"
    );

    let (st, sent3) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "turn three unchanged" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent3}");
    wait_turn_count(3).await;

    let turn3_prompt = fs::read_to_string(prompts_dir.join("turn-2.txt")).expect("turn 3 prompt");
    assert!(
        turn3_prompt.contains("turn three unchanged"),
        "{turn3_prompt}"
    );
    assert!(
        !turn3_prompt.contains(TOKEN_SAVER_SECTION_HEADER),
        "unchanged resumed turn 3 must not re-inject Token Saver: {turn3_prompt}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g3_version_schema_guard_controls_read_and_patch() {
    let root = unique_temp_dir("g3-version");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, initial) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    assert_eq!(initial["version"], json!(1));

    for bad_patch in [
        json!({ "version": 2 }),
        json!({ "version": 0 }),
        json!({ "version": "1" }),
        json!({ "version": Value::Null }),
        json!({ "schemaVersion": 2, "theme": "light" }),
        json!({ "schemaVersion": "1" }),
        json!({ "schemaVersion": Value::Null }),
        json!({ "version": 1, "schemaVersion": 2 }),
        json!({ "version": 2, "schemaVersion": 1 }),
    ] {
        let (st_bad, err) = http_req(port, Method::PATCH, "/api/settings", Some(bad_patch)).await;
        assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_settings_patch");
    }

    let file = data_dir.join("settings.json");
    for unsupported in [
        r#"{"version":2,"theme":"light"}"#,
        r#"{"schemaVersion":2,"theme":"light"}"#,
        r#"{"version":1,"schemaVersion":2}"#,
    ] {
        fs::write(&file, unsupported).expect("write unsupported schema version");
        let (st_fail_settings, _) = http_req(port, Method::GET, "/api/settings", None).await;
        assert_eq!(st_fail_settings, StatusCode::INTERNAL_SERVER_ERROR);
        let (st_fail_snap, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
        assert_eq!(st_fail_snap, StatusCode::INTERNAL_SERVER_ERROR);
        let (st_fail_patch, _) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "theme": "dark" })),
        )
        .await;
        assert_eq!(st_fail_patch, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(fs::read_to_string(&file).expect("read"), unsupported);
    }

    fs::write(data_dir.join("settings.json"), r#"{"theme":"light"}"#)
        .expect("write legacy unversioned settings");
    let (st_legacy, legacy_body) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st_legacy, StatusCode::OK, "{legacy_body}");
    assert_eq!(legacy_body["version"], json!(1));
    assert_eq!(legacy_body["theme"], json!("light"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g3_theme_persisted_sync_and_validation() {
    let root = unique_temp_dir("g3-theme");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir.clone()), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, initial) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    assert_eq!(initial["theme"], json!("system"));
    assert_eq!(initial["appearance"]["theme"], json!("system"));

    for bad_patch in [
        json!({ "theme": "neon" }),
        json!({ "theme": 42 }),
        json!({ "appearance": { "theme": "midnight" } }),
    ] {
        let (st_bad, err) = http_req(port, Method::PATCH, "/api/settings", Some(bad_patch)).await;
        assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_settings_patch");
    }

    let (st_app, app_patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "appearance": { "theme": "light" } })),
    )
    .await;
    assert_eq!(st_app, StatusCode::OK, "{app_patched}");
    assert_eq!(app_patched["theme"], json!("light"));
    assert_eq!(app_patched["appearance"]["theme"], json!("light"));
    srv.shutdown().await;

    let srv2 = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("respawn server");
    let port2 = srv2.port();

    let (st_snap, snap) = http_req(port2, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap, StatusCode::OK, "{snap}");
    assert_eq!(snap["settings"]["theme"], json!("light"));
    assert_eq!(snap["settings"]["appearance"]["theme"], json!("light"));

    let (st_top, top_patched) = http_req(
        port2,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "theme": "dark" })),
    )
    .await;
    assert_eq!(st_top, StatusCode::OK, "{top_patched}");
    assert_eq!(top_patched["theme"], json!("dark"));
    assert_eq!(top_patched["appearance"]["theme"], json!("dark"));

    fs::write(data_dir.join("settings.json"), r#"{"theme":"bogus"}"#).expect("corrupt theme");
    let (st_rec, recovered) = http_req(port2, Method::GET, "/api/settings", None).await;
    assert_eq!(st_rec, StatusCode::OK, "{recovered}");
    assert_eq!(recovered["theme"], json!("system"));
    assert_eq!(recovered["appearance"]["theme"], json!("system"));

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g3_locale_persisted_sync_headers_and_validation() {
    let root = unique_temp_dir("g3-locale");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir.clone()), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, hdrs, initial) = http_req_with_headers(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    assert_eq!(initial["settings"]["locale"], json!("ko"));
    assert_eq!(initial["settings"]["appearance"]["language"], json!("ko"));
    assert_eq!(
        hdrs.get("content-language").and_then(|v| v.to_str().ok()),
        Some("ko")
    );

    for bad_patch in [
        json!({ "locale": "fr" }),
        json!({ "locale": 1 }),
        json!({ "appearance": { "language": "ja" } }),
    ] {
        let (st_bad, err) = http_req(port, Method::PATCH, "/api/settings", Some(bad_patch)).await;
        assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_settings_patch");
    }

    let (st_en, en_patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "appearance": { "language": "en" } })),
    )
    .await;
    assert_eq!(st_en, StatusCode::OK, "{en_patched}");
    assert_eq!(en_patched["locale"], json!("en"));
    assert_eq!(en_patched["appearance"]["language"], json!("en"));
    srv.shutdown().await;

    let srv2 = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("respawn server");
    let port2 = srv2.port();

    let (st_s, hdrs_s, body_s) =
        http_req_with_headers(port2, Method::GET, "/api/settings", None).await;
    assert_eq!(st_s, StatusCode::OK, "{body_s}");
    assert_eq!(body_s["locale"], json!("en"));
    assert_eq!(body_s["appearance"]["language"], json!("en"));
    assert_eq!(
        hdrs_s.get("content-language").and_then(|v| v.to_str().ok()),
        Some("en")
    );

    let (st_ko, ko_patched) = http_req(
        port2,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "locale": "ko" })),
    )
    .await;
    assert_eq!(st_ko, StatusCode::OK, "{ko_patched}");
    assert_eq!(ko_patched["locale"], json!("ko"));
    assert_eq!(ko_patched["appearance"]["language"], json!("ko"));

    let (st_snap2, hdrs_snap2, _) =
        http_req_with_headers(port2, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap2, StatusCode::OK);
    assert_eq!(
        hdrs_snap2
            .get("content-language")
            .and_then(|v| v.to_str().ok()),
        Some("ko")
    );

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g3_projects_override_controls_session_provider_and_autonomy() {
    let root = unique_temp_dir("g3-projects");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_a = root.join("repo-a");
    let repo_b = root.join("repo-b");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    for repo in [&repo_a, &repo_b] {
        fs::create_dir_all(repo).expect("repo");
        run_git(repo, &["init", "-q"]);
        run_git(repo, &["config", "user.name", "Test"]);
        run_git(repo, &["config", "user.email", "test@example.com"]);
        fs::write(repo.join("README.md"), "# test\n").expect("readme");
        run_git(repo, &["add", "README.md"]);
        run_git(repo, &["commit", "-qm", "init"]);
    }

    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let (proj_a, _) = db
        .create_project(&json!({ "path": repo_a.display().to_string(), "name": "ProjA" }))
        .expect("create proj_a");
    let (proj_b, _) = db
        .create_project(&json!({ "path": repo_b.display().to_string(), "name": "ProjB" }))
        .expect("create proj_b");
    drop(db);

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir.clone()), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    for bad_patch in [
        json!({ "projects": "bad" }),
        json!({ "projects": { &proj_a.id: "bad" } }),
        json!({ "projects": { &proj_a.id: { "autonomy": "bogus" } } }),
        json!({ "projects": { &proj_a.id: { "defaultProvider": "bogus" } } }),
    ] {
        let (st_bad, err) = http_req(port, Method::PATCH, "/api/settings", Some(bad_patch)).await;
        assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_settings_patch");
    }

    let (st_base, base_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "projectId": &proj_a.id, "cwd": repo_a.display().to_string(), "role": "agent" })),
    )
    .await;
    assert_eq!(st_base, StatusCode::CREATED, "{base_sess}");
    assert_eq!(base_sess["session"]["provider"], json!("claude"));
    assert_eq!(base_sess["session"]["autonomy"], json!("auto"));

    let (st_patch, patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                &proj_a.id: {
                    "defaultProvider": "codex",
                    "model": "gpt-6.2",
                    "autonomy": "supervised"
                }
            }
        })),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK, "{patched}");
    srv.shutdown().await;

    let srv2 = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("respawn server");
    let port2 = srv2.port();

    let (st_a2, sess_a2) = http_req(
        port2,
        Method::POST,
        "/api/sessions",
        Some(json!({ "projectId": &proj_a.id, "cwd": repo_a.display().to_string(), "role": "agent" })),
    )
    .await;
    assert_eq!(st_a2, StatusCode::CREATED, "{sess_a2}");
    assert_eq!(sess_a2["session"]["provider"], json!("codex"));
    assert_eq!(sess_a2["session"]["model"], json!("gpt-6.2"));
    assert_eq!(sess_a2["session"]["autonomy"], json!("supervised"));

    let (st_b, sess_b) = http_req(
        port2,
        Method::POST,
        "/api/sessions",
        Some(json!({ "projectId": &proj_b.id, "cwd": repo_b.display().to_string(), "role": "agent" })),
    )
    .await;
    assert_eq!(st_b, StatusCode::CREATED, "{sess_b}");
    assert_eq!(sess_b["session"]["provider"], json!("claude"));
    assert_eq!(sess_b["session"]["autonomy"], json!("auto"));

    let (st_clear, _) = http_req(
        port2,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "projects": { &proj_a.id: Value::Null } })),
    )
    .await;
    assert_eq!(st_clear, StatusCode::OK);

    let (st_a3, sess_a3) = http_req(
        port2,
        Method::POST,
        "/api/sessions",
        Some(json!({ "projectId": &proj_a.id, "cwd": repo_a.display().to_string(), "role": "agent" })),
    )
    .await;
    assert_eq!(st_a3, StatusCode::CREATED, "{sess_a3}");
    assert_eq!(sess_a3["session"]["provider"], json!("claude"));
    assert_eq!(sess_a3["session"]["autonomy"], json!("auto"));

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g3_corrupted_model_history_syncs_each_provider_and_guards_concurrent_patch() {
    for provider in ["claude", "codex", "agy"] {
        let root = unique_temp_dir(&format!("g3-corrupt-{provider}"));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&lock_dir).expect("lock");
        let file = data_dir.join("settings.json");
        let legacy = json!({
            "version": 1,
            "theme": "dark",
            "setupCompleted": true,
            "providers": {
                "orchestrator": { "provider": provider, "model": 7, "effort": "high" }
            },
            "utilityModel": {
                "provider": provider,
                "model": 7,
                "jobs": { "followups": false }
            },
            "models": {
                "custom": { provider: ["legacy-str", { "id": "keep-obj", "label": "Keep" }] },
                "hidden": { provider: [7, "hidden-ok"] },
                "favorites": [
                    { "provider": provider, "model": "fav-ok", "effort": "high" },
                    { "provider": provider, "model": "" }
                ]
            }
        });
        fs::write(&file, legacy.to_string()).expect("seed corrupted settings");

        let srv = spawn_server(test_config(data_dir.clone(), lock_dir.clone()), None)
            .await
            .expect("spawn server");
        let port = srv.port();

        let disk_after_boot: Value =
            serde_json::from_slice(&fs::read(&file).expect("read after boot")).expect("json");
        assert_eq!(disk_after_boot["utilityModel"]["model"], json!(7));
        assert_eq!(
            disk_after_boot["models"]["custom"][provider][0],
            json!("legacy-str")
        );
        let raw_after_boot = fs::read_to_string(&file).expect("raw after boot");

        let (st_snap, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
        assert_eq!(st_snap, StatusCode::OK, "{snap}");
        assert_eq!(
            snap["settings"]["utilityModel"]["provider"],
            json!(provider)
        );
        assert_eq!(snap["settings"]["utilityModel"]["model"], Value::Null);
        assert_eq!(
            snap["settings"]["utilityModel"]["jobs"]["followups"],
            json!(false)
        );
        assert_eq!(
            snap["settings"]["providers"]["orchestrator"]["model"],
            Value::Null
        );
        assert_eq!(
            snap["settings"]["models"]["custom"][provider],
            json!([{ "id": "legacy-str" }, { "id": "keep-obj", "label": "Keep" }])
        );
        assert_eq!(
            snap["settings"]["models"]["hidden"][provider],
            json!(["hidden-ok"])
        );
        assert_eq!(
            snap["settings"]["models"]["favorites"],
            json!([{ "provider": provider, "model": "fav-ok", "effort": "high" }])
        );
        assert_eq!(
            fs::read_to_string(&file).expect("disk unchanged after read"),
            raw_after_boot
        );

        let (st_partial, err_partial) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "utilityModel": { "jobs": { "sessionTitles": false } } })),
        )
        .await;
        assert_eq!(st_partial, StatusCode::BAD_REQUEST, "{err_partial}");
        assert_eq!(err_partial["error"]["code"], "invalid_settings_patch");
        assert_eq!(
            fs::read_to_string(&file).expect("disk unchanged after rejected partial patch"),
            raw_after_boot
        );

        let (st_repair, repaired) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "version": 1,
                "schemaVersion": 1,
                "providers": { "orchestrator": { "model": null } },
                "utilityModel": { "model": null },
                "models": {
                    "custom": { provider: [{ "id": "repaired-id", "label": "Repaired" }] },
                    "hidden": { provider: ["hidden-ok"] },
                    "favorites": [{ "provider": provider, "model": "fav-ok", "effort": "high" }]
                }
            })),
        )
        .await;
        assert_eq!(st_repair, StatusCode::OK, "{repaired}");
        assert_eq!(repaired["utilityModel"]["jobs"]["followups"], json!(false));

        let (r_bad1, r_bad2, r_good, r_snap) = tokio::join!(
            http_req(
                port,
                Method::PATCH,
                "/api/settings",
                Some(json!({ "utilityModel": { "model": 7 } })),
            ),
            http_req(
                port,
                Method::PATCH,
                "/api/settings",
                Some(json!({ "models": { "custom": { provider: ["bad-race"] } } })),
            ),
            http_req(
                port,
                Method::PATCH,
                "/api/settings",
                Some(json!({ "utilityModel": { "jobs": { "sessionTitles": false } } })),
            ),
            http_req(port, Method::GET, "/api/snapshot", None),
        );
        assert_eq!(r_bad1.0, StatusCode::BAD_REQUEST, "{:?}", r_bad1.1);
        assert_eq!(r_bad2.0, StatusCode::BAD_REQUEST, "{:?}", r_bad2.1);
        assert_eq!(r_good.0, StatusCode::OK, "{:?}", r_good.1);
        assert_eq!(r_snap.0, StatusCode::OK, "{:?}", r_snap.1);

        assert_eq!(r_snap.1["settings"]["utilityModel"]["model"], Value::Null);
        assert_eq!(
            r_snap.1["settings"]["models"]["custom"][provider][0]["id"],
            "repaired-id"
        );
        assert_eq!(
            r_snap.1["settings"]["utilityModel"]["jobs"]["followups"],
            false
        );
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["models"]["custom"][provider][0]["id"], "repaired-id");
        assert_eq!(saved["utilityModel"]["model"], Value::Null);
        assert_eq!(saved["utilityModel"]["jobs"]["sessionTitles"], false);
        assert_eq!(saved["utilityModel"]["jobs"]["followups"], false);
        srv.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn g3_r2_canonical_normalization_map_null_delete_and_bom_guard() {
    let root = unique_temp_dir("g3-r2-regressions");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    let file = data_dir.join("settings.json");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st_norm, patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "autonomy": { "default": " read-only ", "ownerCap": " FULL " },
            "tokenSaver": {
                "default": " FULL ",
                "roles": { "pm": " LITE " },
                "projects": { "p1": { "level": " Ultra " } }
            },
            "providers": {
                "fallbacks": {
                    "orchestrator": [{ "provider": "claude", "model": "claude-sonnet-4" }]
                }
            }
        })),
    )
    .await;
    assert_eq!(st_norm, StatusCode::OK, "{patched}");
    assert_eq!(patched["autonomy"]["default"], json!("read_only"));
    assert_eq!(patched["autonomy"]["ownerCap"], json!("full"));
    assert_eq!(patched["tokenSaver"]["default"], json!("full"));
    assert_eq!(patched["tokenSaver"]["roles"]["pm"], json!("lite"));
    assert_eq!(
        patched["tokenSaver"]["projects"]["p1"]["level"],
        json!("ultra")
    );

    let (st_del, cleared) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "fallbacks": { "orchestrator": null } } })),
    )
    .await;
    assert_eq!(st_del, StatusCode::OK, "{cleared}");
    assert!(
        cleared["providers"]["fallbacks"]
            .get("orchestrator")
            .is_none()
    );

    let (st_lvl_null, err_lvl_null) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "tokenSaver": { "projects": { "p1": { "level": null } } } })),
    )
    .await;
    assert_eq!(st_lvl_null, StatusCode::BAD_REQUEST, "{err_lvl_null}");
    assert_eq!(err_lvl_null["error"]["code"], "invalid_settings_patch");

    let (st_bom, err_bom) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "af": { "workflowDefaults": { "wf1": { "provider": "claude", "model": "\u{feff} " } } }
        })),
    )
    .await;
    assert_eq!(st_bom, StatusCode::BAD_REQUEST, "{err_bom}");
    assert_eq!(err_bom["error"]["code"], "invalid_settings_patch");

    fs::write(
        &file,
        json!({
            "version": 1,
            "factory": { "enabled": false, "killSwitch": false, "killSwitchRevision": 9007199254740992u64 }
        })
        .to_string(),
    )
    .expect("seed unsafe revision");
    let (st_unsafe_get, _) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st_unsafe_get, StatusCode::INTERNAL_SERVER_ERROR);
    let (st_unsafe_snap, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_unsafe_snap, StatusCode::INTERNAL_SERVER_ERROR);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g3_r3_map_null_delete_idempotent_on_default_and_corrupted_containers() {
    let root = unique_temp_dir("g3-r3-map-null-idempotent");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_dir).expect("lock");
    let file = data_dir.join("settings.json");

    let srv = spawn_server(test_config(data_dir.clone(), lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let delete_all = json!({
        "projects": { "p-missing": null },
        "providers": {
            "fallbacks": { "orchestrator": null },
            "projects": {
                "p-missing": null,
                "p-slot": { "orchestrator": null }
            }
        },
        "imageGeneration": { "projects": { "p-missing": null } },
        "tokenSaver": { "projects": { "p-missing": null } },
        "af": { "workflowDefaults": { "wf-missing": null } }
    });
    let (st_fresh, fresh) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(delete_all.clone()),
    )
    .await;
    assert_eq!(st_fresh, StatusCode::OK, "{fresh}");
    assert_eq!(fresh["projects"], json!({}));
    assert_eq!(fresh["providers"]["fallbacks"], json!({}));
    assert_eq!(fresh["providers"]["projects"], json!({ "p-slot": {} }));
    assert_eq!(fresh["imageGeneration"]["projects"], json!({}));
    assert_eq!(fresh["tokenSaver"]["projects"], json!({}));
    assert_eq!(fresh["af"]["workflowDefaults"], json!({}));

    fs::write(
        &file,
        json!({
            "version": 1,
            "projects": 7,
            "providers": { "fallbacks": 7, "projects": 7 },
            "imageGeneration": { "projects": 7 },
            "tokenSaver": { "projects": 7 },
            "af": { "workflowDefaults": 7 }
        })
        .to_string(),
    )
    .expect("seed corrupted parent containers");
    let (st_corrupt, repaired) =
        http_req(port, Method::PATCH, "/api/settings", Some(delete_all)).await;
    assert_eq!(st_corrupt, StatusCode::OK, "{repaired}");
    assert_eq!(repaired["projects"], json!({}));
    assert_eq!(repaired["providers"]["fallbacks"], json!({}));
    assert_eq!(repaired["providers"]["projects"], json!({ "p-slot": {} }));
    assert_eq!(repaired["imageGeneration"]["projects"], json!({}));
    assert_eq!(repaired["tokenSaver"]["projects"], json!({}));
    assert_eq!(repaired["af"]["workflowDefaults"], json!({}));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn utility_model_accepts_only_providers_that_declare_the_one_shot_capability() {
    let root = unique_temp_dir("utility-one-shot");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let mut accepted = 0;
    let mut refused = 0;
    let mut saved = json!("auto");
    for provider in SupportedProvider::ALL {
        let (status, body) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "utilityModel": { "provider": provider.id(), "model": null } })),
        )
        .await;
        if provider
            .descriptor()
            .capabilities
            .supports_display_text(false)
        {
            assert_eq!(status, StatusCode::OK, "{body}");
            saved = json!(provider.id());
            accepted += 1;
        } else {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(body["error"]["code"], "capability_unavailable");
            let message = body["error"]["message"].as_str().expect("message");
            assert!(message.contains(provider.id()), "{message}");
            assert!(message.contains("display_text"), "{message}");
            refused += 1;
        }
        let (_, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
        assert_eq!(snap["settings"]["utilityModel"]["provider"], saved);
    }
    assert!(accepted > 0 && refused > 0, "{accepted} {refused}");
    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": { "agyReadOnlySandbox": true },
            "utilityModel": { "provider": "agy", "model": null }
        })),
    )
    .await;
    let sandbox_host = cfg!(target_os = "macos");
    assert_eq!(status == StatusCode::OK, sandbox_host, "{status} {body}");

    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "utilityModel": { "provider": "future-cli" } })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "unknown_provider");
    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "utilityModel": { "provider": "auto", "model": null } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["utilityModel"]["provider"], "auto");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn provider_settings(provider: &str) -> Vec<(&'static str, Value)> {
    vec![
        (
            "providers.default",
            json!({ "providers": { "default": provider } }),
        ),
        (
            "providers.agent.provider",
            json!({ "providers": { "agent": { "provider": provider } } }),
        ),
        (
            "providers.roles.worker.provider",
            json!({ "providers": { "roles": { "worker": { "provider": provider } } } }),
        ),
        (
            "providers.fallbacks.pm[0].provider",
            json!({ "providers": { "fallbacks": { "pm": [{ "provider": provider, "model": "m" }] } } }),
        ),
        (
            "providers.projects.p1.pm.provider",
            json!({ "providers": { "projects": { "p1": { "pm": { "provider": provider } } } } }),
        ),
        (
            "models.favorites[0].provider",
            json!({ "models": { "favorites": [{ "provider": provider, "model": "m" }] } }),
        ),
        (
            "models.hidden",
            json!({ "models": { "hidden": { provider: ["m"] } } }),
        ),
        (
            "models.custom",
            json!({ "models": { "custom": { provider: [{ "id": "m" }] } } }),
        ),
        (
            "af.workflowDefaults.flow.steps.plan.provider",
            json!({ "af": { "workflowDefaults": { "flow": { "steps": { "plan": { "provider": provider } } } } } }),
        ),
        (
            "usage.prices[0].provider",
            json!({ "usage": { "prices": [{ "provider": provider, "model": "m", "inputPerMTok": 1.0 }] } }),
        ),
    ]
}

fn app_settings() -> Vec<Value> {
    vec![
        json!({ "appearance": { "theme": "dark", "language": "ko" }, "locale": "ko" }),
        json!({ "compaction": { "autoCompactThresholdPercent": 80 } }),
        json!({ "compaction": { "autoCompactThresholdPercent": null } }),
        json!({ "followups": { "enabled": true, "sendOnClick": false } }),
        json!({ "sessions": {
            "prFeedback": true, "autoRetry": true, "conversationQuote": true, "approvedRecall": false
        } }),
        json!({ "lsp": { "enabled": false, "bridgeEnabled": false, "directDownload": false } }),
        json!({ "bots": { "memoryRestoreReview": true } }),
        json!({ "automations": { "enabled": true } }),
        json!({ "worktrees": { "cleanup": false, "afterDays": 14 } }),
        json!({ "autonomy": { "default": "supervised", "ownerCap": "full", "unattendedCap": null } }),
        json!({ "updates": { "mode": "notify" } }),
        json!({ "factory": { "enabled": false, "lessonsAutoInject": true } }),
        json!({ "selfImprovement": { "enabled": false, "captureReviewLessons": false } }),
        json!({ "mobile": { "allowConversationAccountSwitch": true } }),
        json!({ "responseStyle": { "preset": "custom", "customText": "short" } }),
        json!({ "desktop": {
            "launchAtLogin": false, "closeToTray": true, "keepAwake": false, "nativeBrowser": true
        } }),
        json!({ "notifications": {
            "toasts": true, "browser": false, "sound": true,
            "categories": {
                "needs_you": true,
                "failure": true,
                "factory": false,
                "automation": true,
                "turn_completed": false
            }
        } }),
        json!({ "voice": {
            "dictation": {
                "engine": "local", "language": "ko-KR", "pushToTalkShortcut": null,
                "local": { "model": "base" }
            },
            "readAloud": {
                "enabled": true, "content": "summary", "announceSpeaker": false,
                "engine": "browser", "voice": null, "onlyWhenUnfocused": true,
                "quietHours": { "start": "22:00", "end": "07:00", "timezone": "Asia/Seoul" }
            }
        } }),
        json!({ "voice": { "readAloud": { "quietHours": null } } }),
        json!({ "imageGeneration": {
            "engine": "auto", "defaultSize": "1536x1024", "quality": "high", "dailyCap": 5,
            "projects": { "p1": {
                "engine": "codex", "defaultSize": "1024x1536", "quality": "low", "dailyCap": 1
            } }
        } }),
        json!({ "imageGeneration": { "projects": { "p1": null } } }),
        json!({ "tokenSaver": {
            "default": "lite",
            "roles": { "orchestrator": "full", "pm": null, "agent": "off" },
            "projects": { "p1": { "level": "ultra" } }
        } }),
        json!({ "tokenSaver": { "projects": { "p1": null } } }),
        json!({ "utilityModel": {
            "provider": "auto", "model": null,
            "jobs": {
                "followups": true, "readAloudSummary": true, "sessionTitles": true,
                "noticeSummaries": true, "handoffSummaries": true
            }
        } }),
        json!({ "models": {
            "favorites": [{
                "provider": "claude", "model": "m", "effort": "high", "accountId": "acc-1"
            }],
            "hidden": { "codex": ["m"] },
            "custom": { "agy": [{ "id": "m", "label": "M" }] }
        } }),
        json!({ "af": { "workflowDefaults": { "core-stage1": {
            "provider": "codex", "model": null, "effort": "xhigh"
        } } } }),
        json!({ "af": { "workflowDefaults": { "core-stage1": null } } }),
        json!({ "providers": { "orchestrator": {
            "provider": "claude", "accountId": "acc-2", "model": "m", "effort": "high"
        } } }),
        json!({ "providers": { "pm": {
            "provider": "codex", "accountId": null, "model": null, "effort": null
        } } }),
        json!({ "providers": { "projects": { "p1": { "pm": { "provider": "auto" } } } } }),
        json!({ "providers": { "roles": { "task": { "provider": "codex" } } } }),
        json!({ "projects": { "p1": { "defaultAccounts": { "codex": "acc-1" } } } }),
        json!({ "projects": { "defaultAccounts": { "p1": { "codex": "acc-1" } } } }),
        json!({ "providers": {
            "disabled": [],
            "autoSwitchOnLimit": false,
            "multiAccountLogin": false,
            "agyReadOnlySandbox": null,
            "claudeForceLivePreflight": false,
            "httpEndpointHosts": ["llm.example.test"],
            "cliAutoUpdate": { "claude": { "enabled": false } },
            "accountFailover": { "codex": { "autoSwitchOnLimit": false, "backupAccountIds": [] } },
            "orchestrator": { "provider": "claude", "model": null, "effort": null },
            "reviewer": { "provider": "auto", "model": "m", "effort": "max" }
        } }),
        json!({ "usage": { "budgets": [{
            "id": "b1", "projectId": null, "period": "monthly",
            "limitUsd": 20.0, "warnAtPercent": 80, "enabled": true
        }] } }),
        json!({ "compaction": { "idleCompactEnabled": null, "idleCompactMinUsedPercent": null } }),
        json!({ "compaction": { "idleCompactEnabled": false, "idleCompactMinUsedPercent": 40 } }),
        json!({ "compaction": { "idleCompactEnabled": true } }),
        json!({ "compaction": { "idleCompactMinUsedPercent": 90 } }),
    ]
}

#[tokio::test]
async fn unknown_names_and_out_of_range_values_are_refused_without_saving_anything() {
    let root = unique_temp_dir("settings-refused");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let file = data_dir.join("settings.json");
    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();
    let budget = |id: &str, limit: f64, percent: i64| {
        json!({
            "id": id, "projectId": null, "period": "daily",
            "limitUsd": limit, "warnAtPercent": percent, "enabled": true
        })
    };

    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "theme": "dark", "usage": { "budgets": [budget("kept", 5.0, 80)] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved = fs::read(&file).expect("saved settings");

    let refused = [
        ("totallyUnknown", json!({ "totallyUnknown": { "x": 1 } })),
        (
            "notifications.soundd",
            json!({ "notifications": { "soundd": true } }),
        ),
        (
            "notifications.soundd",
            json!({ "notifications": { "soundd": null } }),
        ),
        (
            "notifications.categories.other",
            json!({ "notifications": { "categories": { "other": true } } }),
        ),
        (
            "notifications.categories.turn_completed",
            json!({ "notifications": { "categories": { "turn_completed": null } } }),
        ),
        (
            "imageGeneration.defaultSize",
            json!({ "imageGeneration": { "defaultSize": "999x999" } }),
        ),
        (
            "imageGeneration.projects.p1.defaultSize",
            json!({ "imageGeneration": { "projects": { "p1": { "defaultSize": "999x999" } } } }),
        ),
        (
            "tokenSaver.roles.nobody",
            json!({ "tokenSaver": { "roles": { "nobody": "full" } } }),
        ),
        (
            "tokenSaver.projects.p1.depth",
            json!({ "tokenSaver": { "projects": { "p1": { "level": "full", "depth": 1 } } } }),
        ),
        (
            "models.favorites[0].speed",
            json!({ "models": { "favorites": [{ "provider": "claude", "model": "m", "speed": 1 }] } }),
        ),
        (
            "providers.agent.accountId",
            json!({ "providers": { "agent": { "accountId": "not an account" } } }),
        ),
        (
            "projects.p1.effort",
            json!({ "projects": { "p1": { "effort": "fastest" } } }),
        ),
        (
            "skills.autoLoad",
            json!({ "skills": { "autoLoad": "yes" } }),
        ),
        (
            "compaction.idleCompactEnabled",
            json!({ "compaction": { "idleCompactEnabled": "yes" } }),
        ),
        (
            "compaction.idleCompactMinUsedPercent",
            json!({ "compaction": { "idleCompactMinUsedPercent": 39 } }),
        ),
        (
            "compaction.idleCompactMinUsedPercent",
            json!({ "compaction": { "idleCompactMinUsedPercent": 91 } }),
        ),
        (
            "compaction.idleCompactMinUsedPercent",
            json!({ "compaction": { "idleCompactMinUsedPercent": 50.5 } }),
        ),
        (
            "compaction.idleCompactMinUsedPercent",
            json!({ "compaction": { "idleCompactMinUsedPercent": "50" } }),
        ),
        (
            "usage.budgets[0].limitUsd",
            json!({ "usage": { "budgets": [budget("b1", -5.0, 80)] } }),
        ),
        (
            "usage.budgets[0].warnAtPercent",
            json!({ "usage": { "budgets": [budget("b1", 5.0, 101)] } }),
        ),
        (
            "usage.budgets",
            json!({ "usage": { "budgets": [budget("b1", 5.0, 80), budget("b1", 6.0, 80)] } }),
        ),
        (
            "usage.budgets",
            json!({ "usage": { "budgets": [budget("b1", 5.0, 80), budget(" b1 ", 6.0, 80)] } }),
        ),
        (
            "usage.budgets",
            json!({ "usage": { "budgets": [budget("kept", 5.0, 80), budget("kept", 5.0, 80)] } }),
        ),
    ];
    for (name, mut patch) in refused {
        patch["theme"] = json!("light");
        let (status, body) =
            http_req(port, Method::PATCH, "/api/settings", Some(patch.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{patch} {body}");
        let code = if name.starts_with("compaction.idleCompact") {
            "invalid_compaction_threshold"
        } else {
            "invalid_settings_patch"
        };
        assert_eq!(body["error"]["code"], code, "{body}");
        let message = body["error"]["message"].as_str().expect("message");
        assert!(message.contains(name), "{name}: {message}");
        assert_eq!(fs::read(&file).expect("settings"), saved, "{patch}");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn every_setting_the_apps_send_is_accepted() {
    let root = unique_temp_dir("settings-apps");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    for patch in app_settings() {
        let (status, body) =
            http_req(port, Method::PATCH, "/api/settings", Some(patch.clone())).await;
        assert_eq!(status, StatusCode::OK, "{patch} {body}");
    }
    let (status, whole) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{whole}");
    assert_eq!(whole["compaction"]["idleCompactEnabled"], true, "{whole}");
    assert_eq!(
        whole["compaction"]["idleCompactMinUsedPercent"], 90,
        "{whole}"
    );
    for section in [
        "imageGeneration",
        "notifications",
        "voice",
        "models",
        "tokenSaver",
        "utilityModel",
        "usage",
        "af",
    ] {
        assert!(whole[section].is_object(), "{section}: {whole}");
        let (status, body) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ section: whole[section] })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{section}: {body}");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn provider_settings_follow_the_registry() {
    let root = unique_temp_dir("settings-registry");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let file = data_dir.join("settings.json");
    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    for provider in KNOWN_PROVIDER_IDS {
        for (name, patch) in provider_settings(provider) {
            let (status, body) = http_req(port, Method::PATCH, "/api/settings", Some(patch)).await;
            assert_eq!(status, StatusCode::OK, "{provider} {name}: {body}");
        }
    }
    let saved = fs::read(&file).expect("saved settings");
    for (name, patch) in provider_settings("never-registered") {
        let (status, body) = http_req(port, Method::PATCH, "/api/settings", Some(patch)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
        assert_eq!(body["error"]["code"], "invalid_settings_patch", "{body}");
        let message = body["error"]["message"].as_str().expect("message");
        assert!(message.contains(name), "{name}: {message}");
        assert!(message.contains("never-registered"), "{name}: {message}");
        assert_eq!(fs::read(&file).expect("settings"), saved, "{name}");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn settings_saved_before_the_check_stay_readable_and_are_kept() {
    let root = unique_temp_dir("settings-kept");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let file = data_dir.join("settings.json");
    let old_favorite = json!({ "provider": "never-registered", "model": "old" });
    let old_budget = json!({ "id": "old", "period": "weekly", "limitUsd": 3, "note": "mine" });
    fs::write(
        &file,
        json!({
            "version": 1,
            "totallyUnknown": { "x": 1 },
            "notifications": { "soundd": true, "sound": true },
            "imageGeneration": { "defaultSize": "999x999" },
            "models": {
                "favorites": [old_favorite],
                "custom": { "never-registered": [{ "id": "a" }, { "id": "b" }] }
            }
        })
        .to_string(),
    )
    .expect("seed settings");
    fs::write(
        data_dir.join("usage-settings.json"),
        json!({ "budgets": [old_budget] }).to_string(),
    )
    .expect("seed usage settings");

    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();
    let (status, body) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let new_favorite = json!({ "provider": "claude", "model": "new" });
    let new_budget = json!({
        "id": "new", "projectId": null, "period": "daily",
        "limitUsd": 5.0, "warnAtPercent": 80, "enabled": true
    });
    for patch in [
        json!({ "theme": "dark" }),
        json!({ "notifications": { "soundd": true, "sound": false } }),
        json!({ "imageGeneration": { "defaultSize": "999x999", "quality": "low" } }),
        json!({ "models": { "favorites": [old_favorite, new_favorite] } }),
        json!({ "models": { "custom": { "never-registered": [{ "id": "b" }] } } }),
        json!({ "usage": { "budgets": [old_budget, new_budget] } }),
    ] {
        let (status, body) =
            http_req(port, Method::PATCH, "/api/settings", Some(patch.clone())).await;
        assert_eq!(status, StatusCode::OK, "{patch} {body}");
    }
    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "notifications": { "soundd": false } })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let saved: Value = serde_json::from_slice(&fs::read(&file).expect("settings")).expect("json");
    assert_eq!(saved["theme"], "dark");
    assert_eq!(saved["totallyUnknown"], json!({ "x": 1 }));
    assert_eq!(
        saved["notifications"],
        json!({ "soundd": true, "sound": false })
    );
    assert_eq!(saved["imageGeneration"]["defaultSize"], "999x999");
    assert_eq!(saved["imageGeneration"]["quality"], "low");
    assert_eq!(
        saved["models"]["favorites"],
        json!([old_favorite, new_favorite])
    );
    assert_eq!(
        saved["models"]["custom"]["never-registered"],
        json!([{ "id": "b" }])
    );
    assert_eq!(saved["usage"]["budgets"], json!([old_budget, new_budget]));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn desktop_keep_awake_live_settings_patch_toggles_active_turn_hold() {
    use af_desk_server::power_gate::{FakePowerStateProvider, PowerStateProvider};

    let root = unique_temp_dir("desktop-keep-awake-live");
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();
    let fake = FakePowerStateProvider::new(false, true, 1);
    srv.power_gate()
        .set_test_provider(Some(Arc::clone(&fake) as Arc<dyn PowerStateProvider>));
    assert!(srv.power_gate().is_keep_awake_enabled());

    let hold = srv.power_gate().hold_for_active_turn("live-e2e", true);
    assert_eq!(fake.stats().active_holds, 1);
    assert_eq!(fake.stats().total_holds_acquired, 1);

    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "desktop": { "keepAwake": false } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!srv.power_gate().is_keep_awake_enabled());
    assert_eq!(fake.stats().active_holds, 0);
    assert_eq!(fake.stats().total_holds_released, 1);

    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "desktop": { "keepAwake": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(srv.power_gate().is_keep_awake_enabled());
    assert_eq!(fake.stats().active_holds, 1);
    assert_eq!(fake.stats().total_holds_acquired, 2);

    drop(hold);
    assert_eq!(fake.stats().active_holds, 0);
    assert_eq!(fake.stats().total_holds_released, 2);

    let live_guard = srv
        .power_gate()
        .hold_for_active_turn("concurrent-patch", true);
    let (r1, r2, r3, r4) = tokio::join!(
        http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "desktop": { "keepAwake": false } })),
        ),
        http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "desktop": { "keepAwake": true } })),
        ),
        http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "desktop": { "keepAwake": false } })),
        ),
        http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "desktop": { "keepAwake": true } })),
        ),
    );
    for (status, body) in [r1, r2, r3, r4] {
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, final_settings) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{final_settings}");
    let disk_keep_awake = final_settings["desktop"]["keepAwake"]
        .as_bool()
        .expect("desktop.keepAwake bool");
    assert_eq!(srv.power_gate().is_keep_awake_enabled(), disk_keep_awake);
    assert_eq!(fake.stats().active_holds, usize::from(disk_keep_awake));
    drop(live_guard);
    assert_eq!(fake.stats().active_holds, 0);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn grok_text_only_one_shot_generates_title_rejects_permissions_and_recovers() {
    let root = unique_temp_dir("grok-one-shot-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let work_dir = root.join("work");
    let log_path = root.join("grok-calls.jsonl");
    let mode_path = root.join("utility-mode.txt");
    for dir in [&data_dir, &lock_dir, &work_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let fake_grok = root.join("grok");
    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys

LOG = {log_path:?}
MODE_FILE = {mode_path:?}
args = sys.argv[1:]
if args == ["whoami"] or args[:2] == ["whoami", "--format"]:
    print(json.dumps({{"isAuthenticated": True, "authMethod": "subscription", "userId": "grok-u1"}}))
    sys.exit(0)
if args == ["models"]:
    print("Available models:\n  * grok-4.7 (default)\n")
    sys.exit(0)

is_no_tools = False
for i in range(len(args) - 1):
    if args[i] == "--deny" and args[i + 1] == "*":
        is_no_tools = True

mode = "ok"
if os.path.exists(MODE_FILE):
    with open(MODE_FILE, "r", encoding="utf-8") as f:
        mode = f.read().strip() or "ok"

record = {{
    "isNoTools": is_no_tools,
    "mode": mode,
    "args": args,
    "env": {{
        "GROK_WORKFLOWS": os.environ.get("GROK_WORKFLOWS"),
        "GROK_CLAUDE_MCPS_ENABLED": os.environ.get("GROK_CLAUDE_MCPS_ENABLED"),
        "GROK_CURSOR_MCPS_ENABLED": os.environ.get("GROK_CURSOR_MCPS_ENABLED"),
    }},
    "events": [],
    "permissionReply": None,
}}

def write_log():
    with open(LOG, "a", encoding="utf-8") as f:
        f.write(json.dumps(record) + "\n")

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

effort = {{"id": "reasoning_effort", "currentValue": "high", "options": [{{"value": "low"}}, {{"value": "high"}}]}}
pending_prompt_id = None
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method")
    rid = msg.get("id")
    if method is None:
        if rid == 900:
            record["permissionReply"] = msg.get("result")
            if pending_prompt_id is not None:
                send({{
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {{
                        "sessionId": "s1",
                        "update": {{
                            "sessionUpdate": "agent_message_chunk",
                            "content": {{"type": "text", "text": "POLLUTED_TITLE"}}
                        }}
                    }}
                }})
                send({{"jsonrpc": "2.0", "id": pending_prompt_id, "result": {{"stopReason": "end_turn"}}}})
                pending_prompt_id = None
        continue
    record["events"].append({{"method": method, "params": msg.get("params")}})
    if method == "initialize":
        send({{"jsonrpc": "2.0", "id": rid, "result": {{"protocolVersion": 1}}}})
    elif method == "session/new":
        send({{"jsonrpc": "2.0", "id": rid, "result": {{"sessionId": "s1", "configOptions": [effort], "modes": {{"currentModeId": "default"}}}}}})
    elif method == "session/resume":
        send({{"jsonrpc": "2.0", "id": rid, "error": {{"code": -32600, "message": "resume forbidden"}}}})
    elif method == "_x.ai/hooks/list":
        send({{"jsonrpc": "2.0", "id": rid, "result": {{"result": {{"hooks": [
            {{"name": "plugin/desk-ask-first/0", "matcher": "^Bash$", "disabled": False}},
            {{"name": "plugin/desk-ask-first/1", "matcher": "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$", "disabled": False}}
        ]}}}}}})
    elif method == "session/set_config_option":
        if msg["params"]["configId"] == effort["id"]:
            effort["currentValue"] = msg["params"]["value"]
        send({{"jsonrpc": "2.0", "id": rid, "result": {{"configOptions": [effort]}}}})
    elif method == "session/prompt":
        if is_no_tools and mode == "fail":
            send({{"jsonrpc": "2.0", "id": rid, "error": {{"code": -32000, "message": "simulated failure"}}}})
            continue
        if is_no_tools and mode == "ask_permission":
            pending_prompt_id = rid
            send({{
                "jsonrpc": "2.0",
                "id": 900,
                "method": "session/request_permission",
                "params": {{
                    "sessionId": "s1",
                    "toolCall": {{"toolCallId": "tc-1", "title": "Edit", "kind": "edit"}},
                    "options": [
                        {{"optionId": "allow", "kind": "allow_once"}},
                        {{"optionId": "reject", "kind": "reject_once"}}
                    ]
                }}
            }})
            continue
        text = "Grok Auto Title" if is_no_tools else "Main answer done"
        send({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": "s1",
                "update": {{
                    "sessionUpdate": "agent_message_chunk",
                    "content": {{"type": "text", "text": text}}
                }}
            }}
        }})
        send({{"jsonrpc": "2.0", "id": rid, "result": {{"stopReason": "end_turn"}}}})
    else:
        send({{"jsonrpc": "2.0", "id": rid, "result": {{}}}})

write_log()
"#,
        log_path = log_path.display().to_string(),
        mode_path = mode_path.display().to_string(),
    );
    fs::write(&fake_grok, script).expect("write fake grok");
    fs::set_permissions(&fake_grok, fs::Permissions::from_mode(0o755)).expect("chmod");

    let db_path = data_dir.join("agentflow.db");
    let srv = spawn_server(test_config(data_dir, lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();
    srv.set_test_provider_bin(Some(fake_grok));

    let (status, body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": { "default": "grok", "disabled": ["claude"] },
            "followups": { "enabled": false },
            "utilityModel": {
                "provider": "grok",
                "model": null,
                "jobs": {
                    "sessionTitles": true,
                    "followups": false,
                    "noticeSummaries": true,
                    "handoffSummaries": true
                }
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let read_utility_logs = || -> Vec<Value> {
        let Ok(raw) = fs::read_to_string(&log_path) else {
            return Vec::new();
        };
        raw.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|entry| entry["isNoTools"] == true)
            .collect()
    };

    let run_case = |mode: &str, prompt: &str| {
        let mode_path = mode_path.clone();
        let work_dir = work_dir.clone();
        let prompt = prompt.to_string();
        let mode = mode.to_string();
        async move {
            fs::write(&mode_path, &mode).expect("write mode");
            let (status, created) = http_req(
                port,
                Method::POST,
                "/api/sessions",
                Some(json!({ "provider": "grok", "cwd": work_dir.display().to_string() })),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{created}");
            let sid = created["sessionId"].as_str().expect("sid").to_string();
            let (status, sent) = http_req(
                port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": prompt })),
            )
            .await;
            assert!(status.is_success(), "{status} {sent}");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            loop {
                let (_, sess) =
                    http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
                if sess["session"]["status"] == "idle" {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "session idle timeout: {sess}"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            sid
        }
    };

    let sid_ok = run_case("ok", "hello grok ok").await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let final_ok_title = loop {
        let (_, sess) = http_req(port, Method::GET, &format!("/api/sessions/{sid_ok}"), None).await;
        let current = sess["session"]["title"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if current == "Grok Auto Title" {
            break current;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected auto title, got {current:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(final_ok_title, "Grok Auto Title");
    let ok_logs = read_utility_logs();
    assert_eq!(ok_logs.len(), 1, "{ok_logs:?}");
    let ok_args: Vec<&str> = ok_logs[0]["args"]
        .as_array()
        .expect("args")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for flag in [
        "--no-memory",
        "--disable-web-search",
        "--no-subagents",
        "--no-leader",
        "agent",
        "stdio",
    ] {
        assert!(ok_args.contains(&flag), "{ok_args:?}");
    }
    assert!(
        ok_args.windows(2).any(|w| w == ["--deny", "*"]),
        "{ok_args:?}"
    );
    assert!(
        ok_args
            .windows(2)
            .any(|w| w == ["--permission-mode", "default"]),
        "{ok_args:?}"
    );
    let expected_sandbox = if cfg!(target_os = "macos") {
        "off"
    } else {
        "workspace"
    };
    assert!(
        ok_args
            .windows(2)
            .any(|w| w == ["--sandbox", expected_sandbox]),
        "{ok_args:?}"
    );
    assert_eq!(ok_logs[0]["env"]["GROK_WORKFLOWS"], "0");
    assert_eq!(ok_logs[0]["env"]["GROK_CLAUDE_MCPS_ENABLED"], "false");
    assert_eq!(ok_logs[0]["env"]["GROK_CURSOR_MCPS_ENABLED"], "false");
    let events = ok_logs[0]["events"].as_array().expect("events");
    assert!(
        events.iter().all(|e| e["method"] != "session/resume"),
        "{events:?}"
    );
    let session_new = events
        .iter()
        .find(|e| e["method"] == "session/new")
        .expect("session/new");
    assert_eq!(session_new["params"]["mcpServers"], json!([]));
    assert!(
        events.iter().any(|e| {
            e["method"] == "session/set_config_option"
                && e["params"]["configId"] == "reasoning_effort"
                && e["params"]["value"] == "low"
        }),
        "expected reasoning_effort=low in {events:?}"
    );

    let db = Arc::new(DeskDb::open(&db_path, None).expect("open db"));
    let wait_utility_ledger = |sid: &str| {
        let db = Arc::clone(&db);
        let sid = sid.to_string();
        async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let recorded: i64 = db
                    .with_read_conn(|conn| {
                        Ok(conn.query_row(
                            "SELECT COUNT(*) FROM usage_ledger WHERE session_id = ?1 AND turn_kind = 'utility:session_title'",
                            [sid.as_str()],
                            |row| row.get(0),
                        )?)
                    })
                    .expect("query usage_ledger");
                if recorded >= 1 {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "utility:session_title ledger row missing for {sid}"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };

    wait_utility_ledger(&sid_ok).await;

    let sid_perm = run_case("ask_permission", "hello grok perm").await;
    wait_utility_ledger(&sid_perm).await;
    let perm_logs = read_utility_logs();
    assert_eq!(perm_logs.len(), 2, "{perm_logs:?}");
    assert_eq!(
        perm_logs[1]["permissionReply"]["outcome"]["optionId"], "reject",
        "{:?}",
        perm_logs[1]["permissionReply"]
    );
    let (_, perm_sess) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_perm}"),
        None,
    )
    .await;
    assert_eq!(perm_sess["session"]["status"], "idle");
    assert_eq!(perm_sess["session"]["title"], "hello grok perm");

    let sid_fail = run_case("fail", "hello grok fail").await;
    wait_utility_ledger(&sid_fail).await;
    let fail_logs = read_utility_logs();
    assert_eq!(fail_logs.len(), 3, "{fail_logs:?}");
    let (_, fail_sess) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_fail}"),
        None,
    )
    .await;
    assert_eq!(fail_sess["session"]["status"], "idle");
    assert_eq!(fail_sess["session"]["title"], "hello grok fail");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
