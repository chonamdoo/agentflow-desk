#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::{Connection, params};
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::ServerState;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-run-tokens-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_request(
    port: u16,
    method: Method,
    path_and_query: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, raw) = send_as(port, TEST_TOKEN, method, path_and_query, body).await;
    let json: Value = serde_json::from_str(&raw).expect("parse json response");
    (status, json)
}

async fn send_as(
    port: u16,
    token: &str,
    method: Method,
    path_and_query: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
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
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"));
    if !payload.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(payload)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, String::from_utf8_lossy(&raw).into_owned())
}

fn insert_session(
    conn: &Connection,
    id: &str,
    project_id: &str,
    status: &str,
    af_run: Option<&str>,
    af_task: Option<&str>,
) {
    conn.execute(
        "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, af_run, af_task)
         VALUES (?1, ?2, 'agent', 'user', 'e2e run tokens', ?1, 'write', 'codex', 'gpt-5.4', 'standard', ?3, '/tmp', '2026-12-10T09:00:00Z', '2026-12-10T09:00:00Z', ?4, ?5)",
        params![id, project_id, status, af_run, af_task],
    )
    .expect("insert session");
}

struct TurnSeed<'a> {
    session_id: &'a str,
    turn_id: &'a str,
    project_id: &'a str,
    provider: &'a str,
    model: &'a str,
    input_tokens: i64,
    output_tokens: i64,
    ts: &'a str,
}

fn insert_usage_turn(conn: &Connection, seed: &TurnSeed<'_>) {
    conn.execute(
        "INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES (?1, ?2, 'th-1', ?3, ?4, NULL, ?5, 'agent', 'user', ?6, ?7, 0, 0, 0, NULL, ?8, ?8)",
        params![
            seed.session_id,
            seed.turn_id,
            seed.project_id,
            seed.provider,
            seed.model,
            seed.input_tokens,
            seed.output_tokens,
            seed.ts
        ],
    )
    .expect("insert usage turn");
}

