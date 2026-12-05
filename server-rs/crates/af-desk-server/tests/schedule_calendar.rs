#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::now_millis;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::schedule::{
    RoutineSchedulerState, collect_due_routine_slots, run_scheduler_tick_sync,
};
use af_desk_server::server::{RunningServer, spawn_server};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-sched-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[cfg(unix)]
fn write_fake_cli(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, script).expect("write fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
}

async fn spawn_test_server(root: &Path, fake_cli: Option<PathBuf>) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        instance_id: "inst-sched".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        version: "0.1.0-test".to_string(),
    };
    let server = spawn_server(cfg, None).await.expect("spawn server");
    server.set_test_provider_bin(fake_cli);
    server
}

async fn wait_for_run_terminal_state(
    port: u16,
    bot_id: &str,
    run_id: &str,
    expected_state: &str,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (st, runs_resp) = send_request(
            port,
            "GET",
            &format!("/api/bots/{bot_id}/runs"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        if let Some(run) = runs_resp["runs"]
            .as_array()
            .and_then(|arr| arr.iter().find(|r| r["runId"] == run_id))
            && run["state"] == expected_state
        {
            return run.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for run {run_id} to reach {expected_state}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

async fn send_request(
    port: u16,
    method: &str,
    path: &str,
    auth: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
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
    if let Some(tok) = auth {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let body_bytes = match json_body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("encode body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn schedule_calendar_http_merges_historical_runs_projected_occurrences_and_sorted_upcoming() {
    let root = temp_dir("http");
    let fake_cli = root.join("slow-calendar-cli.sh");
    #[cfg(unix)]
    write_fake_cli(
        &fake_cli,
        "#!/bin/sh\n/bin/sleep 0.5\nprintf '%s\\n' '{\"thread_id\":\"cal-th\",\"last_agent_message\":\"calendar ok\"}'\n",
    );
    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();

    let (unauth_status, _) = send_request(port, "GET", "/api/schedules/calendar", None, None).await;
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);

    let (st, bot_resp) = send_request(
        port,
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "displayName": "리서치 봇",
            "role": "research",
            "avatarSeed": "preset:2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, archived_bot_resp) = send_request(
        port,
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "displayName": "보관된 봇",
            "role": "ops"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let archived_bot_id = archived_bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| archived_bot_resp["botId"].as_str())
        .expect("archived botId")
        .to_string();

    let (st, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{archived_bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "hidden-rt",
            "title": "보관 루틴",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "paused": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{archived_bot_id}"),
        Some(TEST_TOKEN),
        Some(&json!({ "state": "archived" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, rt1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "daily-brief",
            "title": "아침 브리핑",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "paused": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let daily_rid = rt1["routineId"]
        .as_str()
        .expect("daily routineId")
        .to_string();

    let (st, rt2) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "paused-weekly",
            "title": "주간 보고",
            "scheduleMode": "weekly",
            "daysOfWeek": ["mon", "thu"],
            "timeOfDay": "15:00",
            "timezone": "Asia/Seoul",
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let paused_rid = rt2["routineId"]
        .as_str()
        .expect("paused routineId")
        .to_string();

    let (st, run_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{daily_rid}/run"),
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run_id = run_resp["runId"].as_str().expect("runId").to_string();
    assert_eq!(run_resp["routineId"], daily_rid);

    let now = now_millis();
    let start_ms = now - 86_400_000;
    let end_ms = now + 7 * 86_400_000;
    let path = format!(
        "/api/schedules/calendar?startMs={start_ms}&endMs={end_ms}&tzOffsetMinutes=540&upcomingLimit=6"
    );
    let (st, cal) = send_request(port, "GET", &path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cal["timezone"], "Asia/Seoul");
    assert_eq!(cal["startMs"], start_ms);
    assert_eq!(cal["endMs"], end_ms);

    let routines = cal["routines"].as_array().expect("routines array");
    assert_eq!(routines.len(), 2);
    assert!(!routines.iter().any(|r| r["botId"] == archived_bot_id));
    let daily_item = routines
        .iter()
        .find(|r| r["routineId"] == daily_rid)
        .expect("daily routine");
    assert_eq!(daily_item["botName"], "리서치 봇");
    assert_eq!(daily_item["botAvatarKey"], "preset:2");
    assert_eq!(daily_item["title"], "아침 브리핑");
    assert_eq!(daily_item["scheduleMode"], "daily");
    assert_eq!(daily_item["scheduleSummary"], "매일 09:00");
    assert_eq!(daily_item["paused"], false);
    assert!(daily_item["nextRunAtMs"].as_i64().is_some_and(|t| t > now));

    let paused_item = routines
        .iter()
        .find(|r| r["routineId"] == paused_rid)
        .expect("paused routine");
    assert_eq!(paused_item["paused"], true);
    assert!(paused_item["nextRunAtMs"].is_null());

    let occurrences = cal["occurrences"].as_array().expect("occurrences array");
    assert!(
        occurrences.iter().any(|o| o["runId"] == run_id
            && o["status"] == "running"
            && o["title"] == "아침 브리핑")
    );
    assert!(
        occurrences.iter().any(|o| o["routineId"] == daily_rid
            && o["status"] == "upcoming"
            && o["runId"].is_null())
    );
    assert!(
        occurrences.iter().any(|o| o["routineId"] == paused_rid
            && o["status"] == "paused"
            && o["runId"].is_null())
    );
    let mut prev_ts = i64::MIN;
    for occ in occurrences {
        let ts = occ["scheduledAtMs"].as_i64().expect("scheduledAtMs");
        assert!(ts >= prev_ts, "occurrences must be sorted ascending");
        prev_ts = ts;
    }

    let upcoming = cal["upcoming"].as_array().expect("upcoming array");
    assert!(!upcoming.is_empty());
    assert!(upcoming.len() <= 6);
    assert_eq!(upcoming[0]["status"], "running");
    assert_eq!(upcoming[0]["routineId"], daily_rid);
    assert!(upcoming.iter().skip(1).all(|u| u["status"] == "upcoming"));
    assert!(!upcoming.iter().any(|u| u["routineId"] == paused_rid));

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn scheduler_tick_enforces_estop_paused_and_overlap_guard() {
    let root = temp_dir("tick");
    let db_path = root.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");

    let bot = db
        .create_bot(&json!({
            "displayName": "스케줄 봇",
            "role": "ops"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    let active_rt = db
        .create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "every-15m",
                "title": "15분 점검",
                "scheduleMode": "interval",
                "intervalMinutes": 15,
                "timezone": "UTC",
                "paused": false
            }),
        )
        .expect("create active routine");
    let active_rid = active_rt["routineId"]
        .as_str()
        .expect("active rid")
        .to_string();

    db.create_bot_routine(
        &bot_id,
        &json!({
            "routineId": "paused-15m",
            "title": "정지된 점검",
            "scheduleMode": "interval",
            "intervalMinutes": 15,
            "timezone": "UTC",
            "paused": true
        }),
    )
    .expect("create paused routine");

    let t0 = 1_764_000_000_000i64;
    let mut state = RoutineSchedulerState::new(t0 - 10_000);

    db.set_estop(true).expect("enable estop");
    let estop_started = run_scheduler_tick_sync(&db, &mut state, t0 + 5_000).expect("estop tick");
    assert_eq!(estop_started, 0);
    assert!(
        db.list_all_bot_routine_runs(0, i64::MAX, 50)
            .expect("runs")
            .is_empty()
    );

    db.set_estop(false).expect("disable estop");
    let t1 = t0 + 900_000;
    let first_started = run_scheduler_tick_sync(&db, &mut state, t1 + 5_000).expect("first tick");
    assert_eq!(first_started, 1);

    let runs_after_first = db.list_all_bot_routine_runs(0, i64::MAX, 50).expect("runs");
    assert_eq!(runs_after_first.len(), 1);
    assert_eq!(runs_after_first[0]["routineId"], active_rid);

    let t2 = t1 + 900_000;
    let overlap_started =
        run_scheduler_tick_sync(&db, &mut state, t2 + 5_000).expect("overlap tick");
    assert_eq!(overlap_started, 0);

    db.set_estop(true).expect("estop terminates active run");
    db.set_estop(false).expect("release estop");

    let t3 = t2 + 900_000;
    let after_cancel_started =
        run_scheduler_tick_sync(&db, &mut state, t3 + 5_000).expect("post-cancel tick");
    assert_eq!(after_cancel_started, 1);
    let runs_after_second = db.list_all_bot_routine_runs(0, i64::MAX, 50).expect("runs");
    assert_eq!(runs_after_second.len(), 2);

    db.set_estop(true).expect("estop terminates second run");
    db.set_estop(false).expect("release estop again");
    let t_after_long_sleep = t3 + 4 * 3_600_000;
    let after_sleep_started =
        run_scheduler_tick_sync(&db, &mut state, t_after_long_sleep + 5_000).expect("after sleep");
    assert_eq!(after_sleep_started, 1);
    let runs_after_sleep = db.list_all_bot_routine_runs(0, i64::MAX, 50).expect("runs");
    assert_eq!(runs_after_sleep.len(), 3);

    let mut due_state = RoutineSchedulerState::new(t_after_long_sleep + 5_000);
    let t_next = t_after_long_sleep + 900_000;
    let due = collect_due_routine_slots(&db, &mut due_state, t_next + 5_000).expect("collect due");
    assert!(due.is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn routine_run_now_executes_fake_cli_completes_run_records_chat_and_allows_rerun() {
    let root = temp_dir("e2e-run-now");
    let cli_log = root.join("cli-invocations.log");
    let fake_cli = root.join("fake-routine-cli.sh");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             printf '%s\\n' \"$*\" >> \"{}\"\n\
             printf '%s\\n' '{{\"thread_id\":\"rt-e2e\",\"last_agent_message\":\"Routine execution finished cleanly\"}}'\n",
            cli_log.display()
        ),
    );
    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();

    let (st, bot_resp) = send_request(
        port,
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "displayName": "E2E 스케줄 봇",
            "role": "ops",
            "agentHarness": "codex"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, rt_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "nightly-check",
            "title": "야간 점검",
            "scheduleMode": "daily",
            "timeOfDay": "23:00",
            "timezone": "Asia/Seoul",
            "paused": false,
            "promptMd": "Verify nightly metrics and report anomalies"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let routine_id = rt_resp["routineId"]
        .as_str()
        .expect("routineId")
        .to_string();

    let now = now_millis();
    let cal_path = format!(
        "/api/schedules/calendar?startMs={}&endMs={}&tzOffsetMinutes=540&upcomingLimit=10",
        now - 3_600_000,
        now + 7 * 86_400_000
    );
    let (st, cal_before) = send_request(port, "GET", &cal_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        cal_before["routines"]
            .as_array()
            .expect("routines")
            .iter()
            .any(|r| r["routineId"] == routine_id)
    );

    let (st, run1_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{routine_id}/run"),
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run1_id = run1_resp["runId"].as_str().expect("run1 id").to_string();

    let finished1 = wait_for_run_terminal_state(port, &bot_id, &run1_id, "DONE").await;
    assert!(finished1["finishedAt"].as_i64().is_some());

    let logged = fs::read_to_string(&cli_log).expect("cli log");
    assert!(
        logged.contains("Verify nightly metrics and report anomalies"),
        "expected routine promptMd passed to CLI, got: {logged}"
    );

    let (st, msgs_resp) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_id}/messages"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let messages = msgs_resp["messages"].as_array().expect("messages");
    assert!(
        messages.iter().any(|m| m["role"] == "user"
            && m["content"]
                .as_str()
                .is_some_and(|c| c.contains("Verify nightly metrics and report anomalies"))),
        "expected user prompt message in bot chat"
    );
    assert!(
        messages
            .iter()
            .any(|m| m["role"] == "assistant"
                && m["content"] == "Routine execution finished cleanly"),
        "expected assistant reply in bot chat"
    );

    let (st, cal_after) = send_request(port, "GET", &cal_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        cal_after["occurrences"]
            .as_array()
            .expect("occurrences")
            .iter()
            .any(|o| o["runId"] == run1_id && o["status"] == "completed"),
        "expected completed run in calendar occurrences"
    );
    assert!(
        !cal_after["upcoming"]
            .as_array()
            .expect("upcoming")
            .iter()
            .any(|u| u["routineId"] == routine_id && u["status"] == "running"),
        "completed run must not remain running in upcoming"
    );

    let (st, run2_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{routine_id}/run"),
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run2_id = run2_resp["runId"].as_str().expect("run2 id").to_string();
    assert_ne!(run1_id, run2_id);
    wait_for_run_terminal_state(port, &bot_id, &run2_id, "DONE").await;

    let slow_cli = root.join("slow-overlap-cli.sh");
    write_fake_cli(
        &slow_cli,
        "#!/bin/sh\n/bin/sleep 0.35\nprintf '%s\\n' '{\"thread_id\":\"rt-slow\",\"last_agent_message\":\"slow ok\"}'\n",
    );
    server.set_test_provider_bin(Some(slow_cli));

    let (st, run3_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{routine_id}/run"),
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run3_id = run3_resp["runId"].as_str().expect("run3 id").to_string();

    let (overlap_st, overlap_body) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{routine_id}/run"),
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(overlap_st, StatusCode::CONFLICT);
    assert_eq!(overlap_body["error"]["code"], "routine_run_active");

    wait_for_run_terminal_state(port, &bot_id, &run3_id, "DONE").await;

    let (del_st, del_body) = send_request(
        port,
        "DELETE",
        &format!("/api/bots/{bot_id}/routines/{routine_id}"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(del_st, StatusCode::OK);
    assert_eq!(del_body["ok"], true);

    let (st, cal_deleted) = send_request(port, "GET", &cal_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        !cal_deleted["routines"]
            .as_array()
            .expect("routines")
            .iter()
            .any(|r| r["routineId"] == routine_id)
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn routine_run_failure_and_empty_prompt_fallback_clear_active_guard() {
    let root = temp_dir("e2e-fail-fallback");
    let cli_log = root.join("fail-cli.log");
    let failing_cli = root.join("failing-cli.sh");
    write_fake_cli(
        &failing_cli,
        &format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> \"{}\"\n\
             echo 'simulated provider failure' >&2\n\
             exit 1\n",
            cli_log.display()
        ),
    );
    let server = spawn_test_server(&root, Some(failing_cli)).await;
    let port = server.port();

    let (st, bot_resp) = send_request(
        port,
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "displayName": "Fallback 봇",
            "role": "analyst",
            "agentHarness": "codex"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, rt_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "fallback-rt",
            "title": "Fallback Title",
            "description": "Fallback Description",
            "scheduleMode": "off",
            "promptMd": "   "
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let routine_id = rt_resp["routineId"]
        .as_str()
        .expect("routineId")
        .to_string();

    let (st, run1_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{routine_id}/run"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run1_id = run1_resp["runId"].as_str().expect("run1 id").to_string();

    let failed1 = wait_for_run_terminal_state(port, &bot_id, &run1_id, "FAILED").await;
    assert!(failed1["finishedAt"].as_i64().is_some());

    let logged = fs::read_to_string(&cli_log).expect("cli log");
    assert!(logged.contains("Fallback Title"));
    assert!(logged.contains("Fallback Description"));

    let now = now_millis();
    let cal_path = format!(
        "/api/schedules/calendar?startMs={}&endMs={}&tzOffsetMinutes=0&upcomingLimit=10",
        now - 3_600_000,
        now + 86_400_000
    );
    let (st, cal_after_fail) = send_request(port, "GET", &cal_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        cal_after_fail["occurrences"]
            .as_array()
            .expect("occurrences")
            .iter()
            .any(|o| o["runId"] == run1_id && o["status"] == "failed")
    );

    let passing_cli = root.join("passing-cli.sh");
    write_fake_cli(
        &passing_cli,
        "#!/bin/sh\nprintf '%s\\n' '{\"thread_id\":\"rt-recover\",\"last_agent_message\":\"Recovered run\"}'\n",
    );
    server.set_test_provider_bin(Some(passing_cli));

    let (st, run2_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{routine_id}/run"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let run2_id = run2_resp["runId"].as_str().expect("run2 id").to_string();
    wait_for_run_terminal_state(port, &bot_id, &run2_id, "DONE").await;

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
