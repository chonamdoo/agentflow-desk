#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::write::AutomationRunSpec;
use af_desk_db::write_sessions::TurnEffortPatch;
use af_desk_server::automation_engine::{
    AutomationRuntime, AutomationSchedulerState, build_automation_list_response,
    dispatch_automation_event, run_automation_scheduler_tick,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::power_gate::{FakePowerStateProvider, PowerGate, PowerStateProvider};
use af_desk_server::routes_batch3::ActiveTurnHandle;
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const TOKEN: &str = "auto-e2e-token-0123456789abcdef0123456789";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-auto-e2e-{label}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn send_req(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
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
    let payload = body
        .map(|v| serde_json::to_vec(v).expect("json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(hyper::body::Bytes::from(payload)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn start_test_server(
    label: &str,
) -> (
    PathBuf,
    u16,
    Arc<ServerState>,
    tokio::task::JoinHandle<()>,
    String,
) {
    let root = unique_temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo dir");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TOKEN.to_string(),
        version: "0.7.10-auto".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: format!("inst-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: None,
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    let (st, proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "name": "AutoProj", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();
    (root, port, state, srv_task, pid)
}

#[tokio::test]
async fn g05_automations_engine_run_pause_cron_event_and_list_response_e2e() {
    let (root, port, state, srv_task, pid) = start_test_server("g05-full").await;

    let (st, bad_cron) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Bad Cron",
            "trigger": { "type": "cron", "cron": "not a cron" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_cron}");
    assert_eq!(bad_cron["error"]["code"], "invalid_request");

    let (st, cron_auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Imported Daily Check",
            "description": "Check repo health",
            "enabled": true,
            "trigger": { "type": "cron", "cron": "* * * * *" },
            "action": { "type": "prompt", "prompt": "Summarize git status" },
            "target": { "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{cron_auto}");
    let cron_auto_id = cron_auto["id"].as_str().expect("cron id").to_string();

    let (st, event_auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Imported Issue Triage",
            "enabled": true,
            "trigger": { "type": "event", "event": "github.issue.opened" },
            "action": { "type": "prompt", "prompt": "Triage opened issue" },
            "target": { "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{event_auto}");
    let event_auto_id = event_auto["id"].as_str().expect("event id").to_string();

    let db = state.db.as_ref().expect("db");
    let (active_count, list_items) =
        build_automation_list_response(db).expect("list response builder");
    assert_eq!(active_count, 2);
    assert_eq!(list_items.len(), 2);
    assert_eq!(list_items[0]["automation"]["source"], "database");
    assert_eq!(list_items[0]["automation"]["trigger"]["type"], "cron");
    assert_eq!(
        list_items[0]["automation"]["trigger"]["expression"],
        "* * * * *"
    );
    assert_eq!(
        list_items[0]["automation"]["action"]["type"],
        "start_session"
    );

    let (st, manual_run) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_auto_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{manual_run}");
    assert_eq!(manual_run["status"], "started");
    assert_eq!(manual_run["run"]["status"], "running");
    assert_eq!(manual_run["run"]["triggeredBy"], "manual");
    let manual_run_id = manual_run["run"]["id"]
        .as_str()
        .expect("run id")
        .to_string();
    let manual_sid = manual_run["sessionId"].as_str().expect("sid").to_string();
    assert_eq!(manual_run["run"]["sessionId"], manual_sid);

    let created_sess = db.get_session(&manual_sid).expect("session in db");
    assert_eq!(created_sess.project_id.as_deref(), Some(pid.as_str()));
    let items = db.list_items(&manual_sid).expect("session items");
    assert!(
        items
            .iter()
            .any(|it| it.item.get("kind").and_then(Value::as_str) == Some("user_message"))
    );

    let (st, cancelled) = send_req(
        port,
        "POST",
        &format!("/api/automations/runs/{manual_run_id}/cancel"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");

    let (st, _) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_auto_id}/pause"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, paused_err) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_auto_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{paused_err}");
    assert_eq!(paused_err["error"]["code"], "automation_paused");

    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let awake_provider = FakePowerStateProvider::new(false, true, 1);
    let awake_gate =
        PowerGate::from_provider(Arc::clone(&awake_provider) as Arc<dyn PowerStateProvider>);
    let base_ms: i64 = 1_765_100_400_000;
    let mut sched = AutomationSchedulerState::new(base_ms);

    let paused_runs =
        run_automation_scheduler_tick(&runtime, &awake_gate, &mut sched, base_ms + 60_000).await;
    assert!(paused_runs.is_empty(), "paused cron must not fire");

    let (st, _) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_auto_id}/resume"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}/automations/settings"),
        Some(&json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, proj_paused_err) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_auto_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{proj_paused_err}");
    assert_eq!(proj_paused_err["error"]["code"], "automation_paused");

    let (st, paused_ev) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "github.issue.opened",
            "projectId": pid,
            "payload": { "issue": 99 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{paused_ev}");
    assert_eq!(paused_ev["count"], 0);

    let (st, _) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}/automations/settings"),
        Some(&json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let cron_runs =
        run_automation_scheduler_tick(&runtime, &awake_gate, &mut sched, base_ms + 120_000).await;
    assert_eq!(cron_runs.len(), 1);
    assert_eq!(cron_runs[0].automation_id, cron_auto_id);
    assert_eq!(cron_runs[0].triggered_by, "cron");

    let mut dup_sched = AutomationSchedulerState::new(base_ms + 60_000);
    let dup_runs =
        run_automation_scheduler_tick(&runtime, &awake_gate, &mut dup_sched, base_ms + 120_000)
            .await;
    assert!(dup_runs.is_empty());

    let (st, _) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_auto_id}/skip-next"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let skipped_runs =
        run_automation_scheduler_tick(&runtime, &awake_gate, &mut sched, base_ms + 180_000).await;
    assert_eq!(skipped_runs.len(), 1);
    assert_eq!(skipped_runs[0].status, "skipped");
    assert_eq!(skipped_runs[0].skip_reason.as_deref(), Some("skip_next"));

    let dark_provider = FakePowerStateProvider::new(true, true, 2);
    let dark_gate =
        PowerGate::from_provider(Arc::clone(&dark_provider) as Arc<dyn PowerStateProvider>);
    let gated_runs =
        run_automation_scheduler_tick(&runtime, &dark_gate, &mut sched, base_ms + 240_000).await;
    assert!(gated_runs.is_empty());

    let (st, ev_resp) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "github.issue.opened",
            "projectId": pid,
            "payload": { "issueNumber": 123 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ev_resp}");
    assert_eq!(ev_resp["count"], 1);
    assert_eq!(ev_resp["runs"][0]["automationId"], event_auto_id);
    let ev_sid = ev_resp["runs"][0]["sessionId"]
        .as_str()
        .expect("ev_sid")
        .to_string();
    assert!(db.is_automation_run_session(&ev_sid).expect("owned"));

    let ev_run_id = ev_resp["runs"][0]["id"]
        .as_str()
        .expect("ev_run_id")
        .to_string();
    state.batch4_state.publish_event(
        999_001,
        "agent.turn.completed",
        None,
        Some(ev_sid.clone()),
        json!({ "sessionId": ev_sid }),
    );
    let mut completed = false;
    for _ in 0..40 {
        if let Ok(r) = db.get_automation_run(&ev_run_id)
            && r.status == "completed"
            && r.finished_at.is_some()
        {
            completed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(completed);

    let (st, fail_run) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_auto_id}/run"),
        Some(&json!({ "projectId": pid, "conflict": { "resolution": "force", "reason": "test failure watcher" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{fail_run}");
    assert_eq!(fail_run["status"], "started");
    let fail_run_id = fail_run["run"]["id"]
        .as_str()
        .expect("fail run id")
        .to_string();
    let fail_sid = fail_run["sessionId"]
        .as_str()
        .expect("fail sid")
        .to_string();
    state.batch4_state.publish_event(
        999_002,
        "agent.turn.failed",
        None,
        Some(fail_sid.clone()),
        json!({ "sessionId": fail_sid, "error": { "message": "boom" } }),
    );
    let mut failed = false;
    for _ in 0..40 {
        if let Ok(r) = db.get_automation_run(&fail_run_id)
            && r.status == "failed"
            && r.finished_at.is_some()
        {
            failed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(failed);

    for internal_ev in ["session.created", "session.updated", "agent.turn.completed"] {
        let (st, _) = send_req(
            port,
            "POST",
            "/api/automations",
            Some(&json!({
                "name": format!("LoopGuard {internal_ev}"),
                "enabled": true,
                "trigger": { "type": "event", "event": internal_ev },
                "action": { "type": "prompt", "prompt": "must never recurse" },
                "target": { "projectId": pid }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let rec = dispatch_automation_event(&runtime, internal_ev, Some(&pid), &json!({})).await;
        assert!(rec.is_empty());
    }

    let (st, untargeted) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Untargeted Cron",
            "enabled": true,
            "trigger": { "type": "cron", "cron": "* * * * *" },
            "action": { "type": "prompt", "prompt": "check default project" },
            "target": {}
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let untargeted_id = untargeted["id"].as_str().expect("uid").to_string();
    let (st, _) = send_req(
        port,
        "POST",
        &format!("/api/automations/{untargeted_id}/skip-next"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let untargeted_runs =
        run_automation_scheduler_tick(&runtime, &awake_gate, &mut sched, base_ms + 300_000).await;
    let skipped_untargeted = untargeted_runs
        .iter()
        .find(|r| r.automation_id == untargeted_id)
        .expect("untargeted cron run");
    assert_eq!(skipped_untargeted.status, "skipped");
    assert_eq!(skipped_untargeted.skip_reason.as_deref(), Some("skip_next"));

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_manual_overlap_conflict_and_cancel_stops_session_turn_regression() {
    let (root, port, state, srv_task, pid) = start_test_server("conflict-cancel").await;
    let (st, auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Overlap Guarded",
            "enabled": true,
            "workKey": "automation:overlap-guarded",
            "trigger": { "type": "manual" },
            "action": { "type": "start_session", "prompt": "Do work" },
            "target": { "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{auto}");
    let auto_id = auto["id"].as_str().expect("auto_id").to_string();

    let db = state.db.as_ref().expect("db");
    let (sess1, _) = db
        .create_session(&json!({
            "title": "[자동화] Overlap Guarded",
            "provider": "claude",
            "projectId": pid
        }))
        .expect("sess1");
    let run1 = db
        .create_automation_run_with_details(AutomationRunSpec {
            automation_id: &auto_id,
            project_id: Some(&pid),
            triggered_by: "manual",
            status: "running",
            session_id: Some(&sess1.id),
            skip_reason: None,
            work_key_override: None,
        })
        .expect("run1");
    let turn_val = db
        .append_session_turn_with_model(
            &sess1.id,
            "message",
            &json!({ "text": "Do work", "clientMessageId": "seeded-1" }),
            None,
            &TurnEffortPatch::default(),
        )
        .expect("turn1");
    let turn1_id = turn_val["turnId"].as_str().expect("turn1_id").to_string();
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    {
        let mut guard = state.batch3_state.active_turns.lock().expect("lock");
        guard.insert(
            sess1.id.clone(),
            ActiveTurnHandle {
                turn_id: turn1_id,
                cancel_tx,
            },
        );
    }

    let (st, conflict) = send_req(
        port,
        "POST",
        &format!("/api/automations/{auto_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["status"], "conflict");
    assert_eq!(conflict["existing"][0]["id"], run1.id);
    assert_eq!(conflict["existing"][0]["sessionId"], sess1.id);
    assert_eq!(db.list_scheduled_runs(50).expect("runs").len(), 1);
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .expect("sessions")
            .len(),
        1
    );

    let (st, skipped) = send_req(
        port,
        "POST",
        &format!("/api/automations/{auto_id}/run"),
        Some(&json!({ "projectId": pid, "conflict": { "resolution": "skip" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{skipped}");
    assert_eq!(skipped["status"], "skipped");
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .expect("sessions")
            .len(),
        1
    );

    let (st, cancelled) = send_req(
        port,
        "POST",
        &format!("/api/automations/runs/{}/cancel", run1.id),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    assert!(cancel_rx.try_recv().is_ok());

    let (st, snap) = send_req(
        port,
        "GET",
        &format!("/api/sessions/{}/snapshot", sess1.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(snap["session"]["status"], "stopped");
    let turns = snap["turns"].as_array().expect("turns");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["status"], "interrupted");
    assert!(turns[0]["completedAt"].is_string());

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_cron_overlap_skips_and_event_filter_placeholders_regression() {
    let (root, port, state, srv_task, pid) = start_test_server("cron-event-reg").await;
    let db = state.db.as_ref().expect("db");

    let (st, cron_auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Overlap Cron",
            "enabled": true,
            "workKey": "automation:overlap-cron",
            "trigger": { "type": "cron", "expression": "* * * * *" },
            "action": { "type": "start_session", "prompt": "Run periodic sweep" },
            "target": { "type": "project", "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{cron_auto}");
    let cron_id = cron_auto["id"].as_str().expect("cron id").to_string();

    let (st, manual_resp) = send_req(
        port,
        "POST",
        &format!("/api/automations/{cron_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{manual_resp}");
    assert_eq!(manual_resp["status"], "started");
    assert_eq!(manual_resp["run"]["status"], "running");
    let sessions_before = db
        .list_sessions(Some(&pid), None, None, false)
        .expect("sessions")
        .len();
    assert_eq!(sessions_before, 1);

    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let awake_provider = FakePowerStateProvider::new(false, true, 1);
    let awake_gate =
        PowerGate::from_provider(Arc::clone(&awake_provider) as Arc<dyn PowerStateProvider>);
    let base_ms: i64 = 1_765_200_000_000;
    let mut sched = AutomationSchedulerState::new(base_ms);
    let cron_runs =
        run_automation_scheduler_tick(&runtime, &awake_gate, &mut sched, base_ms + 60_000).await;
    assert_eq!(cron_runs.len(), 1);
    assert_eq!(cron_runs[0].automation_id, cron_id);
    assert_eq!(cron_runs[0].triggered_by, "cron");
    assert_eq!(cron_runs[0].status, "skipped");
    assert_eq!(cron_runs[0].skip_reason.as_deref(), Some("overlap"));
    assert!(cron_runs[0].session_id.is_none());
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .expect("sessions after overlap")
            .len(),
        1
    );

    let (st, ev_auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Bug Triage",
            "enabled": true,
            "trigger": {
                "type": "event",
                "event": "issue.opened",
                "filter": { "labels": ["bug"] }
            },
            "action": {
                "type": "start_session",
                "prompt": "Investigate issue #{{issue.number}}: {{issue.title}}"
            },
            "target": { "type": "project", "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ev_auto}");
    let ev_id = ev_auto["id"].as_str().expect("ev id").to_string();

    let (st, rejected) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "issue.opened",
            "projectId": pid,
            "payload": {
                "labels": ["documentation"],
                "issue": { "number": 41, "title": "Update README" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["count"], 0);
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .expect("sessions after filtered event")
            .len(),
        1
    );

    let (st, matched) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "issue.opened",
            "projectId": pid,
            "payload": {
                "labels": ["bug"],
                "issue": { "number": 42, "title": "Fix crash on startup" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{matched}");
    assert_eq!(matched["count"], 1);
    assert_eq!(matched["runs"][0]["automationId"], ev_id);
    let ev_sid = matched["runs"][0]["sessionId"]
        .as_str()
        .expect("ev_sid")
        .to_string();
    let items = db.list_items(&ev_sid).expect("items");
    let prompt_text = items
        .iter()
        .find_map(|it| {
            (it.item.get("kind").and_then(Value::as_str) == Some("user_message"))
                .then(|| it.item.pointer("/input/text").and_then(Value::as_str))
                .flatten()
        })
        .expect("user_message prompt");
    assert!(
        prompt_text.contains("Investigate issue #42: Fix crash on startup"),
        "unexpected prompt: {prompt_text}"
    );
    assert!(!prompt_text.contains("{{issue.number}}"));
    assert!(!prompt_text.contains("{{issue.title}}"));

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}