#[tokio::test]
async fn usage_breakdown_aggregates_af_run_and_af_task_with_projection_done_and_null_unpriced_cost()
{
    let root = temp_dir("e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::write(
        data_dir.join("usage-settings.json"),
        r#"{"prices":[],"budgets":[],"rateLimitWarnPercent":85,"timezone":"UTC"}"#,
    )
    .expect("write usage settings");

    let proj_conn = Connection::open(data_dir.join("projection.db")).expect("open projection.db");
    proj_conn
        .execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
             CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
             CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
             CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
             INSERT INTO projects (id, path, kit_json) VALUES ('proj-alpha', '/tmp/alpha', NULL);
             INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES
               ('proj-alpha', 'run-done-multi', 'issue:101', 'DONE', 'done', '{\"run\":\"run-done-multi\",\"desired\":\"done\",\"card_state\":\"DONE\"}'),
               ('proj-alpha', 'run-done-unpriced', 'issue:102', 'PR_OPEN', 'done', '{\"run\":\"run-done-unpriced\",\"desired\":\"done\",\"card_state\":\"PR_OPEN\"}'),
               ('proj-alpha', 'run-live-self-done', 'issue:103', 'DONE', 'live', '{\"run\":\"run-live-self-done\",\"desired\":\"live\",\"card_state\":\"DONE\"}');",
        )
        .expect("seed projection.db");
    drop(proj_conn);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-usage-af-run".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-usage-af-run".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );

    if let Some(db) = state.db.as_ref() {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at)
                 VALUES ('proj-alpha', 'local', 'Alpha', 'alpha', '/tmp/alpha', 1, '2026-12-10T08:00:00Z', '2026-12-10T08:00:00Z')",
                [],
            )?;
            insert_session(
                conn,
                "s-r1-a",
                "proj-alpha",
                "done",
                Some("run-done-multi"),
                Some("task-auth"),
            );
            insert_session(
                conn,
                "s-r1-b",
                "proj-alpha",
                "done",
                Some("run-done-multi"),
                Some("task-auth"),
            );
            insert_session(
                conn,
                "s-r2",
                "proj-alpha",
                "done",
                Some("run-done-unpriced"),
                Some("task-billing"),
            );
            insert_session(
                conn,
                "s-r3",
                "proj-alpha",
                "done",
                Some("run-live-self-done"),
                Some("task-wip"),
            );
            insert_session(conn, "s-plain", "proj-alpha", "done", None, None);

            for seed in [
                TurnSeed {
                    session_id: "s-r1-a",
                    turn_id: "t-1",
                    project_id: "proj-alpha",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 100_000,
                    output_tokens: 10_000,
                    ts: "2026-12-10T10:00:00Z",
                },
                TurnSeed {
                    session_id: "s-r1-b",
                    turn_id: "t-2",
                    project_id: "proj-alpha",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 50_000,
                    output_tokens: 5_000,
                    ts: "2026-12-10T10:05:00Z",
                },
                TurnSeed {
                    session_id: "s-r2",
                    turn_id: "t-3",
                    project_id: "proj-alpha",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 100_000,
                    output_tokens: 10_000,
                    ts: "2026-12-10T10:10:00Z",
                },
                TurnSeed {
                    session_id: "s-r2",
                    turn_id: "t-4",
                    project_id: "proj-alpha",
                    provider: "agy",
                    model: "mystery-unpriced-model",
                    input_tokens: 80_000,
                    output_tokens: 20_000,
                    ts: "2026-12-10T10:15:00Z",
                },
                TurnSeed {
                    session_id: "s-r3",
                    turn_id: "t-5",
                    project_id: "proj-alpha",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 40_000,
                    output_tokens: 10_000,
                    ts: "2026-12-10T10:20:00Z",
                },
                TurnSeed {
                    session_id: "s-plain",
                    turn_id: "t-6",
                    project_id: "proj-alpha",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 90_000,
                    output_tokens: 10_000,
                    ts: "2026-12-10T10:25:00Z",
                },
            ] {
                insert_usage_turn(conn, &seed);
            }
            Ok(())
        })
        .expect("seed desk db");
    }

    let signals = af_desk_server::server::ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = af_desk_server::server::serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, run_bd) = send_request(
        port,
        Method::GET,
        "/api/usage/breakdown?groupBy=af_run&from=2026-12-10&to=2026-12-10",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{run_bd}");
    assert_eq!(run_bd["groupBy"], "af_run");
    assert!(run_bd["totals"]["costUsd"].is_null(), "{run_bd}");
    assert_eq!(run_bd["totals"]["unpricedTurns"], 1, "{run_bd}");

    let af_runs = run_bd["afRuns"].as_array().expect("afRuns");
    assert_eq!(af_runs.len(), 3, "{run_bd}");
    let find_run = |id: &str| {
        af_runs
            .iter()
            .find(|r| r["afRun"] == id)
            .unwrap_or_else(|| panic!("missing afRun {id}: {run_bd}"))
    };

    let r_multi = find_run("run-done-multi");
    assert_eq!(r_multi["completed"], true, "{r_multi}");
    assert_eq!(r_multi["sessions"], 2, "{r_multi}");
    assert_eq!(r_multi["turns"], 2, "{r_multi}");
    assert_eq!(r_multi["totalTokens"], 165_000, "{r_multi}");
    assert_eq!(r_multi["unpricedTurns"], 0, "{r_multi}");
    assert_eq!(r_multi["costUsd"], 0.6, "{r_multi}");
    assert_eq!(r_multi["knownCostUsd"], 0.6, "{r_multi}");
    assert_eq!(r_multi["afTask"], "task-auth", "{r_multi}");

    let r_unpriced = find_run("run-done-unpriced");
    assert_eq!(r_unpriced["completed"], true, "{r_unpriced}");
    assert_eq!(r_unpriced["sessions"], 1, "{r_unpriced}");
    assert_eq!(r_unpriced["turns"], 2, "{r_unpriced}");
    assert_eq!(r_unpriced["totalTokens"], 210_000, "{r_unpriced}");
    assert!(r_unpriced["costUsd"].is_null(), "{r_unpriced}");
    assert_eq!(r_unpriced["knownCostUsd"], 0.4, "{r_unpriced}");
    assert_eq!(r_unpriced["unpricedTurns"], 1, "{r_unpriced}");

    let r_live = find_run("run-live-self-done");
    assert_eq!(r_live["completed"], false, "{r_live}");
    assert_eq!(r_live["runState"], "live", "{r_live}");
    assert_eq!(r_live["totalTokens"], 50_000, "{r_live}");
    assert_eq!(r_live["unpricedTurns"], 0, "{r_live}");
    assert_eq!(r_live["costUsd"], 0.25, "{r_live}");

    let run_buckets = run_bd["buckets"].as_array().expect("run buckets");
    assert_eq!(run_buckets.len(), 3, "{run_bd}");
    let unpriced_bucket = run_buckets
        .iter()
        .find(|b| b["afRun"] == "run-done-unpriced")
        .expect("unpriced bucket");
    assert!(
        unpriced_bucket["totals"]["costUsd"].is_null(),
        "{unpriced_bucket}"
    );
    assert_eq!(unpriced_bucket["totals"]["knownCostUsd"], 0.4);
    assert_eq!(unpriced_bucket["totals"]["unpricedTurns"], 1);

    let summary = &run_bd["afRunSummary"];
    assert_eq!(summary["totalRuns"], 3, "{summary}");
    assert_eq!(summary["completedRuns"], 2, "{summary}");
    assert_eq!(summary["totalTasks"], 3, "{summary}");
    assert_eq!(summary["completedTasks"], 2, "{summary}");
    assert_eq!(summary["totalTokens"], 425_000, "{summary}");
    assert_eq!(summary["completedRunTokens"], 375_000, "{summary}");
    assert_eq!(summary["completedTaskTokens"], 375_000, "{summary}");
    assert_eq!(summary["tokensPerCompletedRun"], 187_500.0, "{summary}");
    assert_eq!(summary["tokensPerCompletedTask"], 187_500.0, "{summary}");
    assert!(summary["costUsd"].is_null(), "{summary}");
    assert_eq!(summary["knownCostUsd"], 1.25, "{summary}");
    assert_eq!(summary["unpricedTurns"], 1, "{summary}");

    let (st, task_bd) = send_request(
        port,
        Method::GET,
        "/api/usage/breakdown?groupBy=af_task&from=2026-12-10&to=2026-12-10",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{task_bd}");
    assert_eq!(task_bd["groupBy"], "af_task");
    let task_buckets = task_bd["buckets"].as_array().expect("task buckets");
    assert_eq!(task_buckets.len(), 3, "{task_bd}");
    let t_auth = task_buckets
        .iter()
        .find(|b| b["afTask"] == "task-auth")
        .expect("task-auth");
    assert_eq!(t_auth["afRun"], "run-done-multi", "{t_auth}");
    assert_eq!(t_auth["completed"], true, "{t_auth}");
    assert_eq!(t_auth["totals"]["totalTokens"], 165_000, "{t_auth}");
    assert_eq!(t_auth["totals"]["costUsd"], 0.6, "{t_auth}");
    let t_billing = task_buckets
        .iter()
        .find(|b| b["afTask"] == "task-billing")
        .expect("task-billing");
    assert_eq!(t_billing["afRun"], "run-done-unpriced", "{t_billing}");
    assert_eq!(t_billing["completed"], true, "{t_billing}");
    assert_eq!(t_billing["totals"]["totalTokens"], 210_000, "{t_billing}");
    assert!(t_billing["totals"]["costUsd"].is_null(), "{t_billing}");
    let t_wip = task_buckets
        .iter()
        .find(|b| b["afTask"] == "task-wip")
        .expect("task-wip");
    assert_eq!(t_wip["afRun"], "run-live-self-done", "{t_wip}");
    assert_eq!(t_wip["completed"], false, "{t_wip}");
    assert_eq!(t_wip["totals"]["totalTokens"], 50_000, "{t_wip}");

    let (st, filtered_bd) = send_request(
        port,
        Method::GET,
        "/api/usage/breakdown?groupBy=af_run&from=2026-12-10&to=2026-12-10&provider=agy",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{filtered_bd}");
    assert_eq!(filtered_bd["afRuns"].as_array().map(Vec::len), Some(1));
    assert_eq!(filtered_bd["afRuns"][0]["afRun"], "run-done-unpriced");
    assert_eq!(filtered_bd["afRuns"][0]["totalTokens"], 100_000);
    assert!(filtered_bd["afRuns"][0]["costUsd"].is_null());

    let (st, post_bd) = send_request(
        port,
        Method::POST,
        "/api/usage/breakdown",
        Some(json!({
            "groupBy": "   ",
            "from": "2026-12-10",
            "to": "2026-12-10"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{post_bd}");
    assert_eq!(post_bd["groupBy"], "provider");
    assert_eq!(post_bd["afRuns"].as_array().map(Vec::len), Some(3));
    assert_eq!(post_bd["afRunSummary"]["tokensPerCompletedRun"], 187_500.0);

    let (st, empty_bd) = send_request(
        port,
        Method::GET,
        "/api/usage/breakdown?groupBy=af_run&from=2026-12-11&to=2026-12-11",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{empty_bd}");
    assert_eq!(empty_bd["afRuns"].as_array().map(Vec::len), Some(0));
    assert!(empty_bd["afRunSummary"]["tokensPerCompletedRun"].is_null());
    assert!(empty_bd["afRunSummary"]["tokensPerCompletedTask"].is_null());
    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn usage_breakdown_isolates_shared_task_and_cross_project_runs_and_reads_start_meta() {
    let root = temp_dir("r2-isolation");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_a = root.join("repo-a");
    let repo_b = root.join("repo-b");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&repo_a).expect("mkdir repo-a");
    fs::create_dir_all(&repo_b).expect("mkdir repo-b");
    fs::write(
        data_dir.join("usage-settings.json"),
        r#"{"prices":[],"budgets":[],"rateLimitWarnPercent":85,"timezone":"UTC"}"#,
    )
    .expect("write usage settings");

    let proj_conn = Connection::open(data_dir.join("projection.db")).expect("open projection.db");
    proj_conn
        .execute_batch(&format!(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
             CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
             CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
             CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
             INSERT INTO projects (id, path, kit_json) VALUES
               ('af-repo-a', '{}', NULL),
               ('af-repo-b', '{}', NULL);
             INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES
               ('af-repo-a', 'run-a', 'issue:1', 'DONE', 'done', '{{}}'),
               ('af-repo-a', 'run-b', 'issue:2', 'DONE', 'live', '{{}}'),
               ('af-repo-b', 'run-cross', 'issue:3', 'DONE', 'done', '{{}}'),
               ('af-repo-a', 'run-meta', 'issue:4', 'DONE', 'done', '{{}}');",
            repo_a.display(),
            repo_b.display()
        ))
        .expect("seed projection.db");
    drop(proj_conn);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-usage-af-run-r2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-usage-af-run-r2".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.clone(),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );

    if let Some(db) = state.db.as_ref() {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at) VALUES
                 ('desk-proj-a', 'local', 'Repo A', 'repo-a', ?1, 1, '2026-12-10T08:00:00Z', '2026-12-10T08:00:00Z'),
                 ('desk-proj-b', 'local', 'Repo B', 'repo-b', ?2, 1, '2026-12-10T08:00:00Z', '2026-12-10T08:00:00Z')",
                params![repo_a.display().to_string(), repo_b.display().to_string()],
            )?;
            insert_session(conn, "s-a", "desk-proj-a", "done", Some("run-a"), Some("t1"));
            insert_session(conn, "s-b", "desk-proj-a", "done", Some("run-b"), Some("t1"));
            insert_session(
                conn,
                "s-cross-a",
                "desk-proj-a",
                "done",
                Some("run-cross"),
                Some("t-cross"),
            );
            insert_session(
                conn,
                "s-cross-b",
                "desk-proj-b",
                "done",
                Some("run-cross"),
                Some("t-cross"),
            );
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, start_meta, af_run, af_task)
                 VALUES ('s-meta', 'desk-proj-a', 'agent', 'user', 'meta session', 's-meta', 'write', 'codex', 'gpt-5.4', 'standard', 'done', '/tmp', '2026-12-10T09:00:00Z', '2026-12-10T09:00:00Z', '{\"afRun\":\"run-meta\",\"afTask\":\"t-meta\"}', NULL, NULL)",
                [],
            )?;
            for seed in [
                TurnSeed {
                    session_id: "s-a",
                    turn_id: "t-a",
                    project_id: "desk-proj-a",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 100_000,
                    output_tokens: 10_000,
                    ts: "2026-12-10T10:00:00Z",
                },
                TurnSeed {
                    session_id: "s-b",
                    turn_id: "t-b",
                    project_id: "desk-proj-a",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 200_000,
                    output_tokens: 20_000,
                    ts: "2026-12-10T10:05:00Z",
                },
                TurnSeed {
                    session_id: "s-cross-a",
                    turn_id: "t-ca",
                    project_id: "desk-proj-a",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 50_000,
                    output_tokens: 5_000,
                    ts: "2026-12-10T10:10:00Z",
                },
                TurnSeed {
                    session_id: "s-cross-b",
                    turn_id: "t-cb",
                    project_id: "desk-proj-b",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 60_000,
                    output_tokens: 6_000,
                    ts: "2026-12-10T10:15:00Z",
                },
                TurnSeed {
                    session_id: "s-meta",
                    turn_id: "t-meta",
                    project_id: "desk-proj-a",
                    provider: "codex",
                    model: "gpt-5.4",
                    input_tokens: 80_000,
                    output_tokens: 8_000,
                    ts: "2026-12-10T10:20:00Z",
                },
            ] {
                insert_usage_turn(conn, &seed);
            }
            Ok(())
        })
        .expect("seed desk db");
    }

    let signals = af_desk_server::server::ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = af_desk_server::server::serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, bd) = send_request(
        port,
        Method::GET,
        "/api/usage/breakdown?groupBy=af_task&from=2026-12-10&to=2026-12-10",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bd}");

    let tasks = bd["afTasks"].as_array().expect("afTasks");
    let t1_rows: Vec<&Value> = tasks.iter().filter(|t| t["afTask"] == "t1").collect();
    assert_eq!(t1_rows.len(), 2, "{bd}");
    let t1_a = t1_rows
        .iter()
        .find(|t| t["afRun"] == "run-a")
        .expect("run-a t1");
    let t1_b = t1_rows
        .iter()
        .find(|t| t["afRun"] == "run-b")
        .expect("run-b t1");
    assert_eq!(t1_a["completed"], true, "{t1_a}");
    assert_eq!(t1_a["totalTokens"], 110_000, "{t1_a}");
    assert_eq!(t1_b["completed"], false, "{t1_b}");
    assert_eq!(t1_b["totalTokens"], 220_000, "{t1_b}");

    let runs = bd["afRuns"].as_array().expect("afRuns");
    let cross_a = runs
        .iter()
        .find(|r| r["projectId"] == "desk-proj-a" && r["afRun"] == "run-cross")
        .expect("proj-a run-cross");
    let cross_b = runs
        .iter()
        .find(|r| r["projectId"] == "desk-proj-b" && r["afRun"] == "run-cross")
        .expect("proj-b run-cross");
    assert_eq!(cross_a["completed"], false, "{cross_a}");
    assert_eq!(cross_b["completed"], true, "{cross_b}");

    let meta_run = runs
        .iter()
        .find(|r| r["afRun"] == "run-meta")
        .expect("run-meta");
    assert_eq!(meta_run["completed"], true, "{meta_run}");
    assert_eq!(meta_run["afTask"], "t-meta", "{meta_run}");

    assert_eq!(bd["afRunSummary"]["completedTasks"], 3, "{bd}");
    assert_eq!(bd["afRunSummary"]["completedTaskTokens"], 264_000, "{bd}");
    assert_eq!(
        bd["afRunSummary"]["tokensPerCompletedTask"], 88_000.0,
        "{bd}"
    );

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

const ALPHA_TOKENS: i64 = 114_000;
const BRAVO_TOKENS: i64 = 7_000;
const DAY: &str = "from=2026-12-10&to=2026-12-10";
const PHONES: [(&str, &str); 2] = [
    ("cds_2651_public", "pub-alpha"),
    ("cds_2651_stored", "stored-alpha"),
];

struct TwoProjects {
    port: u16,
    root: PathBuf,
    state: Arc<ServerState>,
    server: tokio::task::JoinHandle<()>,
}

impl TwoProjects {
    async fn start(label: &str, alpha_public: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let alpha_dir = root.join("repo-alpha");
        let bravo_dir = root.join("repo-bravo");
        for dir in [&data_dir, &lock_dir, &alpha_dir, &bravo_dir] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::write(
            data_dir.join("usage-settings.json"),
            r#"{"prices":[],"budgets":[],"rateLimitWarnPercent":85,"timezone":"UTC"}"#,
        )
        .expect("write usage settings");
        let projection =
            Connection::open(data_dir.join("projection.db")).expect("open projection.db");
        projection
            .execute_batch(
                "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
                 CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
                 CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
                 CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);",
            )
            .expect("create projection.db");
        for (id, dir) in [(alpha_public, &alpha_dir), ("pub-bravo", &bravo_dir)] {
            projection
                .execute(
                    "INSERT INTO projects (id, path, kit_json) VALUES (?1, ?2, NULL)",
                    params![id, dir.display().to_string()],
                )
                .expect("register project");
        }
        drop(projection);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let devices: Vec<Value> = PHONES
            .iter()
            .map(|(token, project)| {
                json!({
                    "id": format!("dev-{token}"),
                    "tokenHash": sha256_lower_hex(token.as_bytes()),
                    "label": format!("Phone {token}"),
                    "scope": "mobile:standard",
                    "boundHost": format!("127.0.0.1:{port}"),
                    "expiresAt": "2099-01-01T00:00:00Z",
                    "projectIds": [project]
                })
            })
            .collect();
        fs::write(
            data_dir.join("remote-access.json"),
            json!({ "devices": devices }).to_string(),
        )
        .expect("write remote-access");
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.9.0-2651".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            instance_id: format!("inst-2651-{label}"),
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
        state
            .db
            .as_ref()
            .expect("db")
            .with_conn(|conn| {
                for (id, name, dir) in [
                    ("stored-alpha", "Alpha", &alpha_dir),
                    ("stored-bravo", "Bravo", &bravo_dir),
                ] {
                    conn.execute(
                        "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at)
                         VALUES (?1, 'local', ?2, ?1, ?3, 1, '2026-12-10T08:00:00Z', '2026-12-10T08:00:00Z')",
                        params![id, name, dir.display().to_string()],
                    )?;
                }
                for (session_id, project_id, provider, model, input_tokens) in [
                    ("s-alpha", "stored-alpha", "codex", "gpt-5.4", 110_000),
                    (
                        "s-alpha-local",
                        "stored-alpha",
                        "never-seen-provider",
                        "local-model",
                        4_000,
                    ),
                    ("s-bravo", "stored-bravo", "codex", "gpt-5.4", BRAVO_TOKENS),
                ] {
                    insert_session(conn, session_id, project_id, "done", None, None);
                    insert_usage_turn(
                        conn,
                        &TurnSeed {
                            session_id,
                            turn_id: "t-1",
                            project_id,
                            provider,
                            model,
                            input_tokens,
                            output_tokens: 0,
                            ts: "2026-12-10T10:00:00Z",
                        },
                    );
                }
                Ok(())
            })
            .expect("seed desk db");
        let signals = af_desk_server::server::ShutdownSignals::register().expect("signals");
        let srv_state = Arc::clone(&state);
        let server = tokio::spawn(async move {
            let _ = af_desk_server::server::serve_with_signals(listener, srv_state, signals).await;
        });
        Self {
            port,
            root,
            state,
            server,
        }
    }

    async fn report(&self, token: &str, filter: &str) -> Value {
        let path = format!("/api/usage/report?{DAY}{filter}");
        let (status, raw) = send_as(self.port, token, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}: {raw}");
        serde_json::from_str(&raw).expect("parse report")
    }

    async fn reads(&self, token: &str, project: &str) -> Vec<(String, StatusCode, String)> {
        let mut answers = Vec::new();
        for (method, path, body) in [
            (Method::GET, format!("/api/usage/projects/{project}"), None),
            (
                Method::GET,
                format!("/api/usage/report?{DAY}&projectId={project}"),
                None,
            ),
            (
                Method::GET,
                format!("/api/usage/breakdown?{DAY}&groupBy=project&projectId={project}"),
                None,
            ),
            (
                Method::POST,
                "/api/usage/breakdown".to_string(),
                Some(json!({
                    "groupBy": "project",
                    "from": "2026-12-10",
                    "to": "2026-12-10",
                    "projectId": project
                })),
            ),
            (
                Method::GET,
                format!("/api/usage/export.csv?{DAY}&projectId={project}"),
                None,
            ),
        ] {
            let context = format!("{token} {method} {path} {project}");
            let (status, raw) = send_as(self.port, token, method, &path, body).await;
            answers.push((context, status, raw));
        }
        answers
    }

    fn stop(self) {
        self.server.abort();
        self.state.release_lock();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn tokens_in(raw: &str) -> i64 {
    match serde_json::from_str::<Value>(raw) {
        Ok(answer) => answer["totals"]["totalTokens"].as_i64().unwrap_or(0),
        Err(_) => raw
            .lines()
            .skip(1)
            .filter_map(|line| line.split(',').nth(7)?.parse::<i64>().ok())
            .sum(),
    }
}

fn texts<'a>(rows: &'a Value, field: &str) -> Vec<&'a str> {
    let mut found: Vec<&str> = rows
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row[field].as_str())
        .collect();
    found.sort_unstable();
    found
}

