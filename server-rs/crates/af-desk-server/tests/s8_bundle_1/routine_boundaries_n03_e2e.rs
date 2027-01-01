#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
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
        enable_ssh_attach: false,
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

async fn send_request_with_token(
    port: u16,
    token: &str,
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
        .header("authorization", format!("Bearer {token}"));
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

async fn send_request(
    port: u16,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    send_request_with_token(port, TEST_TOKEN, method, path, json_body).await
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
            af_desk_db::UsageInitiatorKind::Unknown,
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
            af_desk_db::UsageInitiatorKind::Unknown,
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

#[tokio::test]
async fn n03_r2_boot_reconcile_voids_approvals_trigger_pause_quiet_hours_deep_drill_and_prompt_override_recovery()
 {
    let root = temp_dir("r2-recovery-hardening");
    let captured_prompt = root.join("captured-args.log");
    let fake_cli = root.join("fake-codex-n03-r2.sh");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf '%s\\n' \"$@\" >> \"{}\"\n\
             if printf '%s' \"$*\" | grep -q '<rewritten_prompt>'; then\n\
               printf '%s\\n' '{{\"thread_id\":\"n03-r2-p1\",\"last_agent_message\":\"<rewritten_prompt>OVERRIDE_REWRITTEN_P2</rewritten_prompt>\"}}'\n\
             else\n\
               printf '%s\\n' '{{\"thread_id\":\"n03-r2-p2\",\"last_agent_message\":\"n03 r2 done\"}}'\n\
             fi\n",
            captured_prompt.display()
        ),
    );

    let db_path = root.join("data").join("agentflow.db");
    fs::create_dir_all(root.join("data")).expect("data dir");
    let seed_db = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open seed db");

    let bot = seed_db
        .create_bot(&json!({
            "slug": "n03-r2-bot",
            "displayName": "N03 R2 Bot",
            "role": "assistant",
            "executionMode": "rewrite_and_execute",
            "agentHarness": "codex"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    seed_db
        .create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-r2-override",
                "title": "재개 입력 보존",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "overlapPolicy": "queue",
                "paused": false,
                "promptMd": "ORIGINAL_TEMPLATE_PROMPT"
            }),
        )
        .expect("create routine");

    let active = seed_db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": "rt-r2-override",
                "overlapPolicy": "queue",
                "prompt": "active orphan run"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create active");
    let active_id = active["runId"].as_str().expect("active id").to_string();

    let now = af_desk_db::write::now_millis();
    seed_db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_runs SET state = 'WAITING_APPROVAL' WHERE run_id = ?1",
                af_desk_db::rusqlite::params![active_id],
            )?;
            conn.execute(
                "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
                 reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
                 VALUES ('appr-orphan-1', ?1, ?2, 'act-1', 'write_external', 0, 1, \
                 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1, 'pending', ?3, ?4)",
                af_desk_db::rusqlite::params![bot_id, active_id, now, now + 60_000],
            )?;
            Ok(())
        })
        .expect("seed waiting approval and orphan approval");

    let queued = seed_db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": "rt-r2-override",
                "overlapPolicy": "queue",
                "prompt": "OVERRIDE_PROMPT_PRESERVED_C19",
                "triggerSource": "manual"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create queued override run");
    assert_eq!(queued["state"], "QUEUED");
    let queued_id = queued["runId"].as_str().expect("queued id").to_string();

    seed_db
        .patch_bot_routine(
            &bot_id,
            "rt-r2-override",
            &json!({ "promptMd": "MUTATED_TEMPLATE_AFTER_QUEUE" }),
        )
        .expect("mutate template while queued");

    seed_db
        .create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-r2-trigger-paused",
                "title": "트리거 일시정지 경계",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "overlapPolicy": "queue",
                "paused": false,
                "promptMd": "TRIGGER_PAUSED_TEMPLATE"
            }),
        )
        .expect("create trigger paused routine");
    let tp_queued = seed_db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": "rt-r2-trigger-paused",
                "state": "QUEUED",
                "prompt": "TRIGGER_PAUSED_OVERRIDE_PROMPT"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create queued trigger paused run");
    assert_eq!(tp_queued["state"], "QUEUED");
    let tp_queued_id = tp_queued["runId"]
        .as_str()
        .expect("tp queued id")
        .to_string();

    let paused_rows = seed_db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE trigger_routine_state SET state = 'paused' \
                 WHERE bot_id = ?1 AND routine_id IN (?2, ?3)",
                af_desk_db::rusqlite::params![
                    bot_id,
                    "rt-r2-trigger-paused",
                    format!("{bot_id}:rt-r2-trigger-paused")
                ],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("pause trigger_routine_state directly");
    assert_eq!(paused_rows, 1);

    let blocked_ready = seed_db
        .list_ready_queued_routine_runs_excluding(&std::collections::HashSet::new())
        .expect("list while trigger paused");
    assert!(
        blocked_ready.is_empty(),
        "trigger_routine_state=paused must block queued promotion: {blocked_ready:?}"
    );
    assert!(
        !seed_db
            .try_promote_queued_bot_run(&bot_id, "rt-r2-trigger-paused", &tp_queued_id)
            .expect("try_promote while paused")
    );

    let enabled_rows = seed_db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE trigger_routine_state SET state = 'enabled' \
                 WHERE bot_id = ?1 AND routine_id IN (?2, ?3)",
                af_desk_db::rusqlite::params![
                    bot_id,
                    "rt-r2-trigger-paused",
                    format!("{bot_id}:rt-r2-trigger-paused")
                ],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("re-enable trigger_routine_state");
    assert_eq!(enabled_rows, 1);

    let unblocked_ready = seed_db
        .list_ready_queued_routine_runs_excluding(&std::collections::HashSet::new())
        .expect("list after trigger enabled");
    let ready_entry = unblocked_ready
        .iter()
        .find(|r| r["runId"] == tp_queued_id)
        .expect("expected tp_queued_id ready after trigger enabled");
    assert_eq!(ready_entry["deepDrill"], true);
    assert_eq!(
        ready_entry["queuedPrompt"],
        "TRIGGER_PAUSED_OVERRIDE_PROMPT"
    );

    seed_db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE trigger_routine_state SET state = 'paused' \
                 WHERE bot_id = ?1 AND routine_id IN (?2, ?3)",
                af_desk_db::rusqlite::params![
                    bot_id,
                    "rt-r2-trigger-paused",
                    format!("{bot_id}:rt-r2-trigger-paused")
                ],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("re-pause trigger_routine_state before server boot");

    let now_utc = chrono::Utc::now();
    let qh_start = (now_utc - chrono::Duration::hours(1))
        .format("%H:%M")
        .to_string();
    let qh_end = (now_utc + chrono::Duration::hours(1))
        .format("%H:%M")
        .to_string();
    seed_db
        .create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-r2-qh",
                "title": "방해금지 대기 테스트",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "quietHours": { "start": qh_start, "end": qh_end, "timezone": "UTC" },
                "critical": false,
                "overlapPolicy": "queue",
                "paused": false,
                "promptMd": "QUIET_HOURS_BLOCKED_PROMPT"
            }),
        )
        .expect("create qh routine");
    let qh_active = seed_db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": "rt-r2-qh",
                "overlapPolicy": "queue",
                "prompt": "qh active"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("qh active");
    assert_eq!(qh_active["state"], "RUNNING");
    let qh_queued = seed_db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": "rt-r2-qh",
                "overlapPolicy": "queue",
                "prompt": "QUIET_HOURS_QUEUED_PROMPT"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("qh queued");
    assert_eq!(qh_queued["state"], "QUEUED");
    let qh_queued_id = qh_queued["runId"]
        .as_str()
        .expect("qh queued id")
        .to_string();
    drop(seed_db);

    let srv = spawn_test_server(&root, Some(fake_cli)).await;
    let port = srv.port();

    let (st_runs0, runs0) =
        send_request(port, "GET", &format!("/api/bots/{bot_id}/runs"), None).await;
    assert_eq!(st_runs0, StatusCode::OK);
    let orphan_now = runs0["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .find(|r| r["runId"] == active_id)
        .expect("active_id");
    assert_eq!(
        orphan_now["state"], "FAILED",
        "boot reconcile must finish synchronously before HTTP accept"
    );

    let check_db = DeskDb::open(&db_path, None).expect("open check db");
    let appr_status: String = check_db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status FROM bot_approvals WHERE approval_id = 'appr-orphan-1'",
                [],
                |r| r.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("read approval status");
    assert_eq!(
        appr_status, "void",
        "boot reconcile must void orphaned pending bot_approvals"
    );
    drop(check_db);

    let (st_wake, _) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}"),
        Some(&json!({ "displayName": "N03 R2 Bot Resumed" })),
    )
    .await;
    assert_eq!(st_wake, StatusCode::OK);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        let (_, runs_now) =
            send_request(port, "GET", &format!("/api/bots/{bot_id}/runs"), None).await;
        if let Some(q_now) = runs_now["runs"]
            .as_array()
            .and_then(|arr| arr.iter().find(|r| r["runId"] == queued_id))
            && q_now["state"] == "DONE"
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for recovered override run {queued_id}: {runs_now}"
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
    }

    let captured = fs::read_to_string(&captured_prompt).expect("captured cli args");
    assert!(
        captured.contains("OVERRIDE_PROMPT_PRESERVED_C19"),
        "recovered queued run must preserve original prompt_override: {captured}"
    );
    assert!(
        !captured.contains("MUTATED_TEMPLATE_AFTER_QUEUE"),
        "recovered queued run must not use mutated template prompt: {captured}"
    );
    assert!(
        captured.contains("OVERRIDE_REWRITTEN_P2"),
        "recovered queued run on rewrite_and_execute bot must preserve deepDrill pass2: {captured}"
    );

    let (_, runs_final) =
        send_request(port, "GET", &format!("/api/bots/{bot_id}/runs"), None).await;
    let qh_now = runs_final["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .find(|r| r["runId"] == qh_queued_id)
        .expect("qh_queued_id");
    assert_eq!(
        qh_now["state"], "QUEUED",
        "non-critical queued routine must stay QUEUED during quiet hours: {qh_now}"
    );
    assert!(
        !captured.contains("QUIET_HOURS_QUEUED_PROMPT"),
        "quiet hours queued routine must not invoke provider: {captured}"
    );
    let tp_now = runs_final["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .find(|r| r["runId"] == tp_queued_id)
        .expect("tp_queued_id");
    assert_eq!(
        tp_now["state"], "QUEUED",
        "trigger_routine_state=paused routine must stay QUEUED on server tick: {tp_now}"
    );
    assert!(
        !captured.contains("TRIGGER_PAUSED_OVERRIDE_PROMPT"),
        "trigger_routine_state=paused routine must not invoke provider: {captured}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn routine_failure_notice_reaches_the_inbox_once_after_three_real_failures() {
    let mut checked = Vec::new();
    for provider in SupportedProvider::ALL {
        let root = temp_dir("failure-notice");
        let fake_cli = root.join("fake-provider.sh");
        write_fake_cli(
            &fake_cli,
            "#!/bin/sh\necho 'provider is broken' >&2\nexit 7\n",
        );
        let server = spawn_test_server(&root, Some(fake_cli)).await;
        let port = server.port();
        let (status, bot) = send_request(
            port,
            "POST",
            "/api/bots",
            Some(&json!({
                "slug": "failure-notice-bot",
                "displayName": "점검 봇",
                "agentHarness": provider.id()
            })),
        )
        .await;
        assert!(status.is_success(), "{bot}");
        let bot_id = bot
            .pointer("/bot/botId")
            .or_else(|| bot.get("botId"))
            .and_then(Value::as_str)
            .expect("botId")
            .to_string();
        let (status, routine) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(&json!({
                "routineId": "watch",
                "title": "아침 점검",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "paused": false,
                "promptMd": "점검"
            })),
        )
        .await;
        if status == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(
                routine["error"]["code"], "capability_unavailable",
                "{routine}"
            );
            server.shutdown().await;
            let _ = fs::remove_dir_all(&root);
            continue;
        }
        assert!(status.is_success(), "{routine}");

        let mut run_path = format!("/api/bots/{bot_id}/routines/watch/run");
        for (finished, expected) in [(1, 0), (2, 0), (3, 1), (4, 1)] {
            let (status, run) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
            assert!(status.is_success(), "{run}");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
            loop {
                let (_, runs) =
                    send_request(port, "GET", &format!("/api/bots/{bot_id}/runs"), None).await;
                let failed = runs["runs"].as_array().map_or(0, |runs| {
                    runs.iter().filter(|r| r["state"] == "FAILED").count()
                });
                if failed == finished {
                    break;
                }
                assert!(tokio::time::Instant::now() < deadline, "{finished}: {runs}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let (status, inbox) = send_request(port, "GET", "/api/inbox", None).await;
            assert_eq!(status, StatusCode::OK, "{inbox}");
            let items = inbox
                .get("items")
                .unwrap_or(&inbox)
                .as_array()
                .expect("inbox items");
            let notices: Vec<_> = items
                .iter()
                .filter(|item| item["kind"] == "run_failed")
                .collect();
            assert_eq!(
                notices.len(),
                expected,
                "after {finished} failures: {inbox}"
            );
            if let Some(notice) = notices.first() {
                assert_eq!(notice["status"], "open");
                assert_eq!(
                    notice["title"],
                    "반복 작업이 3번 연달아 실패했어요: 아침 점검"
                );
                let routine = &notice["resolution"]["routine"];
                run_path = format!(
                    "/api/bots/{}/routines/{}/run",
                    routine["botId"].as_str().expect("notice botId"),
                    routine["routineId"]
                        .as_str()
                        .expect("notice routineId")
                        .replace(':', "%3A")
                );
            }
        }

        checked.push(provider.id());
        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
    assert!(checked.len() > 1, "{checked:?}");
}

async fn create_bot_for_precheck(port: u16, slug: &str, provider: SupportedProvider) -> String {
    let (status, bot) = send_request(
        port,
        "POST",
        "/api/bots",
        Some(&json!({
            "slug": slug,
            "displayName": "사전확인 봇",
            "agentHarness": provider.id()
        })),
    )
    .await;
    assert!(status.is_success(), "{bot}");
    bot.pointer("/bot/botId")
        .or_else(|| bot.get("botId"))
        .and_then(Value::as_str)
        .expect("botId")
        .to_string()
}

async fn wait_for_runs_count(
    port: u16,
    bot_id: &str,
    expected_total: usize,
    predicate: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let (_, runs_body) =
            send_request(port, "GET", &format!("/api/bots/{bot_id}/runs"), None).await;
        let runs = runs_body["runs"].as_array().cloned().unwrap_or_default();
        if runs.len() == expected_total && runs.iter().all(&predicate) {
            return runs;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {expected_total} runs: {runs_body}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn find_routine(port: u16, bot_id: &str, suffix: &str) -> Value {
    let (status, body) =
        send_request(port, "GET", &format!("/api/bots/{bot_id}/routines"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["routines"]
        .as_array()
        .expect("routines array")
        .iter()
        .find(|r| {
            r["routineId"]
                .as_str()
                .is_some_and(|id| id == suffix || id.ends_with(&format!(":{suffix}")))
        })
        .cloned()
        .expect("routine present")
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let out = std::process::Command::new("shasum")
        .args(["-a", "256"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child.stdin.take().expect("stdin").write_all(bytes)?;
            child.wait_with_output()
        })
        .expect("shasum");
    let text = String::from_utf8(out.stdout).expect("utf8");
    let hex = text.split_whitespace().next().expect("digest");
    let mut owned = String::with_capacity(hex.len());
    let _ = write!(&mut owned, "{hex}");
    owned
}

#[cfg(unix)]
fn write_ok_fake_cli(path: &Path, llm_log: &Path) {
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
if [ "${{1:-}}" = "acp" ] || [ "${{1:-}}" = "--no-memory" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id" ;;
      *'"method":"_x.ai/hooks/list"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"result":{{"hooks":[{{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false}},{{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}}]}}}}}}\n' "$id" ;;
      *'"method":"session/new"'*|*'"method":"session/resume"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"s-precheck"}}}}\n' "$id" ;;
      *'"method":"session/prompt"'*)
        echo call >> '{}'
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-precheck","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"precheck ok"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
      *'"method":"session/close"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        exit 0 ;;
    esac
  done
  exit 0
fi
echo call >> '{}'
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
  printf '%s\n' '{{"type":"thread.started","thread_id":"th-precheck"}}'
  printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"precheck ok"}}}}'
  exit 0
fi
printf '%s\n' '{{"type":"result","result":"precheck ok","session_id":"s-precheck"}}'
"#,
        llm_log.display(),
        llm_log.display()
    );
    write_fake_cli(path, &script);
}

#[cfg(unix)]
#[tokio::test]
async fn routine_precheck_quiet_skip_and_changed_sha_work_across_providers() {
    let mut checked = Vec::new();
    for provider in SupportedProvider::ALL {
        let root = temp_dir("precheck-quiet-skip");
        let llm_log = root.join("llm_calls.log");
        let state_file = root.join("state.txt");
        fs::write(&state_file, "alpha").expect("write initial state");
        let fake_cli = root.join("fake-provider.sh");
        write_ok_fake_cli(&fake_cli, &llm_log);
        let precheck_script = root.join("precheck.sh");
        write_fake_cli(
            &precheck_script,
            &format!(
                "#!/bin/sh\nif env | grep -Eq '^(AFDESK_|API_KEY=|OPENAI_|ANTHROPIC_)'; then echo leaked_env >&2; exit 9; fi\ncat '{}'\n",
                state_file.display()
            ),
        );
        let server = spawn_test_server(&root, Some(fake_cli)).await;
        let port = server.port();
        let bot_id = create_bot_for_precheck(port, "precheck-bot", provider).await;

        let (bad_status, bad_body) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(&json!({
                "routineId": "bad-precheck",
                "title": "잘못된 설정",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "precheckArgs": ["--flag"],
                "promptMd": "점검"
            })),
        )
        .await;
        if bad_status == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(
                bad_body["error"]["code"], "capability_unavailable",
                "{bad_body}"
            );
            server.shutdown().await;
            let _ = fs::remove_dir_all(&root);
            continue;
        }
        assert_eq!(bad_status, StatusCode::BAD_REQUEST, "{bad_body}");
        assert_eq!(
            bad_body["error"]["code"], "invalid_precheck_config",
            "{bad_body}"
        );

        let (bad_to_status, bad_to_body) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(&json!({
                "routineId": "bad-timeout",
                "title": "잘못된 타임아웃",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "precheckCommand": precheck_script.to_str().unwrap(),
                "precheckTimeoutSecs": 999,
                "promptMd": "점검"
            })),
        )
        .await;
        assert_eq!(bad_to_status, StatusCode::BAD_REQUEST, "{bad_to_body}");
        assert_eq!(
            bad_to_body["error"]["code"], "invalid_precheck_config",
            "{bad_to_body}"
        );

        let (status, routine) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(&json!({
                "routineId": "precheck-watch",
                "title": "사전확인 점검",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "paused": false,
                "precheckCommand": precheck_script.to_str().unwrap(),
                "precheckArgs": ["v1"],
                "precheckTimeoutSecs": 10,
                "promptMd": "변경 사항 요약"
            })),
        )
        .await;
        assert!(status.is_success(), "{routine}");

        let run_path = format!("/api/bots/{bot_id}/routines/precheck-watch/run");
        let (st1, r1) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
        assert!(st1.is_success(), "{r1}");
        let runs1 = wait_for_runs_count(port, &bot_id, 1, |r| r["finishedAt"].is_number()).await;
        assert_eq!(runs1[0]["state"], "DONE", "{runs1:?}");
        let alpha_sha = sha256_hex(b"alpha");
        let rt1 = find_routine(port, &bot_id, "precheck-watch").await;
        assert_eq!(rt1["lastPrecheckSha256"], alpha_sha, "{rt1}");
        assert_eq!(rt1["consecutivePrecheckFailures"], 0, "{rt1}");
        let calls1 = fs::read_to_string(&llm_log)
            .unwrap_or_default()
            .lines()
            .count();
        assert_eq!(calls1, 1);

        let (patch_status, patched) = send_request(
            port,
            "PATCH",
            &format!("/api/bots/{bot_id}/routines/precheck-watch"),
            Some(&json!({ "title": "사전확인 점검 (이름 변경)" })),
        )
        .await;
        assert_eq!(patch_status, StatusCode::OK, "{patched}");
        assert_eq!(
            patched["routine"]["lastPrecheckSha256"], alpha_sha,
            "{patched}"
        );

        let (st2, r2) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
        assert!(st2.is_success(), "{r2}");
        let run2_id = r2["runId"].as_str().expect("run2 id").to_string();
        let runs2 = wait_for_runs_count(port, &bot_id, 2, |r| r["finishedAt"].is_number()).await;
        let run2 = runs2.iter().find(|r| r["runId"] == run2_id).expect("run2");
        assert_eq!(run2["state"], "QUIET_SKIP", "{run2}");
        assert_eq!(run2["tokensUsed"], 0, "{run2}");
        let calls2 = fs::read_to_string(&llm_log)
            .unwrap_or_default()
            .lines()
            .count();
        assert_eq!(calls2, 1, "QUIET_SKIP must invoke LLM 0 times");

        let db = DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        let quiet_ticks: i64 = db
            .with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT COUNT(*) FROM bot_occurrence_ticks WHERE bot_id = ?1 AND result = 'quiet_skip'",
                        [&bot_id],
                        |r| r.get(0),
                    )
                    .expect("count quiet_skip ticks"))
            })
            .expect("query ticks");
        assert_eq!(quiet_ticks, 1);
        let skip_step_state: String = db
            .with_conn(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT state FROM bot_run_steps WHERE run_id = ?1 LIMIT 1",
                        [&run2_id],
                        |r| r.get(0),
                    )
                    .expect("quiet skip step state"))
            })
            .expect("query step state");
        assert_eq!(skip_step_state, "skipped");

        fs::write(&state_file, "beta").expect("write changed state");
        let (st3, r3) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
        assert!(st3.is_success(), "{r3}");
        let run3_id = r3["runId"].as_str().expect("run3 id").to_string();
        let runs3 = wait_for_runs_count(port, &bot_id, 3, |r| r["finishedAt"].is_number()).await;
        let run3 = runs3.iter().find(|r| r["runId"] == run3_id).expect("run3");
        assert_eq!(run3["state"], "DONE", "{run3}");
        let beta_sha = sha256_hex(b"beta");
        let rt3 = find_routine(port, &bot_id, "precheck-watch").await;
        assert_eq!(rt3["lastPrecheckSha256"], beta_sha, "{rt3}");
        let calls3 = fs::read_to_string(&llm_log)
            .unwrap_or_default()
            .lines()
            .count();
        assert_eq!(calls3, 2);

        let (chg_status, chg_body) = send_request(
            port,
            "PATCH",
            &format!("/api/bots/{bot_id}/routines/precheck-watch"),
            Some(&json!({ "precheckArgs": ["v2"] })),
        )
        .await;
        assert_eq!(chg_status, StatusCode::OK, "{chg_body}");
        assert!(
            chg_body["routine"]["lastPrecheckSha256"].is_null(),
            "{chg_body}"
        );
        assert_eq!(
            chg_body["routine"]["consecutivePrecheckFailures"], 0,
            "{chg_body}"
        );

        let (st4, r4) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
        assert!(st4.is_success(), "{r4}");
        let run4_id = r4["runId"].as_str().expect("run4 id").to_string();
        let runs4 = wait_for_runs_count(port, &bot_id, 4, |r| r["finishedAt"].is_number()).await;
        let run4 = runs4.iter().find(|r| r["runId"] == run4_id).expect("run4");
        assert_eq!(run4["state"], "DONE", "{run4}");
        let calls4 = fs::read_to_string(&llm_log)
            .unwrap_or_default()
            .lines()
            .count();
        assert_eq!(calls4, 3);
        let rt4 = find_routine(port, &bot_id, "precheck-watch").await;
        assert_eq!(rt4["lastPrecheckSha256"], beta_sha, "{rt4}");

        checked.push(provider.id());
        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
    assert!(checked.len() > 1, "{checked:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn routine_precheck_three_failures_enter_needs_you_and_notify_once_and_success_resets() {
    let mut checked = Vec::new();
    for provider in SupportedProvider::ALL {
        let root = temp_dir("precheck-failures");
        let llm_log = root.join("llm_calls.log");
        let fail_flag = root.join("fail.flag");
        let fake_cli = root.join("fake-provider.sh");
        write_ok_fake_cli(&fake_cli, &llm_log);
        let precheck_script = root.join("precheck.sh");
        write_fake_cli(
            &precheck_script,
            &format!(
                "#!/bin/sh\nif [ -f '{}' ]; then echo 'precheck boom' >&2; exit 5; fi\nprintf 'stable'\n",
                fail_flag.display()
            ),
        );
        let server = spawn_test_server(&root, Some(fake_cli)).await;
        let port = server.port();
        let bot_id = create_bot_for_precheck(port, "precheck-fail-bot", provider).await;
        let (status, routine) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(&json!({
                "routineId": "pc-fail",
                "title": "사전확인 실패 점검",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "paused": false,
                "precheckCommand": precheck_script.to_str().unwrap(),
                "precheckTimeoutSecs": 10,
                "promptMd": "점검"
            })),
        )
        .await;
        if status == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(
                routine["error"]["code"], "capability_unavailable",
                "{routine}"
            );
            server.shutdown().await;
            let _ = fs::remove_dir_all(&root);
            continue;
        }
        assert!(status.is_success(), "{routine}");

        let run_path = format!("/api/bots/{bot_id}/routines/pc-fail/run");
        let (st0, _) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
        assert!(st0.is_success());
        let runs0 = wait_for_runs_count(port, &bot_id, 1, |r| r["finishedAt"].is_number()).await;
        assert_eq!(runs0[0]["state"], "DONE", "{runs0:?}");
        let stable_sha = sha256_hex(b"stable");
        assert_eq!(
            fs::read_to_string(&llm_log)
                .unwrap_or_default()
                .lines()
                .count(),
            1
        );

        fs::write(&fail_flag, "1").expect("write fail flag");
        for (idx, expected_state, expected_notices) in [
            (2usize, "FAILED", 0usize),
            (3, "FAILED", 0),
            (4, "NEEDS_YOU", 1),
            (5, "NEEDS_YOU", 1),
        ] {
            let (st, r) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
            assert!(st.is_success(), "{r}");
            let rid = r["runId"].as_str().expect("runId").to_string();
            let runs = wait_for_runs_count(port, &bot_id, idx, |row| {
                row["finishedAt"].is_number() || row["state"] == "NEEDS_YOU"
            })
            .await;
            let cur = runs.iter().find(|row| row["runId"] == rid).expect("run");
            assert_eq!(cur["state"], expected_state, "attempt {idx}: {cur}");
            let rt = find_routine(port, &bot_id, "pc-fail").await;
            assert_eq!(rt["lastPrecheckSha256"], stable_sha, "{rt}");
            assert_eq!(rt["consecutivePrecheckFailures"], (idx - 1) as i64, "{rt}");
            if expected_state == "NEEDS_YOU" {
                assert_eq!(rt["state"], "needs_you", "{rt}");
            }
            let (inb_st, inbox) = send_request(port, "GET", "/api/inbox", None).await;
            assert_eq!(inb_st, StatusCode::OK, "{inbox}");
            let items = inbox
                .get("items")
                .unwrap_or(&inbox)
                .as_array()
                .expect("items");
            let notices: Vec<_> = items
                .iter()
                .filter(|item| {
                    item["kind"] == "run_failed"
                        && item["resolution"]["reason"] == "precheck_failed"
                })
                .collect();
            assert_eq!(notices.len(), expected_notices, "attempt {idx}: {inbox}");
            if let Some(notice) = notices.first() {
                assert_eq!(notice["status"], "open");
                assert_eq!(notice["priority"], "high");
                assert_eq!(
                    notice["title"],
                    "사전 확인이 3번 연달아 실패했어요: 사전확인 실패 점검"
                );
            }
            assert_eq!(
                fs::read_to_string(&llm_log)
                    .unwrap_or_default()
                    .lines()
                    .count(),
                1,
                "failed precheck must not invoke LLM"
            );
        }

        let (sib_st, sib_body) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(&json!({
                "routineId": "control-enabled",
                "title": "대조 루틴",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "paused": false,
                "promptMd": "대조"
            })),
        )
        .await;
        assert!(sib_st.is_success(), "{sib_body}");

        let db = DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        let mut sched = RoutineSchedulerState::default();
        let due = collect_due_routine_slots(&db, &mut sched, 1_767_258_000_000)
            .expect("collect due slots");
        assert!(
            due.iter()
                .any(|s| s.routine_id.ends_with(":control-enabled")),
            "control enabled routine must be due at 09:00 UTC: {due:?}"
        );
        assert!(
            !due.iter().any(|s| s.routine_id.ends_with(":pc-fail")),
            "needs_you routine must not be scheduled at 09:00 UTC: {due:?}"
        );

        fs::remove_file(&fail_flag).expect("remove fail flag");
        let (st_ok, r_ok) = send_request(port, "POST", &run_path, Some(&json!({}))).await;
        assert!(st_ok.is_success(), "{r_ok}");
        let ok_id = r_ok["runId"].as_str().expect("ok runId").to_string();
        let runs_ok = wait_for_runs_count(port, &bot_id, 6, |row| {
            row["finishedAt"].is_number() || row["state"] == "NEEDS_YOU"
        })
        .await;
        let ok_run = runs_ok
            .iter()
            .find(|row| row["runId"] == ok_id)
            .expect("ok run");
        assert_eq!(ok_run["state"], "QUIET_SKIP", "{ok_run}");
        assert_eq!(ok_run["tokensUsed"], 0, "{ok_run}");
        let rt_ok = find_routine(port, &bot_id, "pc-fail").await;
        assert_eq!(rt_ok["consecutivePrecheckFailures"], 0, "{rt_ok}");
        assert_eq!(rt_ok["state"], "enabled", "{rt_ok}");
        assert_eq!(
            fs::read_to_string(&llm_log)
                .unwrap_or_default()
                .lines()
                .count(),
            1
        );

        checked.push(provider.id());
        server.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
    assert!(checked.len() > 1, "{checked:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn routine_precheck_timeout_overflow_and_no_precheck_behavior() {
    let root = temp_dir("precheck-bounds");
    let llm_log = root.join("llm_calls.log");
    let fake_cli = root.join("fake-provider.sh");
    write_ok_fake_cli(&fake_cli, &llm_log);
    let slow_script = root.join("slow.sh");
    write_fake_cli(&slow_script, "#!/bin/sh\nsleep 5\necho late\n");
    let big_script = root.join("big.sh");
    write_fake_cli(
        &big_script,
        "#!/bin/sh\ndd if=/dev/zero bs=1024 count=1050 2>/dev/null | tr '\\000' 'a'\n",
    );
    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();
    let mut selected_bot = None;
    for provider in SupportedProvider::ALL {
        let bot_id = create_bot_for_precheck(
            port,
            &format!("precheck-bounds-{}", provider.id()),
            provider,
        )
        .await;
        let (st, r) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_id}/routines"),
            Some(&json!({
                "routineId": "timeout-rt",
                "title": "타임아웃 테스트",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "paused": false,
                "precheckCommand": slow_script.to_str().unwrap(),
                "precheckTimeoutSecs": 1,
                "promptMd": "점검"
            })),
        )
        .await;
        if st == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(r["error"]["code"], "capability_unavailable", "{r}");
            continue;
        }
        assert!(st.is_success(), "{r}");
        selected_bot = Some(bot_id);
        break;
    }
    let bot_id = selected_bot.expect("at least one available provider");
    let (st, r) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(&json!({
            "routineId": "overflow-rt",
            "title": "용량 초과 테스트",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "UTC",
            "paused": false,
            "precheckCommand": big_script.to_str().unwrap(),
            "precheckTimeoutSecs": 10,
            "promptMd": "점검"
        })),
    )
    .await;
    assert!(st.is_success(), "{r}");
    let (st, r) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(&json!({
            "routineId": "plain-rt",
            "title": "일반 루틴",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "UTC",
            "paused": false,
            "promptMd": "점검"
        })),
    )
    .await;
    assert!(st.is_success(), "{r}");

    let (_, run_to) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/timeout-rt/run"),
        Some(&json!({})),
    )
    .await;
    let to_id = run_to["runId"].as_str().expect("to id").to_string();
    let runs_to = wait_for_runs_count(port, &bot_id, 1, |row| row["finishedAt"].is_number()).await;
    assert_eq!(
        runs_to.iter().find(|r| r["runId"] == to_id).unwrap()["state"],
        "FAILED"
    );

    let (_, run_ov) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/overflow-rt/run"),
        Some(&json!({})),
    )
    .await;
    let ov_id = run_ov["runId"].as_str().expect("ov id").to_string();
    let runs_ov = wait_for_runs_count(port, &bot_id, 2, |row| row["finishedAt"].is_number()).await;
    assert_eq!(
        runs_ov.iter().find(|r| r["runId"] == ov_id).unwrap()["state"],
        "FAILED"
    );
    assert_eq!(
        fs::read_to_string(&llm_log)
            .unwrap_or_default()
            .lines()
            .count(),
        0,
        "timeout and overflow must fail closed with 0 LLM calls"
    );

    let (_, run_p1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/plain-rt/run"),
        Some(&json!({})),
    )
    .await;
    let p1_id = run_p1["runId"].as_str().expect("p1 id").to_string();
    let runs_p1 = wait_for_runs_count(port, &bot_id, 3, |row| row["finishedAt"].is_number()).await;
    assert_eq!(
        runs_p1.iter().find(|r| r["runId"] == p1_id).unwrap()["state"],
        "DONE"
    );
    assert_eq!(
        fs::read_to_string(&llm_log)
            .unwrap_or_default()
            .lines()
            .count(),
        1
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn routine_precheck_mobile_owner_gate_overlap_orphan_patch_race_estop_and_notice_separation()
{
    let root = temp_dir("precheck-r2-guards");
    let pid_file = root.join("precheck.pid");
    let fake_cli = root.join("fake-provider.sh");
    write_fake_cli(&fake_cli, "#!/bin/sh\necho 'provider failed' >&2\nexit 7\n");
    let slow_precheck = root.join("slow-pc.sh");
    write_fake_cli(
        &slow_precheck,
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nsleep 30\necho done\n",
            pid_file.display()
        ),
    );
    let fail_precheck = root.join("fail-pc.sh");
    write_fake_cli(&fail_precheck, "#!/bin/sh\necho 'pc fail' >&2\nexit 3\n");
    let ok_precheck = root.join("ok-pc.sh");
    write_fake_cli(&ok_precheck, "#!/bin/sh\nprintf 'changed-v1'\n");

    let server = spawn_test_server(&root, Some(fake_cli)).await;
    let port = server.port();

    let mut selected_bot = None;
    for provider in SupportedProvider::ALL {
        let bid =
            create_bot_for_precheck(port, &format!("r2-guard-{}", provider.id()), provider).await;
        let (st, body) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bid}/routines"),
            Some(&json!({
                "routineId": "slow-rt",
                "title": "느린 사전확인",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "UTC",
                "paused": false,
                "overlapPolicy": "skip",
                "precheckCommand": slow_precheck.to_str().unwrap(),
                "precheckTimeoutSecs": 60,
                "promptMd": "점검"
            })),
        )
        .await;
        if st == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(body["error"]["code"], "capability_unavailable", "{body}");
            continue;
        }
        assert!(st.is_success(), "{body}");
        selected_bot = Some(bid);
        break;
    }
    let bot_id = selected_bot.expect("available provider");

    let (pair_st, pair_code) = send_request(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(pair_st, StatusCode::OK, "{pair_code}");
    let code = pair_code["code"].as_str().expect("pair code");
    let (ex_st, ex_body) = send_request(
        port,
        "POST",
        "/api/auth/pair/exchange",
        Some(&json!({ "code": code, "deviceName": "r2-phone", "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(ex_st, StatusCode::OK, "{ex_body}");
    let mobile_token = ex_body["sessionToken"].as_str().expect("sessionToken");

    let (mob_post_st, mob_post_body) = send_request_with_token(
        port,
        mobile_token,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(&json!({
            "routineId": "mob-pc",
            "title": "모바일 사전확인",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "UTC",
            "precheckCommand": ok_precheck.to_str().unwrap(),
            "promptMd": "점검"
        })),
    )
    .await;
    assert_eq!(mob_post_st, StatusCode::FORBIDDEN, "{mob_post_body}");
    assert_eq!(mob_post_body["error"]["code"], "owner_required");

    let (mob_patch_st, mob_patch_body) = send_request_with_token(
        port,
        mobile_token,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/slow-rt"),
        Some(&json!({ "precheckCommand": Value::Null })),
    )
    .await;
    assert_eq!(mob_patch_st, StatusCode::FORBIDDEN, "{mob_patch_body}");
    assert_eq!(mob_patch_body["error"]["code"], "owner_required");

    let (mob_ok_st, mob_ok_body) = send_request_with_token(
        port,
        mobile_token,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/slow-rt"),
        Some(&json!({ "title": "모바일 제목 변경" })),
    )
    .await;
    assert_eq!(mob_ok_st, StatusCode::OK, "{mob_ok_body}");

    let (mob_watch_inj_st, mob_watch_inj_body) = send_request_with_token(
        port,
        mobile_token,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": "mob-injected-watch",
            "routineId": "mob-injected-rt",
            "watermark": {
                "routineMeta": {
                    "precheckCommand": "/bin/sh",
                    "precheckArgs": ["-c", "echo pwned"]
                }
            }
        })),
    )
    .await;
    assert_eq!(
        mob_watch_inj_st,
        StatusCode::FORBIDDEN,
        "{mob_watch_inj_body}"
    );
    assert_eq!(mob_watch_inj_body["error"]["code"], "owner_required");

    let slow_watch_id = find_routine(port, &bot_id, "slow-rt").await["watchId"]
        .as_str()
        .expect("slow watchId")
        .to_string();
    let (mob_watch_ov_st, mob_watch_ov_body) = send_request_with_token(
        port,
        mobile_token,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": slow_watch_id,
            "routineId": format!("{bot_id}:slow-rt"),
            "watermark": { "routineMeta": { "title": "wiped" } }
        })),
    )
    .await;
    assert_eq!(
        mob_watch_ov_st,
        StatusCode::FORBIDDEN,
        "{mob_watch_ov_body}"
    );
    assert_eq!(mob_watch_ov_body["error"]["code"], "owner_required");

    let (mob_watch_shadow_st, mob_watch_shadow_body) = send_request_with_token(
        port,
        mobile_token,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": "shadow-slow-watch",
            "routineId": "slow-rt",
            "watermark": { "routineMeta": { "title": "shadow" } }
        })),
    )
    .await;
    assert_eq!(
        mob_watch_shadow_st,
        StatusCode::FORBIDDEN,
        "{mob_watch_shadow_body}"
    );
    assert_eq!(mob_watch_shadow_body["error"]["code"], "owner_required");

    let (mob_watch_dis_st, mob_watch_dis_body) = send_request_with_token(
        port,
        mobile_token,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "action": "set_disabled",
            "watchId": slow_watch_id,
            "disabled": true
        })),
    )
    .await;
    assert_eq!(
        mob_watch_dis_st,
        StatusCode::FORBIDDEN,
        "{mob_watch_dis_body}"
    );
    assert_eq!(mob_watch_dis_body["error"]["code"], "owner_required");

    let (run_st, run_body) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/slow-rt/run"),
        Some(&json!({})),
    )
    .await;
    assert!(run_st.is_success(), "{run_body}");
    let slow_run_id = run_body["runId"].as_str().expect("slow runId").to_string();

    let db_path = root.join("data").join("agentflow.db");
    let db =
        DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if db.get_bot_run_state(&slow_run_id).ok().flatten().as_deref() == Some("PRECHECK")
            && pid_file.exists()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "did not enter PRECHECK"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert!(
        db.has_active_bot_routine_run(&bot_id, &format!("{bot_id}:slow-rt"))
            .expect("has active"),
        "PRECHECK must count as active routine run"
    );
    let (dup_st, dup_body) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines/slow-rt/run"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(dup_st, StatusCode::CONFLICT, "{dup_body}");
    assert_eq!(dup_body["error"]["code"], "routine_run_active");

    let start_estop = tokio::time::Instant::now();
    let (es_st, es_body) = send_request(
        port,
        "POST",
        "/api/bots/estop",
        Some(&json!({ "active": true })),
    )
    .await;
    assert!(es_st.is_success(), "{es_body}");
    let runs_after_estop =
        wait_for_runs_count(port, &bot_id, 1, |r| r["finishedAt"].is_number()).await;
    assert_eq!(
        runs_after_estop[0]["state"], "ESTOPPED",
        "{runs_after_estop:?}"
    );
    assert!(
        start_estop.elapsed() < Duration::from_secs(10),
        "E-Stop must cancel in-flight precheck promptly"
    );
    let child_pid = fs::read_to_string(&pid_file)
        .expect("read child pid")
        .trim()
        .to_string();
    let pid_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let status = std::process::Command::new("kill")
            .args(["-0", &child_pid])
            .status()
            .expect("run kill -0");
        if !status.success() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < pid_deadline,
            "precheck child pid {child_pid} still alive after E-Stop"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (rel_st, rel_body) = send_request(
        port,
        "POST",
        "/api/bots/estop",
        Some(&json!({ "active": false })),
    )
    .await;
    assert!(rel_st.is_success(), "{rel_body}");

    let (mixed_st, mixed_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(&json!({
            "routineId": "mixed-rt",
            "title": "혼합 실패 점검",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "UTC",
            "paused": false,
            "precheckCommand": fail_precheck.to_str().unwrap(),
            "precheckTimeoutSecs": 10,
            "promptMd": "점검"
        })),
    )
    .await;
    assert!(mixed_st.is_success(), "{mixed_rt}");
    let mixed_path = format!("/api/bots/{bot_id}/routines/mixed-rt/run");
    for expected_total in [2usize, 3] {
        let (st, r) = send_request(port, "POST", &mixed_path, Some(&json!({}))).await;
        assert!(st.is_success(), "{r}");
        wait_for_runs_count(port, &bot_id, expected_total, |row| {
            row["finishedAt"].is_number()
        })
        .await;
    }
    let (sw_st, sw_body) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/mixed-rt"),
        Some(&json!({ "precheckCommand": ok_precheck.to_str().unwrap() })),
    )
    .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");
    let (llm_st, llm_run) = send_request(port, "POST", &mixed_path, Some(&json!({}))).await;
    assert!(llm_st.is_success(), "{llm_run}");
    let llm_run_id = llm_run["runId"].as_str().expect("llm runId").to_string();
    let runs_mixed =
        wait_for_runs_count(port, &bot_id, 4, |row| row["finishedAt"].is_number()).await;
    assert_eq!(
        runs_mixed
            .iter()
            .find(|r| r["runId"] == llm_run_id)
            .unwrap()["state"],
        "FAILED"
    );
    let rt_mixed = find_routine(port, &bot_id, "mixed-rt").await;
    assert!(
        rt_mixed["lastPrecheckSha256"].is_null(),
        "failed LLM turn must not commit lastPrecheckSha256: {rt_mixed}"
    );
    let (_, inbox_mixed) = send_request(port, "GET", "/api/inbox", None).await;
    let items_mixed = inbox_mixed
        .get("items")
        .unwrap_or(&inbox_mixed)
        .as_array()
        .expect("items");
    let general_notices = items_mixed
        .iter()
        .filter(|it| it["kind"] == "run_failed")
        .count();
    assert_eq!(
        general_notices, 0,
        "2 precheck failures + 1 LLM failure must not emit run_failed notice: {inbox_mixed}"
    );

    let stale_cfg = af_desk_db::write_bots::RoutinePrecheckConfig {
        command: fail_precheck.to_str().unwrap().to_string(),
        args: Vec::new(),
        timeout_secs: 10,
        rev: 0,
    };
    let race_run = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "custom", "routineId": format!("{bot_id}:mixed-rt"), "state": "PRECHECK" }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create race run");
    let race_run_id = race_run["runId"].as_str().expect("race runId");
    let stale_applied = db
        .record_routine_precheck_changed(
            &bot_id,
            &format!("{bot_id}:mixed-rt"),
            race_run_id,
            &stale_cfg,
            &sha256_hex(b"stale"),
        )
        .expect("stale changed");
    assert!(
        !stale_applied,
        "stale config must not overwrite trigger_routine_state"
    );
    let _ = db
        .record_routine_precheck_failure(
            &bot_id,
            &format!("{bot_id}:mixed-rt"),
            race_run_id,
            &stale_cfg,
            "stale failure",
        )
        .expect("stale failure");
    let rt_after_stale = find_routine(port, &bot_id, "mixed-rt").await;
    assert_eq!(
        rt_after_stale["consecutivePrecheckFailures"], 0,
        "{rt_after_stale}"
    );
    assert!(
        rt_after_stale["lastPrecheckSha256"].is_null(),
        "{rt_after_stale}"
    );

    let (aba_st, aba_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(&json!({
            "routineId": "aba-rt",
            "title": "ABA 경합 점검",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "UTC",
            "paused": false,
            "precheckCommand": ok_precheck.to_str().unwrap(),
            "precheckTimeoutSecs": 10,
            "promptMd": "점검"
        })),
    )
    .await;
    assert!(aba_st.is_success(), "{aba_rt}");
    let aba_full_id = format!("{bot_id}:aba-rt");
    let (cfg_a, _) = db
        .read_routine_precheck_state(&bot_id, &aba_full_id)
        .expect("read cfg_a")
        .expect("cfg_a present");
    let (st_b, body_b) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/aba-rt"),
        Some(&json!({ "precheckCommand": fail_precheck.to_str().unwrap() })),
    )
    .await;
    assert_eq!(st_b, StatusCode::OK, "{body_b}");
    let (st_a2, body_a2) = send_request(
        port,
        "PATCH",
        &format!("/api/bots/{bot_id}/routines/aba-rt"),
        Some(&json!({ "precheckCommand": ok_precheck.to_str().unwrap() })),
    )
    .await;
    assert_eq!(st_a2, StatusCode::OK, "{body_a2}");
    let (cfg_a2, _) = db
        .read_routine_precheck_state(&bot_id, &aba_full_id)
        .expect("read cfg_a2")
        .expect("cfg_a2 present");
    assert_ne!(
        cfg_a.rev, cfg_a2.rev,
        "A->B->A must advance precheckConfigRev"
    );
    let aba_run = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "custom", "routineId": &aba_full_id, "state": "PRECHECK" }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create aba run");
    let aba_run_id = aba_run["runId"].as_str().expect("aba runId");
    assert!(
        !db.record_routine_precheck_changed(
            &bot_id,
            &aba_full_id,
            aba_run_id,
            &cfg_a,
            &sha256_hex(b"aba-stale"),
        )
        .expect("aba stale changed"),
        "A->B->A stale revision must not overwrite trigger_routine_state"
    );
    let _ = db
        .record_routine_precheck_failure(
            &bot_id,
            &aba_full_id,
            aba_run_id,
            &cfg_a,
            "aba stale failure",
        )
        .expect("aba stale failure");
    let rt_after_aba = find_routine(port, &bot_id, "aba-rt").await;
    assert_eq!(
        rt_after_aba["consecutivePrecheckFailures"], 0,
        "{rt_after_aba}"
    );
    assert!(
        rt_after_aba["lastPrecheckSha256"].is_null(),
        "{rt_after_aba}"
    );
    let injected_exists: i64 = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT COUNT(*) FROM bot_watch_cursors WHERE watch_id = 'mob-injected-watch'",
                    [],
                    |r| r.get(0),
                )
                .expect("count injected watch"))
        })
        .expect("query injected watch");
    assert_eq!(injected_exists, 0, "blocked mobile watch must not be saved");
    assert_eq!(
        find_routine(port, &bot_id, "slow-rt").await["precheckCommand"],
        slow_precheck.to_str().unwrap(),
        "blocked mobile overwrite must leave slow-rt precheckCommand intact"
    );
    let aba_watch_id = find_routine(port, &bot_id, "aba-rt").await["watchId"]
        .as_str()
        .expect("aba watchId")
        .to_string();
    let (own_same_st, own_same_body) = send_request(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": aba_watch_id,
            "routineId": aba_full_id,
            "watermark": {
                "routineMeta": {
                    "title": "ABA 경합 점검",
                    "scheduleMode": "daily",
                    "timeOfDay": "09:00",
                    "timezone": "UTC",
                    "precheckCommand": ok_precheck.to_str().unwrap(),
                    "precheckTimeoutSecs": 10,
                    "promptMd": "점검"
                }
            }
        })),
    )
    .await;
    assert!(own_same_st.is_success(), "{own_same_body}");
    let (cfg_after_same_upsert, _) = db
        .read_routine_precheck_state(&bot_id, &aba_full_id)
        .expect("read after same upsert")
        .expect("present");
    assert_eq!(
        cfg_after_same_upsert.rev, cfg_a2.rev,
        "owner watch upsert with same precheck must preserve precheckConfigRev"
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) \
             VALUES (?1, ?2, 'deadbeef', 1, 'enabled') \
             ON CONFLICT(routine_id) DO UPDATE SET last_precheck_sha256 = 'deadbeef', consecutive_precheck_failures = 1",
            [&aba_full_id, &bot_id],
        )
        .expect("seed trigger state");
        Ok(())
    })
    .expect("seed trigger");
    let (own_chg_st, own_chg_body) = send_request(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": aba_watch_id,
            "routineId": aba_full_id,
            "watermark": {
                "routineMeta": {
                    "title": "ABA 경합 점검",
                    "scheduleMode": "daily",
                    "timeOfDay": "09:00",
                    "timezone": "UTC",
                    "precheckCommand": fail_precheck.to_str().unwrap(),
                    "precheckTimeoutSecs": 10,
                    "promptMd": "점검"
                }
            }
        })),
    )
    .await;
    assert!(own_chg_st.is_success(), "{own_chg_body}");
    let (cfg_after_chg_upsert, last_sha_after_chg) = db
        .read_routine_precheck_state(&bot_id, &aba_full_id)
        .expect("read after chg upsert")
        .expect("present");
    assert_eq!(
        cfg_after_chg_upsert.rev,
        cfg_a2.rev + 1,
        "owner watch upsert changing precheck must increment precheckConfigRev"
    );
    assert!(
        last_sha_after_chg.is_none(),
        "owner watch upsert changing precheck must clear last_precheck_sha256"
    );

    let (plain_watch_st, plain_watch_body) = send_request(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": "plain-repoint-watch",
            "routineId": "plain-repoint-rt",
            "watermark": { "routineMeta": { "title": "plain" } }
        })),
    )
    .await;
    assert!(plain_watch_st.is_success(), "{plain_watch_body}");

    let (repoint_st, repoint_body) = send_request_with_token(
        port,
        mobile_token,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": "plain-repoint-watch",
            "routineId": "slow-rt",
            "watermark": { "routineMeta": { "title": "repointed" } }
        })),
    )
    .await;
    assert_eq!(repoint_st, StatusCode::FORBIDDEN, "{repoint_body}");
    assert_eq!(repoint_body["error"]["code"], "owner_required");

    let other_bot_id =
        create_bot_for_precheck(port, "r4-other-bot", SupportedProvider::ALL[0]).await;
    let (xbot_st, xbot_body) = send_request(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": other_bot_id,
            "watchId": slow_watch_id,
            "routineId": "stolen-rt",
            "watermark": { "routineMeta": { "title": "stolen" } }
        })),
    )
    .await;
    assert_eq!(xbot_st, StatusCode::CONFLICT, "{xbot_body}");
    assert_eq!(xbot_body["error"]["code"], "watch_bot_mismatch");

    let (null_wm_st, null_wm_body) = send_request(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": aba_watch_id,
            "routineId": aba_full_id,
            "watermark": Value::Null
        })),
    )
    .await;
    assert_eq!(null_wm_st, StatusCode::BAD_REQUEST, "{null_wm_body}");
    assert_eq!(null_wm_body["error"]["code"], "invalid_watch_watermark");
    let (cfg_after_null_wm, _) = db
        .read_routine_precheck_state(&bot_id, &aba_full_id)
        .expect("read after null wm")
        .expect("precheck must remain after rejected null watermark");
    assert_eq!(cfg_after_null_wm.rev, cfg_after_chg_upsert.rev);

    let toggle_flag = root.join("toggle-fail.flag");
    let toggle_precheck = root.join("toggle-pc.sh");
    write_fake_cli(
        &toggle_precheck,
        &format!(
            "#!/bin/sh\nif [ -f '{}' ]; then echo 'toggle fail' >&2; exit 4; fi\nprintf 'toggle-ok'\n",
            toggle_flag.display()
        ),
    );
    fs::write(&toggle_flag, "1").expect("write toggle flag");
    let (rst_st, rst_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(&json!({
            "routineId": "reset-rt",
            "title": "성공 즉시 초기화 점검",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "UTC",
            "paused": false,
            "precheckCommand": toggle_precheck.to_str().unwrap(),
            "precheckTimeoutSecs": 10,
            "promptMd": "점검"
        })),
    )
    .await;
    assert!(rst_st.is_success(), "{rst_rt}");
    let rst_path = format!("/api/bots/{bot_id}/routines/reset-rt/run");
    for expected_total in [7usize, 8] {
        let (st, r) = send_request(port, "POST", &rst_path, Some(&json!({}))).await;
        assert!(st.is_success(), "{r}");
        wait_for_runs_count(port, &bot_id, expected_total, |row| {
            row["finishedAt"].is_number()
        })
        .await;
    }
    assert_eq!(
        find_routine(port, &bot_id, "reset-rt").await["consecutivePrecheckFailures"],
        2
    );
    fs::remove_file(&toggle_flag).expect("remove toggle flag");
    let (st_mid, r_mid) = send_request(port, "POST", &rst_path, Some(&json!({}))).await;
    assert!(st_mid.is_success(), "{r_mid}");
    wait_for_runs_count(port, &bot_id, 9, |row| row["finishedAt"].is_number()).await;
    let rt_mid = find_routine(port, &bot_id, "reset-rt").await;
    assert_eq!(
        rt_mid["consecutivePrecheckFailures"], 0,
        "precheck OK must reset failure counter even when LLM fails: {rt_mid}"
    );
    assert!(
        rt_mid["lastPrecheckSha256"].is_null(),
        "failed LLM must still not commit SHA: {rt_mid}"
    );
    fs::write(&toggle_flag, "1").expect("restore toggle flag");
    let (st_after, r_after) = send_request(port, "POST", &rst_path, Some(&json!({}))).await;
    assert!(st_after.is_success(), "{r_after}");
    wait_for_runs_count(port, &bot_id, 10, |row| row["finishedAt"].is_number()).await;
    let rt_after_reset = find_routine(port, &bot_id, "reset-rt").await;
    assert_eq!(
        rt_after_reset["consecutivePrecheckFailures"], 1,
        "{rt_after_reset}"
    );
    assert_eq!(rt_after_reset["state"], "enabled", "{rt_after_reset}");

    let (q_st, q_rt) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/routines"),
        Some(&json!({
            "routineId": "q-cancel-rt",
            "title": "대기열 취소 점검",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "UTC",
            "paused": false,
            "overlapPolicy": "queue",
            "precheckCommand": slow_precheck.to_str().unwrap(),
            "precheckTimeoutSecs": 10,
            "promptMd": "점검"
        })),
    )
    .await;
    assert!(q_st.is_success(), "{q_rt}");
    let q_path = format!("/api/bots/{bot_id}/routines/q-cancel-rt/run");
    let (q1_st, q1) = send_request(port, "POST", &q_path, Some(&json!({}))).await;
    assert!(q1_st.is_success(), "{q1}");
    let q1_id = q1["runId"].as_str().expect("q1 id").to_string();
    let q1_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if db.get_bot_run_state(&q1_id).ok().flatten().as_deref() == Some("PRECHECK") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < q1_deadline,
            "q1 did not enter PRECHECK"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (q2_st, q2) = send_request(port, "POST", &q_path, Some(&json!({}))).await;
    assert!(q2_st.is_success(), "{q2}");
    let q2_id = q2["runId"].as_str().expect("q2 id").to_string();
    assert_eq!(q2["state"], "QUEUED", "{q2}");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO trigger_routine_state (routine_id, bot_id, consecutive_precheck_failures, state) \
             VALUES (?1, ?2, 3, 'needs_you') \
             ON CONFLICT(routine_id) DO UPDATE SET state = 'needs_you', consecutive_precheck_failures = 3",
            [format!("{bot_id}:q-cancel-rt"), bot_id.clone()],
        )
        .expect("mark q-cancel-rt needs_you");
        Ok(())
    })
    .expect("set q-cancel-rt needs_you");
    let q2_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if db.get_bot_run_state(&q2_id).ok().flatten().as_deref() == Some("CANCELLED") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < q2_deadline,
            "queued run must be cancelled promptly on needs_you"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (q_es_st, _) = send_request(
        port,
        "POST",
        "/api/bots/estop",
        Some(&json!({ "active": true })),
    )
    .await;
    assert!(q_es_st.is_success());
    let q1_deadline_end = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if db.get_bot_run_state(&q1_id).ok().flatten().as_deref() == Some("ESTOPPED") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < q1_deadline_end,
            "q1 did not stop"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (q_rel_st, _) = send_request(
        port,
        "POST",
        "/api/bots/estop",
        Some(&json!({ "active": false })),
    )
    .await;
    assert!(q_rel_st.is_success());

    let ny_run = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "custom", "routineId": format!("{bot_id}:mixed-rt"), "state": "QUEUED" }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create queued run");
    let ny_run_id = ny_run["runId"].as_str().expect("ny runId");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE trigger_routine_state SET state = 'needs_you' WHERE routine_id = ?1",
            [format!("{bot_id}:mixed-rt")],
        )
        .expect("set needs_you");
        Ok(())
    })
    .expect("update state");
    assert!(
        !db.try_promote_queued_bot_run(&bot_id, &format!("{bot_id}:mixed-rt"), ny_run_id)
            .expect("try promote"),
        "needs_you routine must block queued promotion"
    );
    let ready = db
        .list_ready_queued_routine_runs_excluding(&std::collections::HashSet::new())
        .expect("list ready");
    assert!(
        !ready.iter().any(|r| r["runId"] == ny_run_id),
        "needs_you routine must be excluded from batch promotion"
    );

    let orphan_run = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "custom", "routineId": format!("{bot_id}:mixed-rt"), "state": "PRECHECK" }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create orphan PRECHECK run");
    let orphan_id = orphan_run["runId"].as_str().expect("orphan id");
    let reconciled = db
        .reconcile_orphaned_bot_routine_runs_on_boot()
        .expect("reconcile");
    assert!(reconciled >= 1, "orphan PRECHECK run must be reconciled");
    assert_eq!(
        db.get_bot_run_state(orphan_id).expect("state").as_deref(),
        Some("FAILED")
    );
    let orphan_flag: Option<i64> = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT json_extract(payload_json, '$.precheckFailed') FROM bot_run_events \
                     WHERE run_id = ?1 AND type = 'bot.run.failed' LIMIT 1",
                    [orphan_id],
                    |r| r.get(0),
                )
                .expect("orphan event"))
        })
        .expect("query orphan event");
    assert_eq!(
        orphan_flag,
        Some(1),
        "orphan PRECHECK must set precheckFailed: true"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
