#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::now_millis;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::schedule::{
    RoutineSchedulerState, collect_due_routine_slots, expand_routine_occurrences,
    preview_schedule_occurrences, run_scheduler_tick_sync,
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
        enable_ssh_attach: false,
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
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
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
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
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

fn read_invocation_lines(log_path: &Path) -> Vec<String> {
    if !log_path.exists() {
        return Vec::new();
    }
    fs::read_to_string(log_path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(ToString::to_string)
        .collect()
}

fn dry_run_has_code(resp: &Value, field: &str, code: &str) -> bool {
    resp["dryRun"][field]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|item| item == code))
}

async fn get_auth_ok(port: u16, path: &str) -> Value {
    let (st, body) = send_request(port, "GET", path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "GET {path} -> {st} {body}");
    body
}

async fn post_auth(port: u16, path: &str, payload: Value) -> (StatusCode, Value) {
    send_request(port, "POST", path, Some(TEST_TOKEN), Some(&payload)).await
}

async fn create_codex_bot(port: u16, name: &str) -> String {
    let (st, resp) = post_auth(
        port,
        "/api/bots",
        json!({ "displayName": name, "role": "ops", "agentHarness": "codex" }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    resp["bot"]["botId"]
        .as_str()
        .or_else(|| resp["botId"].as_str())
        .expect("botId")
        .to_string()
}

async fn create_routine_ok(port: u16, bot_id: &str, payload: Value) -> String {
    let (st, resp) = post_auth(port, &format!("/api/bots/{bot_id}/routines"), payload).await;
    assert_eq!(st, StatusCode::CREATED, "create routine -> {st} {resp}");
    resp["routineId"].as_str().expect("routineId").to_string()
}

#[cfg(unix)]
#[tokio::test]
async fn routine_dry_run_never_creates_bot_runs_mutates_state_or_invokes_provider() {
    let root = temp_dir("g12-dry-run");
    let inv_log = root.join("invocations.jsonl");
    let fake_cli = root.join("fake-codex-cli.sh");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\nset -eu\nprintf '{{\"invoked\":true,\"argc\":%d}}\\n' \"$#\" >> \"{}\"\nprintf '%s\\n' '{{\"thread_id\":\"g12-th\",\"last_agent_message\":\"live run output\"}}'\n",
            inv_log.display()
        ),
    );
    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();

    let bot_id = create_codex_bot(port, "G12 DryRun Bot").await;
    let daily_rid = create_routine_ok(
        port,
        &bot_id,
        json!({
            "routineId": "daily-brief",
            "title": "아침 브리핑",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "paused": false,
            "promptMd": "Check daily metrics without side effects"
        }),
    )
    .await;
    let paused_rid = create_routine_ok(
        port,
        &bot_id,
        json!({
            "routineId": "paused-weekly",
            "title": "주간 점검",
            "scheduleMode": "weekly",
            "daysOfWeek": ["mon", "fri"],
            "timeOfDay": "14:30",
            "timezone": "Asia/Seoul",
            "paused": true,
            "promptMd": "Run weekly paused check"
        }),
    )
    .await;

    let routines_before = get_auth_ok(port, &format!("/api/bots/{bot_id}/routines")).await;
    let now_before = now_millis();
    let daily_run_path = format!("/api/bots/{bot_id}/routines/{daily_rid}/run");
    let (dry_st, dry_resp) = post_auth(port, &daily_run_path, json!({ "dryRun": true })).await;
    tokio::time::sleep(Duration::from_millis(250)).await;

    let runs_after = get_auth_ok(port, &format!("/api/bots/{bot_id}/runs")).await;
    let runs_vec = runs_after["runs"].as_array().expect("runs");
    let invocations = read_invocation_lines(&inv_log);
    assert!(
        runs_vec.is_empty(),
        "dryRun: true must NEVER create bot_runs (status={dry_st}, runs={}, invocations={}, body={dry_resp})",
        runs_vec.len(),
        invocations.len()
    );
    assert!(invocations.is_empty(), "provider invoked: {invocations:?}");
    assert_eq!(dry_st, StatusCode::OK);
    assert_eq!(dry_resp["ok"], true);
    assert_eq!(dry_resp["botId"], bot_id);
    assert_eq!(dry_resp["routineId"], daily_rid);
    assert!(dry_resp.get("runId").is_none());
    assert_eq!(dry_resp["routineRemainedPaused"], false);
    assert_eq!(dry_resp["externalWritesAttempted"], 0);
    assert_eq!(dry_resp["state"], "DONE");
    assert!(
        dry_resp["summary"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
    );
    let d = &dry_resp["dryRun"];
    assert!(d["result"].as_str().is_some_and(|s| !s.trim().is_empty()));
    assert_eq!(d["valid"], true);
    assert_eq!(d["wouldExecute"], true);
    assert_eq!(d["sideEffects"], false);
    assert_eq!(d["botRunCreated"], false);
    assert_eq!(d["providerInvoked"], false);
    assert_eq!(d["estopActive"], false);
    assert_eq!(d["paused"], false);
    assert_eq!(d["activeRunExists"], false);
    assert_eq!(d["scheduleMode"], "daily");
    assert_eq!(d["scheduleSummary"], "매일 09:00");
    assert_eq!(d["timezone"], "Asia/Seoul");
    assert_eq!(d["cron"], "0 9 * * *");
    let next_slot = d["nextRunAtMs"].as_i64().expect("nextRunAtMs");
    assert!(next_slot > now_before);
    assert_eq!(d["nextScheduledSlotMs"], next_slot);
    assert!(
        d["promptPreview"]
            .as_str()
            .is_some_and(|s| s.contains("Check daily metrics without side effects"))
    );
    assert!(d["warnings"].as_array().expect("warnings").is_empty());
    assert!(d["errors"].as_array().expect("errors").is_empty());

    let msgs = get_auth_ok(port, &format!("/api/bots/{bot_id}/messages")).await;
    assert!(msgs["messages"].as_array().expect("messages").is_empty());
    assert_eq!(
        routines_before,
        get_auth_ok(port, &format!("/api/bots/{bot_id}/routines")).await
    );

    let (paused_st, paused_dry) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/routines/{paused_rid}/run"),
        json!({ "dryRun": true, "prompt": "Preview override prompt" }),
    )
    .await;
    assert_eq!(paused_st, StatusCode::OK);
    assert_eq!(paused_dry["ok"], true);
    assert_eq!(paused_dry["routineRemainedPaused"], true);
    assert_eq!(paused_dry["externalWritesAttempted"], 0);
    assert_eq!(paused_dry["state"], "NEEDS_YOU");
    assert_eq!(paused_dry["dryRun"]["valid"], true);
    assert_eq!(paused_dry["dryRun"]["paused"], true);
    assert_eq!(paused_dry["dryRun"]["wouldExecute"], false);
    assert!(paused_dry["dryRun"]["nextRunAtMs"].is_null());
    assert!(
        paused_dry["dryRun"]["nextScheduledSlotMs"]
            .as_i64()
            .is_some()
    );
    assert!(
        paused_dry["dryRun"]["promptPreview"]
            .as_str()
            .is_some_and(|s| s.contains("Preview override prompt"))
    );
    assert!(dry_run_has_code(&paused_dry, "warnings", "routine_paused"));

    assert_eq!(
        post_auth(port, "/api/bots/estop", json!({ "enabled": true }))
            .await
            .0,
        StatusCode::OK
    );
    let (estop_st, estop_dry) = post_auth(port, &daily_run_path, json!({ "dryRun": true })).await;
    assert_eq!(estop_st, StatusCode::OK);
    assert_eq!(estop_dry["ok"], true);
    assert_eq!(estop_dry["state"], "ESTOPPED");
    assert_eq!(estop_dry["externalWritesAttempted"], 0);
    assert_eq!(estop_dry["dryRun"]["estopActive"], true);
    assert_eq!(estop_dry["dryRun"]["wouldExecute"], false);
    assert!(dry_run_has_code(&estop_dry, "warnings", "estop_active"));
    assert_eq!(
        post_auth(port, "/api/bots/estop", json!({ "enabled": false }))
            .await
            .0,
        StatusCode::OK
    );

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        get_auth_ok(port, &format!("/api/bots/{bot_id}/runs")).await["runs"]
            .as_array()
            .expect("runs")
            .is_empty()
    );
    assert!(read_invocation_lines(&inv_log).is_empty());

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn routine_dry_run_validates_ownership_policies_invalid_types_and_preserves_live_run() {
    let root = temp_dir("g12-val-live");
    let inv_log = root.join("invocations.jsonl");
    let fake_cli = root.join("fake-codex-live.sh");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\nset -eu\nprintf '{{\"invoked\":true,\"argc\":%d}}\\n' \"$#\" >> \"{}\"\nprintf '%s\\n' '{{\"thread_id\":\"g12-live\",\"last_agent_message\":\"live ok\"}}'\n",
            inv_log.display()
        ),
    );
    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();

    let bot_a = create_codex_bot(port, "Bot A").await;
    let bot_b = create_codex_bot(port, "Bot B").await;
    let valid_rid = create_routine_ok(
        port,
        &bot_a,
        json!({
            "routineId": "valid-rt",
            "title": "정상 루틴",
            "scheduleMode": "daily",
            "timeOfDay": "23:30",
            "timezone": "Asia/Seoul",
            "quietHours": { "start": "22:00", "end": "07:00" },
            "paused": false,
            "promptMd": "Execute valid live prompt"
        }),
    )
    .await;
    let broken_rid = create_routine_ok(
        port,
        &bot_a,
        json!({
            "routineId": "broken-rt",
            "title": "잘못된 크론 루틴",
            "scheduleMode": "custom",
            "cron": "not a valid cron",
            "missedPolicy": "bogus_missed",
            "overlapPolicy": "bogus_overlap",
            "paused": false
        }),
    )
    .await;

    let (st, body) = post_auth(
        port,
        "/api/bots/does-not-exist/routines/valid-rt/run",
        json!({ "dryRun": true }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "bot_not_found");

    let (st, body) = post_auth(
        port,
        &format!("/api/bots/{bot_a}/routines/no-such-routine/run"),
        json!({ "dryRun": true }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "routine_not_found");

    let (st, body) = post_auth(
        port,
        &format!("/api/bots/{bot_b}/routines/{valid_rid}/run"),
        json!({ "dryRun": true }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "routine_not_found");

    let run_path = format!("/api/bots/{bot_a}/routines/{valid_rid}/run");
    for bad in [
        json!({ "dryRun": "true" }),
        json!({ "dryRun": 1 }),
        json!({ "dryRun": null }),
        json!({ "dryRun": [] }),
        json!({ "dryRun": {} }),
        json!({ "dry_run": "yes" }),
        json!({ "dryRun": true, "dry_run": false }),
    ] {
        let (st, err_body) = post_auth(port, &run_path, bad.clone()).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "payload={bad} body={err_body}");
        assert_eq!(err_body["error"]["code"], "invalid_dry_run");
    }

    let (st, non_obj) = post_auth(port, &run_path, json!(["not-an-object"])).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(non_obj["error"]["code"], "invalid_routine_run");

    let (st, quiet_dry) = post_auth(port, &run_path, json!({ "dryRun": true })).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(quiet_dry["dryRun"]["valid"], true);
    assert!(dry_run_has_code(
        &quiet_dry,
        "warnings",
        "next_slot_in_quiet_hours"
    ));

    let (st, broken_dry) = post_auth(
        port,
        &format!("/api/bots/{bot_a}/routines/{broken_rid}/run"),
        json!({ "dryRun": true }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(broken_dry["ok"], false);
    assert_eq!(broken_dry["state"], "FAILED");
    assert_eq!(broken_dry["externalWritesAttempted"], 0);
    assert_eq!(broken_dry["dryRun"]["valid"], false);
    assert_eq!(broken_dry["dryRun"]["wouldExecute"], false);
    assert!(broken_dry["dryRun"]["nextRunAtMs"].is_null());
    assert!(dry_run_has_code(&broken_dry, "errors", "invalid_cron"));
    assert!(dry_run_has_code(
        &broken_dry,
        "errors",
        "invalid_missed_policy"
    ));
    assert!(dry_run_has_code(
        &broken_dry,
        "errors",
        "invalid_overlap_policy"
    ));

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        get_auth_ok(port, &format!("/api/bots/{bot_a}/runs")).await["runs"]
            .as_array()
            .expect("runs")
            .is_empty()
    );
    assert!(read_invocation_lines(&inv_log).is_empty());

    let (st, run_false) = post_auth(port, &run_path, json!({ "dryRun": false })).await;
    assert_eq!(st, StatusCode::CREATED);
    wait_for_run_terminal_state(port, &bot_a, run_false["runId"].as_str().unwrap(), "DONE").await;
    assert_eq!(read_invocation_lines(&inv_log).len(), 1);

    let (st, run_omitted) = post_auth(port, &run_path, json!({})).await;
    assert_eq!(st, StatusCode::CREATED);
    wait_for_run_terminal_state(port, &bot_a, run_omitted["runId"].as_str().unwrap(), "DONE").await;
    assert_eq!(read_invocation_lines(&inv_log).len(), 2);

    let (st, run_empty) = send_request(port, "POST", &run_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::CREATED);
    wait_for_run_terminal_state(port, &bot_a, run_empty["runId"].as_str().unwrap(), "DONE").await;
    assert_eq!(read_invocation_lines(&inv_log).len(), 3);

    let slow_cli = root.join("slow-codex-live.sh");
    write_fake_cli(
        &slow_cli,
        &format!(
            "#!/bin/sh\nset -eu\n/bin/sleep 0.4\nprintf '{{\"invoked\":true,\"slow\":true}}\\n' >> \"{}\"\nprintf '%s\\n' '{{\"thread_id\":\"g12-slow\",\"last_agent_message\":\"slow ok\"}}'\n",
            inv_log.display()
        ),
    );
    server.set_test_provider_bin(Some(slow_cli));

    let (st, run_slow) = post_auth(port, &run_path, json!({ "dryRun": false })).await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, active_dry) = post_auth(port, &run_path, json!({ "dryRun": true })).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(active_dry["dryRun"]["activeRunExists"], true);
    assert_eq!(active_dry["dryRun"]["wouldExecute"], false);
    assert!(dry_run_has_code(
        &active_dry,
        "warnings",
        "routine_run_active"
    ));
    wait_for_run_terminal_state(port, &bot_a, run_slow["runId"].as_str().unwrap(), "DONE").await;
    assert_eq!(read_invocation_lines(&inv_log).len(), 4);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn routine_power_gate_defers_queued_and_post_prepare_without_chat_failure() {
    use std::sync::Arc;

    use af_desk_server::power_gate::{
        BeforeDeliveryGate, FakePowerStateProvider, PowerStateProvider,
    };

    let root = temp_dir("power-gate-e2e");
    let inv_log = root.join("invocations.jsonl");
    let started_flag = root.join("hold-started.flag");
    let release_flag = root.join("hold-release.flag");
    let fake_cli = root.join("fake-codex-pg.sh");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             last=\"\"\n\
             for arg in \"$@\"; do last=\"$arg\"; done\n\
             case \"$last\" in\n\
               *\"AFTER_DEFER\"*)\n\
                 printf 'call:FOLLOW_UP\\n' >> \"{}\"\n\
                 printf '%s\\n' '{{\"thread_id\":\"pg-ok\",\"last_agent_message\":\"follow up ok\"}}'\n\
                 ;;\n\
               *\"PG_ROUTINE_PROMPT\"*|*\"EPOCH_DEFER_PROMPT\"*)\n\
                 printf 'call:DEFERRED_UNEXPECTED\\n' >> \"{}\"\n\
                 printf '%s\\n' '{{\"thread_id\":\"pg-bad\",\"last_agent_message\":\"unexpected\"}}'\n\
                 ;;\n\
               *\"HOLD_CHAT\"*)\n\
                 printf 'call:HOLD_CHAT\\n' >> \"{}\"\n\
                 touch \"{}\"\n\
                 while [ ! -f \"{}\" ]; do /bin/sleep 0.01; done\n\
                 printf '%s\\n' '{{\"thread_id\":\"pg-hold\",\"last_agent_message\":\"hold done\"}}'\n\
                 ;;\n\
             esac\n",
            inv_log.display(),
            inv_log.display(),
            inv_log.display(),
            started_flag.display(),
            release_flag.display(),
        ),
    );
    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();

    let fake = FakePowerStateProvider::new(true, true, 1);
    server.set_test_power_provider(Some(Arc::clone(&fake) as Arc<dyn PowerStateProvider>));

    let bot_id = create_codex_bot(port, "Power Gate HTTP Bot").await;
    let routine_id = create_routine_ok(
        port,
        &bot_id,
        json!({
            "routineId": "pg-every-15m",
            "title": "PG Interval Routine",
            "scheduleMode": "interval",
            "intervalMinutes": 15,
            "timezone": "UTC",
            "paused": false,
            "promptMd": "PG_ROUTINE_PROMPT"
        }),
    )
    .await;

    let t0 = 1_764_000_000_000i64;
    let mut sched_state = RoutineSchedulerState::new(t0 - 10_000);
    server
        .run_test_routine_scheduler_tick(&mut sched_state, t0 + 905_000)
        .await;
    assert!(
        get_auth_ok(port, &format!("/api/bots/{bot_id}/runs")).await["runs"]
            .as_array()
            .expect("runs")
            .is_empty()
    );
    assert_eq!(fake.stats().total_holds_acquired, 0);

    fake.set_dark_wake(false);
    let (chat_st, _) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/messages"),
        json!({ "content": "HOLD_CHAT" }),
    )
    .await;
    assert_eq!(chat_st, StatusCode::CREATED);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !started_flag.exists() {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    server
        .run_test_routine_scheduler_tick(&mut sched_state, t0 + 905_000)
        .await;
    let runs_mid = get_auth_ok(port, &format!("/api/bots/{bot_id}/runs")).await["runs"]
        .as_array()
        .expect("runs mid")
        .clone();
    assert_eq!(runs_mid.len(), 1);
    let queued_run_id = runs_mid[0]["runId"].as_str().expect("runId").to_string();

    tokio::time::sleep(Duration::from_millis(50)).await;
    fake.set_dark_wake(true);
    fs::write(&release_flag, b"go").expect("release chat");

    wait_for_run_terminal_state(port, &bot_id, &queued_run_id, "CANCELLED").await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let msgs = get_auth_ok(port, &format!("/api/bots/{bot_id}/messages")).await["messages"]
            .as_array()
            .expect("messages")
            .clone();
        if msgs.len() == 2 && msgs[1]["phase"] == "done" {
            assert_eq!(msgs[0]["content"], "HOLD_CHAT");
            assert_eq!(msgs[1]["content"], "hold done");
            assert!(
                !msgs.iter().any(|m| {
                    m["phase"] == "failed"
                        || m["phase"] == "pending"
                        || m["content"].as_str().is_some_and(|c| {
                            c.contains("실행 실패") || c.contains("PG_ROUTINE_PROMPT")
                        })
                }),
                "HTTP chat readback must contain zero deferred failures or pending rows: {msgs:?}"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for retracted queued run and done HOLD_CHAT: {msgs:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(fake.stats().active_holds, 0);
    assert_eq!(read_invocation_lines(&inv_log).len(), 1);

    fake.set_dark_wake(false);
    let epoch_lease = server
        .power_gate()
        .power()
        .begin_run("post-prepare-epoch")
        .expect("begin run");
    fake.bump_epoch();
    let epoch_run = server
        .dispatch_test_gated_routine_run(
            &bot_id,
            &routine_id,
            Some("EPOCH_DEFER_PROMPT".to_string()),
            BeforeDeliveryGate::new(Arc::clone(server.power_gate()), epoch_lease),
        )
        .await
        .expect("dispatch gated");
    let epoch_run_id = epoch_run["runId"].as_str().expect("runId").to_string();
    wait_for_run_terminal_state(port, &bot_id, &epoch_run_id, "CANCELLED").await;
    assert_eq!(fake.stats().active_holds, 0);
    assert_eq!(read_invocation_lines(&inv_log).len(), 1);

    let db = DeskDb::open(&root.join("data/agentflow.db"), None).expect("open db");
    let run_events = db
        .list_bot_run_events_after(&bot_id, 0)
        .expect("run events");
    assert!(
        run_events.iter().any(|ev| ev["type"] == "bot.run.cancelled"
            && ev["runId"] == queued_run_id
            && ev["payload"]["error"]
                .as_str()
                .is_some_and(|s| s.contains("power_gate_deferred:dark_wake"))),
        "{run_events:?}"
    );
    assert!(
        run_events.iter().any(|ev| ev["type"] == "bot.run.cancelled"
            && ev["runId"] == epoch_run_id
            && ev["payload"]["error"]
                .as_str()
                .is_some_and(|s| s.contains("power_gate_deferred:power_epoch_changed"))),
        "{run_events:?}"
    );
    let hub_events = db.list_events_after(0, 500).expect("hub events");
    assert!(
        hub_events
            .iter()
            .any(|ev| ev.event_type == "bot.chat.message"
                && ev.payload["botId"] == bot_id
                && ev.payload["phase"] == "pending"
                && ev.payload["isFinal"] == true
                && ev.payload["toolEvents"]
                    .as_array()
                    .is_some_and(Vec::is_empty)),
        "{hub_events:?}"
    );
    drop(db);

    let (follow_st, _) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/messages"),
        json!({ "content": "AFTER_DEFER" }),
    )
    .await;
    assert_eq!(follow_st, StatusCode::CREATED);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let msgs = get_auth_ok(port, &format!("/api/bots/{bot_id}/messages")).await["messages"]
            .as_array()
            .expect("messages")
            .clone();
        if msgs.len() == 4 && msgs[3]["phase"] == "done" {
            assert_eq!(msgs[3]["content"], "follow up ok");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for follow-up chat turn after deferral: {msgs:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(read_invocation_lines(&inv_log).len(), 2);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn routine_policies_e2e_enforces_overlap_quiet_first_chat_and_workflow() {
    let root = temp_dir("g27-policies-e2e");
    let inv_log = root.join("invocations.jsonl");
    let fake_cli = root.join("fake-codex-g27.sh");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             last=\"\"\n\
             for arg in \"$@\"; do last=\"$arg\"; done\n\
             case \"$last\" in\n\
               *\"SLOW_QUEUE_PROMPT\"*|*\"SLOW_ALLOW_PROMPT\"*)\n\
                 /bin/sleep 0.35\n\
                 ;;\n\
             esac\n\
             printf 'call:argc=%d:arg1=%s\\n' \"$#\" \"${{1:-}}\" >> \"{}\"\n\
             printf '%s\\n' '{{\"thread_id\":\"g27-e2e\",\"last_agent_message\":\"g27 ok\"}}'\n",
            inv_log.display()
        ),
    );
    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();

    let bot_id = create_codex_bot(port, "G27 Policy E2E Bot").await;

    let queue_rid = create_routine_ok(
        port,
        &bot_id,
        json!({
            "routineId": "rt-queue-wf",
            "title": "Queue + Workflow",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "overlapPolicy": "queue",
            "workflowId": "wf-e2e-queue",
            "deepDrill": false,
            "paused": false,
            "promptMd": "SLOW_QUEUE_PROMPT"
        }),
    )
    .await;

    let (st1, r1) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/routines/{queue_rid}/run"),
        json!({}),
    )
    .await;
    assert_eq!(st1, StatusCode::CREATED);
    assert_eq!(r1["state"], "RUNNING");
    assert_eq!(r1["workflowId"], "wf-e2e-queue");
    let wf_run1 = r1["workflowRunId"]
        .as_str()
        .expect("workflowRunId")
        .to_string();

    let (st2, r2) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/routines/{queue_rid}/run"),
        json!({}),
    )
    .await;
    assert_eq!(st2, StatusCode::CREATED);
    assert_eq!(r2["state"], "QUEUED");
    let r2_id = r2["runId"].as_str().expect("r2 runId").to_string();
    let wf_run2 = r2["workflowRunId"]
        .as_str()
        .expect("r2 workflowRunId")
        .to_string();

    wait_for_run_terminal_state(port, &bot_id, r1["runId"].as_str().expect("r1"), "DONE").await;
    wait_for_run_terminal_state(port, &bot_id, &r2_id, "DONE").await;
    let q_lines = read_invocation_lines(&inv_log);
    assert_eq!(
        q_lines.len(),
        2,
        "unexpected queue invocations: {q_lines:?}"
    );

    let wf_body = get_auth_ok(port, &format!("/api/bots/workflows?botId={bot_id}")).await;
    let wf_runs = wf_body["workflows"].as_array().expect("workflows");
    assert_eq!(
        wf_runs
            .iter()
            .find(|w| w["workflowRunId"] == wf_run1)
            .and_then(|w| w["status"].as_str()),
        Some("SUCCEEDED")
    );
    assert_eq!(
        wf_runs
            .iter()
            .find(|w| w["workflowRunId"] == wf_run2)
            .and_then(|w| w["status"].as_str()),
        Some("SUCCEEDED")
    );

    let allow_rid = create_routine_ok(
        port,
        &bot_id,
        json!({
            "routineId": "rt-allow-concurrent",
            "title": "Run Anyway",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "overlapPolicy": "run_anyway",
            "deepDrill": false,
            "paused": false,
            "promptMd": "SLOW_ALLOW_PROMPT"
        }),
    )
    .await;
    let (sa1, a1) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/routines/{allow_rid}/run"),
        json!({}),
    )
    .await;
    let (sa2, a2) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/routines/{allow_rid}/run"),
        json!({}),
    )
    .await;
    assert_eq!(sa1, StatusCode::CREATED);
    assert_eq!(sa2, StatusCode::CREATED);
    assert_eq!(a1["state"], "RUNNING");
    assert_eq!(a2["state"], "RUNNING");
    wait_for_run_terminal_state(port, &bot_id, a1["runId"].as_str().expect("a1"), "DONE").await;
    wait_for_run_terminal_state(port, &bot_id, a2["runId"].as_str().expect("a2"), "DONE").await;
    let a_lines = read_invocation_lines(&inv_log);
    assert_eq!(
        a_lines.len(),
        4,
        "unexpected allow invocations: {a_lines:?}"
    );

    let fc_rid = create_routine_ok(
        port,
        &bot_id,
        json!({
            "routineId": "rt-first-chat-live",
            "title": "First Chat Live",
            "scheduleMode": "first_chat",
            "workflowId": "wf-first-chat-live",
            "deepDrill": false,
            "paused": false,
            "promptMd": "FIRST_CHAT_TRIGGER_PROMPT"
        }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    let runs_before = get_auth_ok(port, &format!("/api/bots/{bot_id}/runs")).await["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .filter(|r| r["routineId"] == fc_rid)
        .count();
    assert_eq!(runs_before, 0);

    let (chat_st, _) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/messages"),
        json!({ "content": "first hello" }),
    )
    .await;
    assert_eq!(chat_st, StatusCode::CREATED);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    loop {
        let runs = get_auth_ok(port, &format!("/api/bots/{bot_id}/runs")).await["runs"]
            .as_array()
            .expect("runs")
            .clone();
        if let Some(fc_run) = runs
            .iter()
            .find(|r| r["routineId"] == fc_rid && r["state"] == "DONE")
        {
            assert_eq!(fc_run["state"], "DONE");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for first_chat routine trigger: {runs:?}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    let (chat2_st, _) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/messages"),
        json!({ "content": "second hello" }),
    )
    .await;
    assert_eq!(chat2_st, StatusCode::CREATED);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let fc_count = get_auth_ok(port, &format!("/api/bots/{bot_id}/runs")).await["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .filter(|r| r["routineId"] == fc_rid)
        .count();
    assert_eq!(fc_count, 1, "first_chat routine must fire at most once");

    let wf_after_fc = get_auth_ok(port, &format!("/api/bots/workflows?botId={bot_id}")).await;
    assert!(
        wf_after_fc["workflows"]
            .as_array()
            .expect("workflows")
            .iter()
            .any(|w| w["workflowId"] == "wf-first-chat-live" && w["status"] == "SUCCEEDED"),
        "expected SUCCEEDED workflow run for first_chat routine: {wf_after_fc}"
    );

    let quiet_rid = create_routine_ok(
        port,
        &bot_id,
        json!({
            "routineId": "rt-quiet-window",
            "title": "Quiet Hours E2E",
            "scheduleMode": "daily",
            "timeOfDay": "23:30",
            "timezone": "Asia/Seoul",
            "quietHours": { "start": "22:00", "end": "07:00", "timezone": "Asia/Seoul" },
            "critical": false,
            "paused": false,
            "promptMd": "QUIET_WINDOW_PROMPT"
        }),
    )
    .await;
    let (dry_st, dry_quiet) = post_auth(
        port,
        &format!("/api/bots/{bot_id}/routines/{quiet_rid}/run"),
        json!({ "dryRun": true }),
    )
    .await;
    assert_eq!(dry_st, StatusCode::OK);
    assert!(dry_run_has_code(
        &dry_quiet,
        "warnings",
        "next_slot_in_quiet_hours"
    ));

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
struct StoppedRoutineRun {
    root: PathBuf,
    server: RunningServer,
    bot_id: String,
    routine_id: String,
    run_id: String,
    calls: PathBuf,
}

#[cfg(unix)]
impl StoppedRoutineRun {
    async fn start(label: &str, state: &str) -> Self {
        let root = temp_dir(label);
        let calls = root.join("calls.log");
        let fake_cli = root.join("fake-cli.sh");
        write_fake_cli(
            &fake_cli,
            &format!(
                "#!/bin/sh\nset -eu\nprintf '{{\"invoked\":true}}\\n' >> \"{}\"\nprintf '%s\\n' '{{\"thread_id\":\"stopped\",\"last_agent_message\":\"ok\"}}'\n",
                calls.display()
            ),
        );
        let server = spawn_test_server(&root, Some(fake_cli)).await;
        let port = server.port();
        let bot_id = create_codex_bot(port, "Moved Bot").await;
        let routine_id = create_routine_ok(
            port,
            &bot_id,
            json!({
                "routineId": "moved-brief",
                "title": "Moved brief",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "Asia/Seoul",
                "paused": false,
                "promptMd": "Write the brief"
            }),
        )
        .await;
        let mut stopped = Self {
            root,
            server,
            bot_id,
            routine_id,
            run_id: String::new(),
            calls,
        };
        let (st, started) = stopped.run_routine().await;
        assert_eq!(st, StatusCode::CREATED, "{started}");
        stopped.run_id = started["runId"].as_str().expect("runId").to_string();
        wait_for_run_terminal_state(port, &stopped.bot_id, &stopped.run_id, "DONE").await;
        stopped
            .db()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE bot_runs SET state = ?2, finished_at = NULL WHERE run_id = ?1",
                    [stopped.run_id.as_str(), state],
                )?;
                Ok(())
            })
            .expect("leave the run unfinished");
        stopped
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(
            &self.root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db")
    }

    fn run_and_open_approvals(&self) -> (String, Option<i64>, i64) {
        self.db()
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT r.state, r.finished_at, \
                            (SELECT COUNT(*) FROM bot_approvals a \
                             WHERE a.run_id = r.run_id AND a.status = 'pending' \
                               AND a.consumed_at IS NULL) \
                     FROM bot_runs r WHERE r.run_id = ?1",
                    [&self.run_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(Into::into)
            })
            .expect("read run")
    }

    async fn run_routine(&self) -> (StatusCode, Value) {
        post_auth(
            self.server.port(),
            &format!("/api/bots/{}/routines/{}/run", self.bot_id, self.routine_id),
            json!({}),
        )
        .await
    }

    async fn approve_resume(&self) -> Value {
        let (st, approval) = post_auth(
            self.server.port(),
            &format!("/api/bots/{}/approvals", self.bot_id),
            json!({
                "runId": self.run_id,
                "stepId": "resume",
                "actionClass": "resume_run"
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{approval}");
        approval
    }

    async fn answer(&self, selected: &str, approval: &Value) -> (StatusCode, Value) {
        post_auth(
            self.server.port(),
            "/api/bots/tickets/dispatch",
            json!({
                "kind": "answer",
                "botId": self.bot_id,
                "runId": self.run_id,
                "selectedOption": selected,
                "approvalId": approval["approvalId"],
                "payloadSha256": approval["payloadSha256"],
                "policyEpoch": approval["policyEpoch"]
            }),
        )
        .await
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn continuing_a_stopped_run_is_refused_and_changes_nothing() {
    let stopped = StoppedRoutineRun::start("stopped-refused", "NEEDS_YOU").await;
    let approval = stopped.approve_resume().await;
    let before = stopped.run_and_open_approvals();
    assert_eq!(before, ("NEEDS_YOU".to_string(), None, 1));

    let (st, refused) = stopped.answer("continue", &approval).await;

    assert_eq!(st, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "action_unavailable");
    assert_eq!(stopped.run_and_open_approvals(), before);
    assert_eq!(read_invocation_lines(&stopped.calls).len(), 1);
    stopped.finish().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_stopped_run_can_be_cancelled_after_continue_is_refused() {
    let stopped = StoppedRoutineRun::start("stopped-cancelled", "NEEDS_YOU").await;
    let approval = stopped.approve_resume().await;
    let (st, refused) = stopped.answer("continue", &approval).await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused}");

    let (st, cancelled) = stopped.answer("cancel", &approval).await;

    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "CANCELLED");
    let (state, finished_at, open_approvals) = stopped.run_and_open_approvals();
    assert_eq!(state, "CANCELLED");
    assert!(finished_at.is_some());
    assert_eq!(open_approvals, 0);
    stopped.finish().await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_same_routine_runs_again_after_continuing_a_stopped_run() {
    let stopped = StoppedRoutineRun::start("stopped-rerun", "NEEDS_YOU").await;
    let approval = stopped.approve_resume().await;
    stopped.answer("continue", &approval).await;

    let (st, again) = stopped.run_routine().await;

    assert_eq!(st, StatusCode::CREATED, "{again}");
    let again_id = again["runId"].as_str().expect("runId");
    wait_for_run_terminal_state(stopped.server.port(), &stopped.bot_id, again_id, "DONE").await;
    assert_eq!(read_invocation_lines(&stopped.calls).len(), 2);
    stopped.finish().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_left_running_is_released_when_the_server_starts_again() {
    let mut stopped = StoppedRoutineRun::start("left-running", "RUNNING").await;
    let (st, blocked) = stopped.run_routine().await;
    assert_eq!(st, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["error"]["code"], "routine_run_active");

    let fake_cli = stopped.root.join("fake-cli.sh");
    stopped.server.shutdown().await;
    stopped.server = spawn_test_server(&stopped.root, Some(fake_cli)).await;

    let (state, finished_at, _) = stopped.run_and_open_approvals();
    assert_eq!(state, "FAILED");
    assert!(finished_at.is_some());
    let (st, again) = stopped.run_routine().await;
    assert_eq!(st, StatusCode::CREATED, "{again}");
    let again_id = again["runId"].as_str().expect("runId");
    wait_for_run_terminal_state(stopped.server.port(), &stopped.bot_id, again_id, "DONE").await;
    stopped.finish().await;
}

fn assert_preview_dispatches(schedule: &Value, runs: &[i64]) {
    let root = temp_dir("preview-dispatch");
    let db = DeskDb::open(&root.join("agentflow.db"), Some(&migrations_dir())).unwrap();
    let bot = db
        .create_bot(&json!({"displayName":"예약 대조","role":"ops"}))
        .unwrap();
    let bot_id = bot["botId"].as_str().unwrap();
    let mut input = schedule.clone();
    input["title"] = json!("시각 대조");
    input["paused"] = json!(false);
    input["missedPolicy"] = json!("skip");
    let saved = db.create_bot_routine(bot_id, &input).unwrap();
    let id = saved["routineId"].as_str().unwrap();
    let meta = &saved["meta"];
    assert_eq!(meta["timezone"], schedule["timezone"]);
    assert_eq!(runs.len(), 3);
    assert_eq!(
        expand_routine_occurrences(meta, runs[0], runs[2], 0, 4),
        runs
    );
    let mut state = RoutineSchedulerState::new(runs[0] - 60_000);
    for &slot in runs {
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut state, slot - 1).unwrap(),
            0,
            "{schedule}"
        );
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut state, slot).unwrap(),
            1,
            "{schedule}"
        );
        let records = db.list_all_bot_routine_runs(0, i64::MAX, 10).unwrap();
        let active = records
            .iter()
            .find(|r| r["state"] == "RUNNING")
            .expect("started");
        assert_eq!(active["routineId"], id);
        db.finish_bot_run(active["runId"].as_str().unwrap(), "DONE", None)
            .unwrap();
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut state, slot + 1).unwrap(),
            0
        );
    }
    assert_eq!(
        db.list_all_bot_routine_runs(0, i64::MAX, 10).unwrap().len(),
        3
    );
    drop(db);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn preview_and_scheduler_agree_on_local_slots() {
    let root = temp_dir("preview-slots");
    let server = spawn_test_server(&root, None).await;
    let (status, bot) = send_request(
        server.port(),
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({"displayName":"달력 대조","role":"ops"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{bot}");
    let bot_id = bot["bot"]["botId"]
        .as_str()
        .or_else(|| bot["botId"].as_str())
        .unwrap();
    for (zone, minute) in [
        ("Asia/Seoul", 0),
        ("Asia/Kolkata", 210),
        ("UTC+05:30", 210),
        ("", -1),
        ("Missing/Zone", 540),
    ] {
        let mut schedule =
            json!({"scheduleMode":"daily","timeOfDay":"09:00","timezoneRule":"local"});
        if !zone.is_empty() {
            schedule["timezone"] = json!(zone);
        }
        if zone == "Missing/Zone" {
            schedule["timezoneRule"] = json!("legacy");
        }
        let mut input = schedule.clone();
        input["title"] = json!("시각 대조");
        input["paused"] = json!(true);
        let (status, saved) = send_request(
            server.port(),
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(TEST_TOKEN),
            Some(&input),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{saved}");
        let (status, calendar) = send_request(
            server.port(),
            "GET",
            "/api/schedules/calendar?tzOffsetMinutes=-480",
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{calendar}");
        let runs: Vec<i64> = calendar["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["routineId"] == saved["routineId"])
            .take(3)
            .map(|item| item["scheduledAtMs"].as_i64().unwrap())
            .collect();
        assert_eq!(runs.len(), 3, "{calendar}");
        if !zone.is_empty() {
            assert!(
                runs.iter()
                    .all(|ms| ms.rem_euclid(86_400_000) == minute * 60_000)
            );
        }
        let id = saved["routineId"].as_str().unwrap();
        let (status, dry) = send_request(
            server.port(),
            "POST",
            &format!("/api/bots/{bot_id}/routines/{id}/run"),
            Some(TEST_TOKEN),
            Some(&json!({"dryRun":true,"tzOffsetMinutes":-480})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{dry}");
        assert_eq!(dry["dryRun"]["nextScheduledSlotMs"], runs[0]);
        assert_eq!(dry["dryRun"]["botRunCreated"], false);
        if matches!(zone, "Asia/Seoul" | "Asia/Kolkata") {
            let (status, result) = send_request(
                server.port(),
                "POST",
                "/api/schedules/preview",
                Some(TEST_TOKEN),
                Some(&schedule),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{result}");
            assert_eq!(result["timezone"], zone);
            assert_eq!(result["nextRunsMs"], json!(runs));
        }
        assert_preview_dispatches(&schedule, &runs);
    }
    server.shutdown().await;
    fs::remove_dir_all(root).unwrap();

    let ms = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .timestamp_millis()
    };
    let weekdays = json!({"scheduleMode":"weekdays","timeOfDay":"09:00","timezoneRule":"local","timezone":"America/New_York"});
    let friday = ms("2026-07-17T13:00:00Z");
    let after = friday - 3_600_000;
    let runs = preview_schedule_occurrences(&weekdays, after).unwrap();
    assert_eq!(
        runs,
        [
            friday,
            ms("2026-07-20T13:00:00Z"),
            ms("2026-07-21T13:00:00Z")
        ]
    );
    assert_preview_dispatches(&weekdays, &runs);
    let mut existing = weekdays;
    existing.as_object_mut().unwrap().remove("timezoneRule");
    assert_eq!(
        expand_routine_occurrences(&existing, after, friday + 3_600_000, 0, 1),
        [friday + 3_600_000]
    );

    for (time, cron, expected) in [
        (
            "02:30",
            "30 2 * * *",
            [
                "2026-03-08T07:00:00Z",
                "2026-03-09T06:30:00Z",
                "2026-03-10T06:30:00Z",
            ],
        ),
        (
            "01:30",
            "30 1 * * *",
            [
                "2026-11-01T05:30:00Z",
                "2026-11-02T06:30:00Z",
                "2026-11-03T06:30:00Z",
            ],
        ),
    ] {
        let runs = expected.map(ms);
        for schedule in [
            json!({"scheduleMode":"daily","timeOfDay":time,"timezoneRule":"local","timezone":"America/New_York"}),
            json!({"scheduleMode":"custom","cron":cron,"timezoneRule":"local","timezone":"America/New_York"}),
        ] {
            assert_eq!(
                preview_schedule_occurrences(&schedule, runs[0] - 3_600_000).unwrap(),
                runs
            );
            assert_preview_dispatches(&schedule, &runs);
        }
    }
}

#[tokio::test]
async fn timezone_rule_http_round_trip_and_unknown_zone_rejection() {
    let root = temp_dir("tz-rule-http");
    let server = spawn_test_server(&root, None).await;
    let port = server.port();

    let (st, bot_resp) = send_request(
        port,
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({ "displayName": "시간대 HTTP 봇", "role": "ops" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let (st, bad_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "bad-local",
            "title": "잘못된 지역",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Missing/Zone",
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_rt}");
    assert_eq!(bad_rt["error"]["code"], "invalid_timezone");

    let (st, seoul_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "seoul-local",
            "title": "한국 아침",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{seoul_rt}");
    let seoul_rid = seoul_rt["routineId"]
        .as_str()
        .expect("seoul rid")
        .to_string();
    assert_eq!(seoul_rt["routine"]["timezoneRule"], "local");
    assert_eq!(seoul_rt["routine"]["timezone"], "Asia/Seoul");

    let (st, legacy_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "legacy-unknown",
            "title": "기존 미전환",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Missing/Zone",
            "timezoneRule": "legacy",
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{legacy_rt}");
    let legacy_rid = legacy_rt["routineId"]
        .as_str()
        .expect("legacy rid")
        .to_string();
    assert_eq!(legacy_rt["routine"]["timezoneRule"], "legacy");

    let (st, renamed_rt) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/{legacy_rid}"),
        Some(TEST_TOKEN),
        Some(&json!({ "title": "제목만 변경" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{renamed_rt}");
    assert_eq!(renamed_rt["routine"]["timezoneRule"], "legacy");
    assert_eq!(renamed_rt["routine"]["timezone"], "Missing/Zone");
    assert_eq!(renamed_rt["routine"]["meta"]["timezone"], "Missing/Zone");
    assert_eq!(
        renamed_rt["routine"]["meta"]["timezoneRuleChangedAtMs"],
        Value::Null
    );
    assert_eq!(renamed_rt["routine"]["paused"], true);

    let (st, reject_switch_rt) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/{legacy_rid}"),
        Some(TEST_TOKEN),
        Some(&json!({ "timezoneRule": "local" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{reject_switch_rt}");
    assert_eq!(reject_switch_rt["error"]["code"], "invalid_timezone");

    let (st, switched_rt) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/{legacy_rid}"),
        Some(TEST_TOKEN),
        Some(&json!({ "timezone": "Asia/Kolkata", "timezoneRule": "local" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{switched_rt}");
    assert_eq!(switched_rt["routine"]["timezoneRule"], "local");
    assert_eq!(switched_rt["routine"]["timezone"], "Asia/Kolkata");

    let (st, reverted_rt) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/{legacy_rid}"),
        Some(TEST_TOKEN),
        Some(&json!({ "timezoneRule": "legacy" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reverted_rt}");
    assert_eq!(reverted_rt["routine"]["timezoneRule"], "legacy");
    assert_eq!(reverted_rt["routine"]["timezone"], "Asia/Kolkata");

    let (st, dry) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{seoul_rid}/run"),
        Some(TEST_TOKEN),
        Some(&json!({ "dryRun": true, "tzOffsetMinutes": -480 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dry}");
    assert_eq!(dry["dryRun"]["timezoneRule"], "local");
    assert_eq!(dry["dryRun"]["timezone"], "Asia/Seoul");
    assert_eq!(dry["dryRun"]["valid"], true);

    let (st, bad_auto) = send_request(
        port,
        "POST",
        "/api/automations",
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "잘못된 지역 자동화",
            "enabled": false,
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Missing/Zone"
            },
            "action": { "type": "message-pm", "prompt": "hi" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_auto}");
    assert_eq!(bad_auto["error"]["code"], "invalid_timezone");

    let (st, new_auto) = send_request(
        port,
        "POST",
        "/api/automations",
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "한국 아침 자동화",
            "enabled": false,
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Asia/Seoul"
            },
            "action": { "type": "message-pm", "prompt": "hi" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{new_auto}");
    assert_eq!(new_auto["trigger"]["timezoneRule"], "local");
    assert_eq!(new_auto["trigger"]["timezone"], "Asia/Seoul");

    let (st, legacy_auto) = send_request(
        port,
        "POST",
        "/api/automations",
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "기존 자동화",
            "enabled": false,
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Missing/Zone",
                "timezoneRule": "legacy"
            },
            "action": { "type": "message-pm", "prompt": "hi" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{legacy_auto}");
    let legacy_auto_id = legacy_auto["id"].as_str().expect("auto id").to_string();
    assert_eq!(legacy_auto["trigger"]["timezoneRule"], "legacy");

    let (st, renamed_auto) = send_request(
        port,
        "PATCH",
        &format!("/api/automations/{legacy_auto_id}"),
        Some(TEST_TOKEN),
        Some(&json!({ "name": "이름만 변경" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{renamed_auto}");
    assert_eq!(renamed_auto["trigger"]["timezoneRule"], "legacy");
    assert_eq!(renamed_auto["trigger"]["timezone"], "Missing/Zone");

    let (st, bad_switch_auto) = send_request(
        port,
        "PATCH",
        &format!("/api/automations/{legacy_auto_id}"),
        Some(TEST_TOKEN),
        Some(&json!({
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Missing/Zone",
                "timezoneRule": "local"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_switch_auto}");
    assert_eq!(bad_switch_auto["error"]["code"], "invalid_timezone");

    let (st, switched_auto) = send_request(
        port,
        "PATCH",
        &format!("/api/automations/{legacy_auto_id}"),
        Some(TEST_TOKEN),
        Some(&json!({
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Asia/Kolkata",
                "timezoneRule": "local"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{switched_auto}");
    assert_eq!(switched_auto["trigger"]["timezoneRule"], "local");
    assert_eq!(switched_auto["trigger"]["timezone"], "Asia/Kolkata");

    let (st, reverted_auto) = send_request(
        port,
        "PATCH",
        &format!("/api/automations/{legacy_auto_id}?format=list"),
        Some(TEST_TOKEN),
        Some(&json!({
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Asia/Kolkata",
                "timezoneRule": "legacy"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reverted_auto}");
    assert_eq!(
        reverted_auto["automation"]["trigger"]["timezoneRule"],
        "legacy"
    );
    assert_eq!(
        reverted_auto["automation"]["trigger"]["timezone"],
        "Asia/Kolkata"
    );

    let (st, bad_rule_and_zone) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "bad-both",
            "title": "규칙 우선 오류",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Missing/Zone",
            "timezoneRule": "invalid",
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_rule_and_zone}");
    assert_eq!(bad_rule_and_zone["error"]["code"], "invalid_timezone_rule");

    let (st, non_str_tz) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "num-tz",
            "title": "숫자 시간대",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": 123,
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{non_str_tz}");
    assert_eq!(non_str_tz["error"]["code"], "invalid_timezone");

    let (st, list_after_switch) = send_request(
        port,
        "GET",
        &format!("/api/automations/{legacy_auto_id}?format=list"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list_after_switch}");
    assert_eq!(
        list_after_switch["automation"]["trigger"]["timezoneRule"],
        "legacy"
    );

    let (st, manual_auto) = send_request(
        port,
        "POST",
        "/api/automations?format=list",
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "수동 자동화",
            "enabled": false,
            "trigger": { "type": "manual" },
            "action": { "type": "message-pm", "prompt": "hi" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{manual_auto}");
    let manual_id = manual_auto["automation"]["id"]
        .as_str()
        .expect("manual id")
        .to_string();

    let (st, bad_promote) = send_request(
        port,
        "PATCH",
        &format!("/api/automations/{manual_id}?format=list"),
        Some(TEST_TOKEN),
        Some(&json!({
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Missing/Zone"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_promote}");
    assert_eq!(bad_promote["error"]["code"], "invalid_timezone");

    let (st, ok_promote) = send_request(
        port,
        "PATCH",
        &format!("/api/automations/{manual_id}?format=list"),
        Some(TEST_TOKEN),
        Some(&json!({
            "trigger": {
                "type": "cron",
                "expression": "0 9 * * *",
                "timezone": "Asia/Seoul"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_promote}");
    assert_eq!(ok_promote["automation"]["trigger"]["timezoneRule"], "local");

    let (st, dup_legacy) = send_request(
        port,
        "POST",
        &format!("/api/automations/{legacy_auto_id}/duplicate?format=list"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{dup_legacy}");
    assert_eq!(
        dup_legacy["automation"]["trigger"]["timezoneRule"],
        "legacy"
    );

    let (st, unset_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "unset-local",
            "title": "미지정 로컬",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{unset_rt}");
    let unset_rid = unset_rt["routineId"]
        .as_str()
        .expect("unset rid")
        .to_string();
    let (st, unset_dry) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{unset_rid}/run"),
        Some(TEST_TOKEN),
        Some(&json!({ "dryRun": true, "tzOffsetMinutes": -480 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{unset_dry}");
    assert_ne!(unset_dry["dryRun"]["timezone"], "UTC-08:00");

    let (st, kolkata_qh_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(TEST_TOKEN),
        Some(&json!({
            "routineId": "kolkata-qh",
            "title": "콜카타 방해금지",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Kolkata",
            "quietHours": { "start": "22:00", "end": "07:00", "timezone": "Asia/Kolkata" },
            "paused": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{kolkata_qh_rt}");
    let kq_rid = kolkata_qh_rt["routineId"]
        .as_str()
        .expect("kq rid")
        .to_string();
    let (st, kq_dry) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/{kq_rid}/run"),
        Some(TEST_TOKEN),
        Some(&json!({ "dryRun": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{kq_dry}");
    assert!(
        !kq_dry["dryRun"]["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w == "unrecognized_timezone")
    );

    let (st, autos_list) =
        send_request(port, "GET", "/api/automations", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "{autos_list}");
    let items = autos_list["automations"]
        .as_array()
        .or_else(|| autos_list.as_array())
        .expect("automations list");
    assert!(
        !items.iter().any(|a| a["name"] == "잘못된 지역 자동화"),
        "rejected automation must not be persisted"
    );

    let (st, cal) = send_request(
        port,
        "GET",
        "/api/schedules/calendar?tzOffsetMinutes=-480&upcomingLimit=10",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cal}");
    let routines = cal["routines"].as_array().expect("routines");
    assert!(
        !routines.iter().any(|r| r["title"] == "잘못된 지역"),
        "rejected routine must not be persisted"
    );
    let seoul_cal = routines
        .iter()
        .find(|r| r["routineId"] == seoul_rid)
        .expect("seoul routine in calendar");
    assert_eq!(seoul_cal["timezoneRule"], "local");
    assert_eq!(seoul_cal["timezone"], "Asia/Seoul");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