#[tokio::test]
async fn usage_of_one_project_is_the_same_by_its_registered_and_its_stored_id() {
    let fx = TwoProjects::start("one-project", "pub-alpha").await;
    for token in [TEST_TOKEN, PHONES[0].0, PHONES[1].0] {
        for project in ["pub-alpha", "stored-alpha"] {
            for (context, status, raw) in fx.reads(token, project).await {
                assert_eq!(status, StatusCode::OK, "{context}: {raw}");
                assert_eq!(tokens_in(&raw), ALPHA_TOKENS, "{context}: {raw}");
                if let Ok(answer) = serde_json::from_str::<Value>(&raw) {
                    assert_eq!(answer["totals"]["unpricedTurns"], 1, "{context}: {raw}");
                }
                assert!(!raw.contains("bravo"), "{context}: {raw}");
            }
        }
    }
    fx.stop();
}

#[tokio::test]
async fn a_phone_limited_to_one_project_reads_no_usage_of_another_by_either_id() {
    let fx = TwoProjects::start("limited-phone", "pub-alpha").await;
    for project in ["pub-bravo", "stored-bravo"] {
        for (context, status, raw) in fx.reads(TEST_TOKEN, project).await {
            assert_eq!(status, StatusCode::OK, "{context}: {raw}");
            assert_eq!(tokens_in(&raw), BRAVO_TOKENS, "{context}: {raw}");
        }
        for (token, _) in PHONES {
            let expected_statuses = [
                StatusCode::NOT_FOUND,
                StatusCode::OK,
                StatusCode::OK,
                StatusCode::NOT_FOUND,
                StatusCode::OK,
            ];
            let answers = fx.reads(token, project).await;
            assert_eq!(answers.len(), expected_statuses.len());
            for ((context, status, raw), expected) in answers.into_iter().zip(expected_statuses) {
                assert_eq!(status, expected, "{context}: {raw}");
                assert_eq!(tokens_in(&raw), 0, "{context}: {raw}");
                assert!(
                    !raw.replace(project, "").to_lowercase().contains("bravo"),
                    "{context}: {raw}"
                );
            }
        }
    }
    for (token, _) in PHONES {
        let report = fx.report(token, "").await;
        assert_eq!(report["totals"]["totalTokens"], ALPHA_TOKENS, "{report}");
        assert_eq!(texts(&report["byProject"], "key"), ["pub-alpha"]);
        assert!(!report.to_string().to_lowercase().contains("bravo"));
    }
    fx.stop();
}

