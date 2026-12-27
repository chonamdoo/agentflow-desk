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
