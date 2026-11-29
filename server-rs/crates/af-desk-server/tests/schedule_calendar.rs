#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::now_millis;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::schedule::{RoutineSchedulerState, run_scheduler_tick_sync};
use af_desk_server::server::spawn_server;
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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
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
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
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
    let port = server.port();

    let (unauth_status, _) =
        send_request(port, "GET", "/api/schedules/calendar", None, None).await;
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
    let daily_rid = rt1["routineId"].as_str().expect("daily routineId").to_string();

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
    let paused_rid = rt2["routineId"].as_str().expect("paused routineId").to_string();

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
        occurrences
            .iter()
            .any(|o| o["runId"] == run_id && o["status"] == "running" && o["title"] == "아침 브리핑")
    );
    assert!(
        occurrences
            .iter()
            .any(|o| o["routineId"] == daily_rid && o["status"] == "upcoming" && o["runId"].is_null())
    );
    assert!(
        occurrences
            .iter()
            .any(|o| o["routineId"] == paused_rid && o["status"] == "paused" && o["runId"].is_null())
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
    let active_rid = active_rt["routineId"].as_str().expect("active rid").to_string();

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
    assert!(db.list_all_bot_routine_runs(0, i64::MAX, 50).expect("runs").is_empty());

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

    let _ = fs::remove_dir_all(&root);
}