#[tokio::test]
async fn a_usage_report_names_each_project_by_its_registered_id() {
    let fx = TwoProjects::start("report-ids", "pub-alpha").await;
    let report = fx.report(TEST_TOKEN, "").await;
    let registered = ["pub-alpha", "pub-bravo"];
    assert_eq!(texts(&report["byProject"], "key"), registered, "{report}");
    assert_eq!(texts(&report["byProject"], "label"), ["Alpha", "Bravo"]);
    assert_eq!(texts(&report["series"]["project"], "key"), registered);
    assert_eq!(
        texts(&report["topSessions"], "projectId"),
        ["pub-alpha", "pub-alpha", "pub-bravo"]
    );
    for bucket in report["byProject"].as_array().expect("byProject") {
        let key = bucket["key"].as_str().expect("key");
        let picked = fx.report(TEST_TOKEN, &format!("&projectId={key}")).await;
        assert_eq!(picked["totals"], bucket["totals"], "{key}: {picked}");
        assert_eq!(picked["query"]["projectId"], key, "{picked}");
    }
    let (status, breakdown) = send_request(
        fx.port,
        Method::GET,
        &format!("/api/usage/breakdown?{DAY}&groupBy=project"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{breakdown}");
    assert_eq!(texts(&breakdown["buckets"], "key"), registered);
    fx.stop();
}

#[tokio::test]
async fn each_day_of_one_project_is_the_same_by_its_registered_and_its_stored_id() {
    let fx = TwoProjects::start("report-days", "pub-alpha").await;
    let db = fx.state.db.as_ref().expect("db");
    db.with_conn(|conn| {
        for (session_id, project_id, day, input_tokens) in [
            ("s-alpha", "stored-alpha", "2026-12-12", 500),
            ("s-bravo", "stored-bravo", "2026-12-11", 900),
            ("s-bravo", "stored-bravo", "2026-12-12", 900),
        ] {
            insert_usage_turn(
                conn,
                &TurnSeed {
                    session_id,
                    turn_id: day,
                    project_id,
                    provider: "never-seen-provider",
                    model: "local-model",
                    input_tokens,
                    output_tokens: 0,
                    ts: &format!("{day}T10:00:00Z"),
                },
            );
        }
        Ok(())
    })
    .expect("seed days");
    let expected = [
        ("2026-12-10".to_string(), ALPHA_TOKENS),
        ("2026-12-12".to_string(), 500),
    ];
    for token in [TEST_TOKEN, PHONES[0].0, PHONES[1].0] {
        for project in ["pub-alpha", "stored-alpha"] {
            let path =
                format!("/api/usage/report?from=2026-12-01&to=2026-12-14&projectId={project}");
            let (status, raw) = send_as(fx.port, token, Method::GET, &path, None).await;
            assert_eq!(status, StatusCode::OK, "{token} {project}: {raw}");
            let report: Value = serde_json::from_str(&raw).expect("parse report");
            let mut days: Vec<(String, i64)> = report["byDay"]
                .as_array()
                .expect("byDay")
                .iter()
                .map(|day| {
                    (
                        day["key"].as_str().expect("key").to_string(),
                        day["totals"]["totalTokens"].as_i64().expect("totalTokens"),
                    )
                })
                .collect();
            days.sort();
            assert_eq!(days, expected, "{token} {project}: {raw}");
        }
    }
    fx.stop();
}

#[tokio::test]
async fn an_ambiguous_registration_keeps_the_whole_report_and_refuses_one_project() {
    let fx = TwoProjects::start("ambiguous", "stored-bravo").await;
    let report = fx.report(TEST_TOKEN, "").await;
    assert_eq!(
        report["totals"]["totalTokens"],
        ALPHA_TOKENS + BRAVO_TOKENS,
        "{report}"
    );
    assert_eq!(
        texts(&report["byProject"], "key"),
        ["stored-alpha", "stored-bravo"],
        "{report}"
    );
    for (context, status, raw) in fx.reads(TEST_TOKEN, "stored-bravo").await {
        assert_eq!(status, StatusCode::CONFLICT, "{context}: {raw}");
        assert!(raw.contains("ambiguous_project"), "{context}: {raw}");
    }

    let db = fx.state.db.as_ref().expect("db");
    db.with_conn(|conn| {
        insert_usage_turn(
            conn,
            &TurnSeed {
                session_id: "s-alpha",
                turn_id: "t-home",
                project_id: "",
                provider: "never-seen-provider",
                model: "local-model",
                input_tokens: 300,
                output_tokens: 0,
                ts: "2026-12-10T10:00:00Z",
            },
        );
        Ok(())
    })
    .expect("seed usage without a project");
    let home = fx.report(TEST_TOKEN, "&projectId=unassigned").await;
    assert_eq!(home["totals"]["totalTokens"], 300, "{home}");
    assert_eq!(texts(&home["byProject"], "key"), ["unassigned"], "{home}");
    fx.stop();
}

impl TwoProjects {
    async fn call(&self, token: &str, method: Method, path: &str, body: Option<Value>) -> Value {
        let context = format!("{token} {method} {path}");
        let (status, raw) = send_as(self.port, token, method, path, body).await;
        assert_eq!(status, StatusCode::OK, "{context}: {raw}");
        serde_json::from_str(&raw).expect("parse answer")
    }

    async fn save_on_the_web(&self, budgets: Value) -> Value {
        let settings = json!({
            "budgets": budgets,
            "prices": [{
                "provider": "codex",
                "model": "gpt-5.4",
                "inputPerMTok": 1,
                "outputPerMTok": 1,
                "cacheReadPerMTok": 0,
                "cacheWritePerMTok": 0,
                "asOf": "2026-12-10"
            }],
            "timezone": "Asia/Seoul"
        });
        self.call(
            TEST_TOKEN,
            Method::PUT,
            "/api/usage/settings",
            Some(settings),
        )
        .await
    }

    async fn save_on_android(&self, token: &str, limit: f64) -> Value {
        let shown = self
            .call(token, Method::GET, "/api/usage/settings", None)
            .await;
        let mut budgets = shown["settings"]["budgets"]
            .as_array()
            .expect("budgets")
            .clone();
        budgets.retain(|row| row["id"] != "mobile-daily-alert");
        budgets.push(budget("mobile-daily-alert", Value::Null, limit));
        self.call(
            token,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "usage": { "budgets": budgets } })),
        )
        .await
    }

    async fn limits(&self) -> Vec<(String, f64)> {
        let report = self
            .call(TEST_TOKEN, Method::GET, "/api/usage/budgets", None)
            .await;
        let mut limits: Vec<(String, f64)> = report["budgets"]
            .as_array()
            .expect("budgets")
            .iter()
            .map(|row| {
                let budget = &row["budget"];
                (
                    budget["id"].as_str().expect("id").to_string(),
                    budget["limitUsd"].as_f64().expect("limitUsd"),
                )
            })
            .collect();
        limits.sort_by(|a, b| a.0.cmp(&b.0));
        limits
    }
}

