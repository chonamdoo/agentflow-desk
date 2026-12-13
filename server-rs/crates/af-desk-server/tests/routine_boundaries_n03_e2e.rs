#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::schedule::{
    RoutineSchedulerState, collect_due_routine_slots, evaluate_bot_routine_dry_run_at,
};
use af_desk_server::server::{RunningServer, spawn_server};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "22334455667788990011aabbccddeeff22334455667788990011aabbccddeeff";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-n03-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[cfg(unix)]
fn write_fake_cli(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent dir");
    }
    fs::write(path, script).expect("write cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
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
        instance_id: "inst-n03".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        web_dir: None,
        version: "0.1.0-test".to_string(),
    };
    let server = spawn_server(cfg, None).await.expect("spawn server");
    server.set_test_provider_bin(fake_cli);
    server
}

async fn send_request(
    port: u16,
    method: &str,
    path: &str,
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
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    let body_bytes = match json_body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let collected = resp.into_body().collect().await.expect("read body");
    let val = serde_json::from_slice(&collected.to_bytes()).unwrap_or(Value::Null);
    (status, val)
}

#[test]
fn n03_preview_quiet_hours_first_chat_bot_pause_and_c15_field_preservation_have_zero_side_effects()
{
    let dir = temp_dir("unit-boundaries");
    let db = DeskDb::open(
        &dir.join("desk.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");

    let bot = db
        .create_bot(&json!({
            "slug": "n03-bot",
            "displayName": "N03 Bot",
            "role": "assistant"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    db.create_bot_routine(
        &bot_id,
        &json!({
            "routineId": "rt-weekly-qh",
            "title": "주간 보고",
            "scheduleMode": "weekly",
            "daysOfWeek": ["mon", "wed"],
            "timeOfDay": "23:30",
            "timezone": "Asia/Seoul",
            "quietHours": { "start": "22:00", "end": "07:00", "timezone": "Asia/Seoul" },
            "critical": false,
            "deepDrill": false,
            "paused": false,
            "overlapPolicy": "skip",
            "workflowId": "wf-n03-weekly",
            "promptMd": "주간 점검"
        }),
    )
    .expect("create weekly routine");

    let patched = db
        .patch_bot_routine(&bot_id, "rt-weekly-qh", &json!({ "title": "주간 보고 v2" }))
        .expect("patch title only");
    assert_eq!(patched["meta"]["daysOfWeek"], json!(["mon", "wed"]));
    assert_eq!(patched["meta"]["critical"], json!(false));
    assert_eq!(patched["meta"]["deepDrill"], json!(false));
    assert_eq!(patched["paused"], json!(false));

    let quiet_now_ms = chrono::DateTime::parse_from_rfc3339("2026-12-14T23:15:00+09:00")
        .expect("ts")
        .timestamp_millis();
    let dry_quiet =
        evaluate_bot_routine_dry_run_at(&db, &bot_id, "rt-weekly-qh", None, 540, quiet_now_ms)
            .expect("dry run in quiet hours");
    assert_eq!(dry_quiet["externalWritesAttempted"], 0);
    assert_eq!(dry_quiet["dryRun"]["botRunCreated"], false);
    assert_eq!(dry_quiet["dryRun"]["providerInvoked"], false);
    assert_eq!(dry_quiet["dryRun"]["inQuietHoursNow"], true);
    assert!(
        dry_quiet["dryRun"]["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w == "currently_in_quiet_hours")
    );
    assert_eq!(db.list_bot_runs(&bot_id).expect("runs").len(), 0);
    assert_eq!(
        db.list_bot_chat_messages(&bot_id, None)
            .expect("msgs")
            .len(),
        0
    );

    db.create_bot_routine(
        &bot_id,
        &json!({
            "routineId": "rt-fc-preview",
            "title": "첫 대화 루틴",
            "scheduleMode": "first_chat",
            "paused": false,
            "promptMd": "첫 인사 점검"
        }),
    )
    .expect("create first_chat routine");
    let dry_fc =
        evaluate_bot_routine_dry_run_at(&db, &bot_id, "rt-fc-preview", None, 540, quiet_now_ms)
            .expect("dry run first_chat");
    assert_eq!(dry_fc["dryRun"]["firstChatPending"], false);
    assert_eq!(dry_fc["dryRun"]["firstChatTriggered"], false);
    assert!(
        dry_fc["dryRun"]["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w == "awaiting_first_chat")
    );
    assert_eq!(db.list_bot_runs(&bot_id).expect("runs").len(), 0);

    db.update_bot(&bot_id, &json!({ "state": "paused" }))
        .expect("pause bot");
    let dry_paused =
        evaluate_bot_routine_dry_run_at(&db, &bot_id, "rt-weekly-qh", None, 540, quiet_now_ms)
            .expect("dry run while bot paused");
    assert_eq!(dry_paused["dryRun"]["botPaused"], true);
    assert_eq!(dry_paused["dryRun"]["wouldExecute"], false);
    assert!(dry_paused["dryRun"]["nextRunAtMs"].is_null());
    assert!(
        dry_paused["dryRun"]["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w == "bot_paused")
    );

    let active_slot_ms = chrono::DateTime::parse_from_rfc3339("2026-12-14T09:00:00+09:00")
        .expect("ts")
        .timestamp_millis();
    db.create_bot_routine(
        &bot_id,
        &json!({
            "routineId": "rt-daily-paused-bot",
            "title": "일일 점검",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Seoul",
            "paused": false,
            "promptMd": "매일 점검"
        }),
    )
    .expect("create daily");
    let mut sched = RoutineSchedulerState::new(active_slot_ms - 60_000);
    let due_while_paused = collect_due_routine_slots(&db, &mut sched, active_slot_ms + 1_000)
        .expect("collect while bot paused");
    assert!(
        due_while_paused.is_empty(),
        "paused bot must emit 0 due routine slots: {due_while_paused:?}"
    );

    drop(db);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn n03_c19_stop_prevents_restart_bypass_and_explicit_resume_recovers_queued_routine_and_workflow()
 {
    let root = temp_dir("c19-restart-resume");
    let inv_log = root.join("invocations.log");
    let fake_cli = root.join("fake-codex-n03.sh");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             printf 'run\\n' >> \"{}\"\n\
             printf '%s\\n' '{{\"thread_id\":\"n03-thread\",\"last_agent_message\":\"n03 done\"}}'\n",
            inv_log.display()
        ),
    );

    let db_path = root.join("data").join("agentflow.db");
    fs::create_dir_all(root.join("data")).expect("data dir");
    let seed_db = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open seed db");
    let bot = seed_db
        .create_bot(&json!({
            "slug": "n03-restart-bot",
            "displayName": "N03 Restart Bot",
            "role": "assistant",
            "agentHarness": "codex"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    seed_db
        .create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-queued-restart",
                "title": "재시작 재개 테스트",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "Asia/Seoul",
                "overlapPolicy": "queue",
                "workflowId": "wf-n03-restart",
                "paused": false,
                "promptMd": "재개 실행"
            }),
        )
        .expect("create routine");

    let running = seed_db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": "rt-queued-restart",
                "overlapPolicy": "queue",
                "workflowId": "wf-n03-restart",
                "prompt": "1차 실행"
            }),
        )
        .expect("seed active run");
    assert_eq!(running["state"], "RUNNING");
    let running_id = running["runId"].as_str().expect("run1").to_string();

    let queued = seed_db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": "rt-queued-restart",
                "overlapPolicy": "queue",
                "workflowId": "wf-n03-restart",
                "prompt": "2차 예약 대기 실행"
            }),
        )
        .expect("seed queued run");
    assert_eq!(queued["state"], "QUEUED");
    let queued_id = queued["runId"].as_str().expect("run2").to_string();
    let queued_wf_id = queued["workflowRunId"]
        .as_str()
        .expect("queued wf")
        .to_string();

    seed_db
        .patch_bot_routine(&bot_id, "rt-queued-restart", &json!({ "paused": true }))
        .expect("pause routine before restart");
    drop(seed_db);

    let srv1 = spawn_test_server(&root, Some(fake_cli.clone())).await;
    let port1 = srv1.port();
    tokio::time::sleep(Duration::from_millis(400)).await;

    let (st_runs1, runs1) =
        send_request(port1, "GET", &format!("/api/bots/{bot_id}/runs"), None).await;
    assert_eq!(st_runs1, StatusCode::OK);
    let r1 = runs1["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .find(|r| r["runId"] == running_id)
        .expect("run1");
    assert_eq!(
        r1["state"], "FAILED",
        "orphaned RUNNING routine run must reconcile to FAILED on boot"
    );
    let r2 = runs1["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .find(|r| r["runId"] == queued_id)
        .expect("run2");
    assert_eq!(
        r2["state"], "QUEUED",
        "paused routine must NOT bypass stop across restart"
    );
    assert!(
        !inv_log.exists(),
        "stopped routine must invoke provider 0 times after restart"
    );

    let (st_resume, resume_resp) = send_request(
        port1,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/rt-queued-restart"),
        Some(&json!({ "paused": false })),
    )
    .await;
    assert_eq!(st_resume, StatusCode::OK, "{resume_resp}");
    assert_eq!(resume_resp["paused"], false);

    let (st_dry, dry_resp) = send_request(
        port1,
        "POST",
        &format!("/api/bots/{bot_id}/routines/rt-queued-restart/run"),
        Some(&json!({ "dryRun": true })),
    )
    .await;
    assert_eq!(st_dry, StatusCode::OK, "{dry_resp}");
    assert_eq!(dry_resp["externalWritesAttempted"], 0);

    let (st_msg, _) = send_request(
        port1,
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(&json!({ "content": "wake tick check" })),
    )
    .await;
    assert_eq!(st_msg, StatusCode::CREATED);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        let (_, runs_now) =
            send_request(port1, "GET", &format!("/api/bots/{bot_id}/runs"), None).await;
        if let Some(q_now) = runs_now["runs"]
            .as_array()
            .and_then(|arr| arr.iter().find(|r| r["runId"] == queued_id))
            && q_now["state"] == "DONE"
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for resumed queued routine run to complete: {runs_now}"
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
    }

    let (st_wf, wf_resp) = send_request(
        port1,
        "GET",
        &format!("/api/bots/workflows?botId={bot_id}"),
        None,
    )
    .await;
    assert_eq!(st_wf, StatusCode::OK);
    assert!(
        wf_resp["workflows"]
            .as_array()
            .expect("workflows")
            .iter()
            .any(|w| w["workflowRunId"] == queued_wf_id && w["status"] == "SUCCEEDED"),
        "expected linked workflow {queued_wf_id} to reach SUCCEEDED after explicit resume: {wf_resp}"
    );

    srv1.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