fn budget(id: &str, project: Value, limit: f64) -> Value {
    json!({
        "id": id,
        "projectId": project,
        "period": "daily",
        "limitUsd": limit,
        "warnAtPercent": 80,
        "enabled": true
    })
}

#[tokio::test]
async fn the_budgets_saved_last_win_whether_the_web_or_android_saved_them() {
    let fx = TwoProjects::start("last-save", "pub-alpha").await;
    let alert = |limit: f64| ("mobile-daily-alert".to_string(), limit);
    let web = |limit: f64| ("web".to_string(), limit);

    fx.save_on_android(TEST_TOKEN, 10.0).await;
    assert_eq!(fx.limits().await, [alert(10.0)]);

    fx.save_on_the_web(json!([
        budget("mobile-daily-alert", Value::Null, 10.0),
        budget("web", Value::Null, 20.0)
    ]))
    .await;
    fx.save_on_android(TEST_TOKEN, 50.0).await;
    assert_eq!(fx.limits().await, [alert(50.0), web(20.0)]);
    let kept = fx
        .call(TEST_TOKEN, Method::GET, "/api/usage/settings", None)
        .await;
    assert_eq!(kept["settings"]["timezone"], "Asia/Seoul", "{kept}");
    assert_eq!(kept["settings"]["prices"][0]["inputPerMTok"], 1, "{kept}");

    fx.save_on_the_web(json!([budget("mobile-daily-alert", Value::Null, 30.0)]))
        .await;
    assert_eq!(fx.limits().await, [alert(30.0)]);

    let emptied = fx.save_on_the_web(json!([])).await;
    assert_eq!(emptied["settings"]["budgets"], json!([]), "{emptied}");
    assert!(fx.limits().await.is_empty());

    fx.save_on_android(TEST_TOKEN, 5.0).await;
    assert_eq!(fx.limits().await, [alert(5.0)]);
    fx.stop();
}

#[tokio::test]
async fn a_limited_phone_saving_its_alert_keeps_the_budgets_of_other_projects() {
    let fx = TwoProjects::start("limited-alert", "pub-alpha").await;
    for (token, own) in PHONES {
        for other in ["pub-bravo", "stored-bravo"] {
            fx.save_on_the_web(json!([budget("other", json!(other), 6.0)]))
                .await;
            let alert = budget("mobile-daily-alert", Value::Null, 7.0);
            let change = json!({ "usage": { "budgets": [alert] } });
            let (status, raw) =
                send_as(fx.port, token, Method::PATCH, "/api/settings", Some(change)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {raw}");
            assert!(raw.contains("project_forbidden"), "{token}: {raw}");
            assert!(!raw.contains(other), "{token}: {raw}");
            assert_eq!(
                fx.limits().await,
                [("other".to_string(), 6.0)],
                "{token} {other}"
            );
            let mine = budget("mine", json!(own), 3.0);
            let change = json!({ "usage": { "budgets": [mine] } });
            let answer = fx
                .call(token, Method::PATCH, "/api/settings", Some(change))
                .await;
            assert!(!answer.to_string().contains(other), "{token}: {answer}");
            let limits = fx.limits().await;
            assert_eq!(limits.len(), 2, "{token} {other}: {limits:?}");
            assert_eq!(limits[0].1, 3.0, "{token} {other}: {limits:?}");
            assert_eq!(limits[1], ("other".to_string(), 6.0), "{token} {other}");
        }
    }
    fx.stop();
}

#[tokio::test]
async fn a_limited_phone_that_sends_no_budgets_or_a_foreign_one_changes_none() {
    let fx = TwoProjects::start("limited-other-field", "pub-alpha").await;
    let alert = || ("mobile-daily-alert".to_string(), 10.0);
    let hidden = || ("other".to_string(), 6.0);
    let path = "/api/usage/settings";
    for (token, _) in PHONES {
        fx.save_on_the_web(json!([])).await;
        fx.save_on_android(TEST_TOKEN, 10.0).await;
        for body in [
            json!({ "timezone": "UTC" }),
            json!({ "timezone": "UTC", "budgets": null }),
        ] {
            let saved = fx.call(token, Method::PUT, path, Some(body.clone())).await;
            assert_eq!(saved["settings"]["timezone"], "UTC", "{token}: {saved}");
            assert_eq!(fx.limits().await, [alert()], "{token} {body}");
        }

        fx.save_on_the_web(json!([
            budget("mobile-daily-alert", Value::Null, 10.0),
            budget("other", json!("pub-bravo"), 6.0)
        ]))
        .await;
        let body = json!({ "timezone": "UTC" });
        let saved = fx.call(token, Method::PUT, path, Some(body)).await;
        assert!(!saved.to_string().contains("bravo"), "{token}: {saved}");
        assert_eq!(fx.limits().await, [alert(), hidden()], "{token}");

        for project in ["pub-bravo", "stored-bravo"] {
            let foreign = json!({ "budgets": [budget("new", json!(project), 1.0)] });
            for (method, path, body) in [
                (Method::PUT, path, foreign.clone()),
                (Method::PATCH, "/api/settings", json!({ "usage": foreign })),
            ] {
                let context = format!("{token} {method} {path} {project}");
                let (status, raw) = send_as(fx.port, token, method, path, Some(body)).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{context}: {raw}");
                assert_eq!(fx.limits().await, [alert(), hidden()], "{context}");
            }
        }
    }
    fx.stop();
}
