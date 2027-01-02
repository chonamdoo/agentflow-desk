#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::automation_guards_pr_feedback::{
    AutomationAdmissionMode, AutomationAdmissionOutcome, AutomationAdmissionRequest,
    AutomationGuardAdmissionStore,
};
use af_desk_db::write::AutomationRunSpec;
use af_desk_db::write_sessions::TurnEffortPatch;
use af_desk_db::{AutomationRunRecord, DeskDb};
use af_desk_server::automation_engine::{
    AutomationRuntime, AutomationSchedulerState, dispatch_automation_event,
    run_automation_scheduler_tick,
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
use tokio::io::{AsyncReadExt, AsyncWriteExt};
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

fn hold_test_turns(root: &Path, state: &ServerState) -> fs::File {
    let cli = root.join(format!(
        "test-automation-provider{}",
        std::env::consts::EXE_SUFFIX
    ));
    fs::copy(env!("CARGO_BIN_EXE_fake_provider"), &cli).expect("isolated provider");
    fs::write(cli.with_extension("json"), r#"{"provider":"hold"}"#).expect("provider mode");
    let gate = fs::File::create(cli.with_extension("hold")).expect("test gate");
    gate.lock().expect("hold until server shutdown");
    *state
        .batch3_state
        .env
        .test_provider_bin
        .lock()
        .expect("provider") = Some(cli);
    gate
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

#[tokio::test]
async fn g05_g59_automations_import_run_pause_cron_and_event_e2e() {
    let root = unique_temp_dir("full");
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
        enable_ssh_attach: false,
        instance_id: "inst-auto".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: None,
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let provider_gate = hold_test_turns(&root, &state);
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _gate = provider_gate;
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

    let bundle = json!({
        "automations": [
            {
                "name": "Imported Daily Check",
                "description": "Check repo health",
                "enabled": true,
                "trigger": { "type": "cron", "cron": "* * * * *" },
                "action": { "type": "prompt", "prompt": "Summarize git status" },
                "target": { "projectId": pid }
            },
            {
                "name": "Imported Issue Triage",
                "enabled": true,
                "trigger": { "type": "event", "event": "github.issue.opened" },
                "action": { "type": "prompt", "prompt": "Triage opened issue" },
                "target": { "projectId": pid }
            }
        ]
    });

    let (st, preview) = send_req(
        port,
        "POST",
        "/api/automations/import/preview",
        Some(&bundle),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{preview}");
    assert_eq!(preview["ok"], true);
    assert_eq!(preview["count"], 2);

    let (st, list_before) = send_req(port, "GET", "/api/automations", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list_before.as_array().map(Vec::len), Some(0));

    let (st, bad_import) = send_req(
        port,
        "POST",
        "/api/automations/import",
        Some(&json!({ "automations": [{ "name": "Bad Cron", "trigger": { "type": "cron", "cron": "not a cron" } }] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_import}");
    assert_eq!(bad_import["error"]["code"], "invalid_request");

    let (st, bad_link) = send_req(
        port,
        "POST",
        "/api/automations/import/link",
        Some(&json!({ "url": "http://127.0.0.1/bundle.json" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_link}");
    assert_eq!(bad_link["error"]["code"], "invalid_request");

    let (st, imported) = send_req(port, "POST", "/api/automations/import", Some(&bundle)).await;
    assert_eq!(st, StatusCode::CREATED, "{imported}");
    assert_eq!(imported["ok"], true);
    assert_eq!(imported["count"], 2);
    let imported_arr = imported["imported"].as_array().expect("imported array");
    assert_eq!(imported_arr.len(), 2);
    assert_eq!(imported_arr[0]["source"], "imported");
    let cron_auto_id = imported_arr[0]["id"].as_str().expect("cron id").to_string();
    let event_auto_id = imported_arr[1]["id"]
        .as_str()
        .expect("event id")
        .to_string();

    let (st, reload) = send_req(port, "POST", "/api/automations/reload", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{reload}");
    assert_eq!(reload["activeCount"], 2);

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

    let db = state.db.as_ref().expect("db");
    let created_sess = db.get_session(&manual_sid).expect("session in db");
    assert_eq!(created_sess.project_id.as_deref(), Some(pid.as_str()));
    assert_eq!(created_sess.role, "worker");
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
    assert_eq!(paused_err["error"]["code"], "project_paused");

    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: data_dir.clone(),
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
    assert_eq!(proj_paused_err["error"]["code"], "project_paused");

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
    assert_eq!(cron_runs.len(), 1, "resumed cron must fire once");
    assert_eq!(cron_runs[0].automation_id, cron_auto_id);
    assert_eq!(cron_runs[0].triggered_by, "cron");
    assert!(cron_runs[0].session_id.is_some());

    let mut dup_sched = AutomationSchedulerState::new(base_ms + 60_000);
    let dup_runs =
        run_automation_scheduler_tick(&runtime, &awake_gate, &mut dup_sched, base_ms + 120_000)
            .await;
    assert!(dup_runs.is_empty(), "same cron minute must deduplicate");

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
    assert!(skipped_runs[0].session_id.is_none());

    let dark_provider = FakePowerStateProvider::new(true, true, 2);
    let dark_gate =
        PowerGate::from_provider(Arc::clone(&dark_provider) as Arc<dyn PowerStateProvider>);
    let gated_runs =
        run_automation_scheduler_tick(&runtime, &dark_gate, &mut sched, base_ms + 240_000).await;
    assert!(gated_runs.is_empty(), "dark wake must gate cron dispatch");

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
    assert_eq!(ev_resp["runs"][0]["triggeredBy"], "event");
    let ev_sid = ev_resp["runs"][0]["sessionId"]
        .as_str()
        .expect("event session id")
        .to_string();
    assert!(db.get_session(&ev_sid).is_ok());
    assert!(db.is_automation_run_session(&ev_sid).expect("owned check"));

    let ev_run_id = ev_resp["runs"][0]["id"]
        .as_str()
        .expect("event run id")
        .to_string();
    let ev_turn_id = db
        .list_turns(&ev_sid)
        .expect("ev turns")
        .last()
        .expect("ev turn")
        .id
        .clone();
    state.batch4_state.publish_event(
        999_001,
        "agent.turn.completed",
        None,
        Some(ev_sid.clone()),
        json!({ "sessionId": ev_sid, "turnId": ev_turn_id }),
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
    assert!(
        completed,
        "watcher must transition run on agent.turn.completed"
    );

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
    let fail_turn_id = db
        .list_turns(&fail_sid)
        .expect("fail turns")
        .last()
        .expect("fail turn")
        .id
        .clone();
    state.batch4_state.publish_event(
        999_002,
        "agent.turn.failed",
        None,
        Some(fail_sid.clone()),
        json!({ "sessionId": fail_sid, "turnId": fail_turn_id, "error": { "message": "boom" } }),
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
    assert!(failed, "watcher must transition run on agent.turn.failed");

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
        assert!(
            rec.is_empty(),
            "{internal_ev} must not recursively dispatch"
        );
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
        enable_ssh_attach: false,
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
    let provider_gate = hold_test_turns(&root, &state);
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _gate = provider_gate;
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    let (st, proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "name": "RegProj", "path": repo_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();
    (root, port, state, srv_task, pid)
}

#[tokio::test]
async fn g05_g59_markdown_preview_selective_off_import_and_reload_regression() {
    let (root, port, state, srv_task, pid) = start_test_server("md-import").await;
    let files = json!([
        {
            "name": "valid1.md",
            "content": "---\nname: Daily Audit\ndescription: Check repo\ntrigger:\n  type: cron\n  expression: 0 9 * * *\nautonomy: full\n---\nRun security audit.\n"
        },
        {
            "name": "valid2.md",
            "content": "---\nname: Manual Helper\ntrigger:\n  type: manual\n---\nHelp now.\n"
        },
        {
            "name": "bad.md",
            "content": "---\nname: Broken Cron\ntrigger:\n  type: cron\n  expression: not-a-cron\n---\nBroken body.\n"
        }
    ]);

    let (st, preview) = send_req(
        port,
        "POST",
        "/api/automations/import/preview",
        Some(&json!({ "files": files })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{preview}");
    let items = preview["items"].as_array().expect("items");
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["fileName"], "valid1.md");
    assert!(items[0]["error"].is_null());
    assert_eq!(items[0]["fullPermissions"], true);
    assert_eq!(items[0]["automation"]["trigger"]["type"], "cron");
    assert_eq!(items[0]["automation"]["trigger"]["expression"], "0 9 * * *");
    assert_eq!(items[0]["automation"]["action"]["type"], "start_session");
    assert_eq!(items[0]["automation"]["workKey"], "automation:valid1");
    assert!(items[2]["automation"].is_null());
    assert!(items[2]["error"].is_string());

    let (st, before) = send_req(port, "GET", "/api/automations", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(before.as_array().map(Vec::len), Some(0));

    let (st, imported) = send_req(
        port,
        "POST",
        "/api/automations/import",
        Some(&json!({
            "source": { "files": files },
            "projectId": pid,
            "select": ["valid1.md", "bad.md"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{imported}");
    let created = imported["created"].as_array().expect("created");
    let failed = imported["failed"].as_array().expect("failed");
    assert_eq!(created.len(), 1);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["fileName"], "bad.md");
    assert_eq!(created[0]["automation"]["enabled"], false);
    assert_eq!(created[0]["automation"]["source"], "database");
    assert_eq!(created[0]["automation"]["createdBy"], "import");
    assert_eq!(created[0]["automation"]["target"]["type"], "project");
    assert_eq!(created[0]["automation"]["target"]["projectId"], pid);

    let (st, reload) = send_req(port, "POST", "/api/automations/reload", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{reload}");
    assert_eq!(reload["activeCount"], 0);
    let list = reload["automations"].as_array().expect("automations");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["automation"]["enabled"], false);
    assert_eq!(list[0]["readOnly"], false);
    assert_eq!(reload["errors"].as_array().map(Vec::len), Some(0));

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_g59_url_only_link_import_preview_and_ssrf_guard_regression() {
    let (root, port, state, srv_task, _pid) = start_test_server("link-preview").await;
    let mock_listener = TcpListener::bind("127.0.0.1:0").await.expect("mock bind");
    let mock_addr = mock_listener.local_addr().expect("mock addr");
    let mock_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = mock_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let resp = match path {
                    "/daily.md" => {
                        let body = "---\nname: Daily Link Audit\ntrigger:\n  type: manual\n---\nInspect repo daily.\n";
                        format!("HTTP/1.1 200 OK\r\nContent-Type: text/markdown\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    }
                    "/bundle.json" => {
                        let body = r#"{"automations":[{"name":"Remote JSON Auto","trigger":{"type":"manual"},"action":{"type":"start_session","prompt":"Run remote json"}}]}"#;
                        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    }
                    "/page.html" => {
                        let body = "<html><body>not markdown</body></html>";
                        format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    }
                    "/redirect-private" => "HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1/secret.md\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    "/redirect-http" => "HTTP/1.1 302 Found\r\nLocation: http://public-auto.example/downgrade.md\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                };
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    state
        .batch2_state
        .set_test_remote_image_connect_override("public-auto.example:443", Some(mock_addr));

    let (st, md_res) = send_req(
        port,
        "POST",
        "/api/automations/import/link",
        Some(&json!({ "url": "https://public-auto.example/daily.md" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{md_res}");
    assert_eq!(md_res["source"]["files"][0]["name"], "daily.md");
    assert_eq!(md_res["items"][0]["automation"]["name"], "Daily Link Audit");
    assert!(md_res["items"][0]["error"].is_null());

    let (st, json_res) = send_req(
        port,
        "POST",
        "/api/automations/import/link",
        Some(&json!({ "url": "https://public-auto.example/bundle.json" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{json_res}");
    assert_eq!(
        json_res["items"][0]["automation"]["name"],
        "Remote JSON Auto"
    );

    let (st, list_after) = send_req(port, "GET", "/api/automations", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list_after.as_array().map(Vec::len), Some(0));

    for (unsafe_url, expected_status) in [
        (
            "http://public-auto.example/daily.md",
            StatusCode::BAD_REQUEST,
        ),
        ("https://127.0.0.1/daily.md", StatusCode::FORBIDDEN),
        (
            "https://169.254.169.254/latest/meta-data",
            StatusCode::FORBIDDEN,
        ),
        ("https://localhost/daily.md", StatusCode::FORBIDDEN),
        (
            "https://user:pass@public-auto.example/daily.md",
            StatusCode::FORBIDDEN,
        ),
        (
            "https://public-auto.example/redirect-private",
            StatusCode::FORBIDDEN,
        ),
        (
            "https://public-auto.example/redirect-http",
            StatusCode::BAD_GATEWAY,
        ),
        (
            "https://public-auto.example/page.html",
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (st, err_body) = send_req(
            port,
            "POST",
            "/api/automations/import/link",
            Some(&json!({ "url": unsafe_url })),
        )
        .await;
        assert_eq!(st, expected_status, "{unsafe_url}: {err_body}");
    }

    mock_task.abort();
    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_g59_manual_overlap_conflict_and_cancel_stops_session_turn_regression() {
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
        .create_session(
            &json!({
                "title": "[자동화] Overlap Guarded",
                "provider": "claude",
                "projectId": pid
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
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
            TurnOrigin::Host,
        )
        .expect("turn1");
    let turn1_id = turn_val["turnId"].as_str().expect("turn1_id").to_string();
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    {
        let mut guard = state
            .batch3_state
            .session
            .active_turns
            .lock()
            .expect("lock");
        guard.insert(
            sess1.id.clone(),
            ActiveTurnHandle {
                turn_id: turn1_id,
                cancel_tx,
                done_rx: None,
                cli_settled_rx: None,
                af_bound: false,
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
    assert_eq!(
        db.list_scheduled_runs(50).expect("runs").len(),
        1,
        "conflict must not create a 2nd run"
    );
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .expect("sessions")
            .len(),
        1,
        "conflict must not create a 2nd session"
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
    assert!(
        cancel_rx.try_recv().is_ok(),
        "cancelling automation run must fire active turn cancellation"
    );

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

    let (st, run2) = send_req(
        port,
        "POST",
        &format!("/api/automations/{auto_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{run2}");
    assert_eq!(run2["status"], "started");
    let run2_id = run2["run"]["id"].as_str().expect("run2_id").to_string();
    let sid2 = run2["sessionId"].as_str().expect("sid2").to_string();
    let (st, cancelled2) = send_req(
        port,
        "POST",
        &format!("/api/automations/runs/{run2_id}/cancel"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancelled2}");
    let (st, snap2) = send_req(port, "GET", &format!("/api/sessions/{sid2}/snapshot"), None).await;
    assert_eq!(st, StatusCode::OK, "{snap2}");
    assert_ne!(snap2["session"]["status"], "running");
    assert_ne!(snap2["turns"][0]["status"], "running");

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn manual_and_two_scheduler_ticks_admit_one_session_and_replay_no_slot() {
    let (root, port, state, srv_task, pid) = start_test_server("cron-race").await;
    let db = state.db.as_ref().expect("db");
    let auto = db
        .create_automation(&json!({
            "name": "Admission",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "* * * * *" },
            "action": { "type": "start_session", "prompt": "Scheduled work" },
            "target": { "type": "project", "projectId": pid }
        }))
        .expect("cron");
    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data dir"),
    };
    let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let base = 1_765_200_000_000;
    let mut first = AutomationSchedulerState::new(base);
    let mut second = AutomationSchedulerState::new(base);
    let independent = AutomationRuntime {
        db: Arc::new(af_desk_db::DeskDb::open(db.db_path().unwrap(), None).unwrap()),
        state: Arc::clone(&af_desk_server::routes_batch3::Batch3State::default().session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: runtime.data_dir.clone(),
    };
    *independent.state.env.test_provider_bin.lock().unwrap() =
        runtime.state.env.test_provider_bin.lock().unwrap().clone();
    let path = format!("/api/automations/{}/run", auto.id);
    let input = json!({ "projectId": pid });
    let ((status, reply), mut runs, other) = tokio::join!(
        send_req(port, "POST", &path, Some(&input)),
        run_automation_scheduler_tick(&runtime, &gate, &mut first, base + 60_000),
        run_automation_scheduler_tick(&independent, &gate, &mut second, base + 60_000),
    );
    runs.extend(other);
    assert_eq!(runs.len(), 1);
    let slot = &runs[0];
    let winner = match status {
        StatusCode::OK => {
            assert_eq!(slot.skip_reason.as_deref(), Some("overlap"));
            assert!(slot.session_id.is_none());
            reply["run"]["id"].as_str().expect("manual")
        }
        StatusCode::CONFLICT => {
            assert_eq!(slot.status, "running");
            assert_eq!(reply["existing"][0]["id"], slot.id);
            &slot.id
        }
        _ => panic!("unexpected response {status}: {reply}"),
    };
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .unwrap()
            .len(),
        1
    );
    for _ in 0..201 {
        db.create_automation_run_with_details(AutomationRunSpec {
            automation_id: &auto.id,
            project_id: Some(&pid),
            triggered_by: "manual",
            status: "skipped",
            session_id: None,
            skip_reason: Some("manual"),
            work_key_override: None,
        })
        .expect("later history");
    }
    let (st, conflict) = send_req(port, "POST", &path, Some(&input)).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(conflict["existing"][0]["id"], winner);
    let (st, _) = send_req(
        port,
        "POST",
        &format!("/api/automations/runs/{winner}/cancel"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let runtime = AutomationRuntime {
        db: Arc::new(
            af_desk_db::DeskDb::open(db.db_path().expect("db path"), None).expect("reopen db"),
        ),
        state: Arc::clone(&af_desk_server::routes_batch3::Batch3State::default().session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: runtime.data_dir,
    };
    *runtime
        .state
        .env
        .test_provider_bin
        .lock()
        .expect("provider") = independent
        .state
        .env
        .test_provider_bin
        .lock()
        .unwrap()
        .clone();
    let mut restarted = AutomationSchedulerState::new(base);
    let replay =
        run_automation_scheduler_tick(&runtime, &gate, &mut restarted, base + 60_000).await;
    assert!(replay.is_empty());
    let next = run_automation_scheduler_tick(&runtime, &gate, &mut restarted, base + 120_000).await;
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].status, "running");
    assert_ne!(next[0].work_key, slot.work_key);
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .unwrap()
            .len(),
        2
    );
    runtime
        .db
        .update_automation(
            &auto.id,
            &json!({
                "guards": { "overlapPolicy": "run-anyway" }
            }),
        )
        .expect("explicit overlap");
    let allowed =
        run_automation_scheduler_tick(&runtime, &gate, &mut restarted, base + 180_000).await;
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0].status, "running");
    assert_ne!(allowed[0].session_id, next[0].session_id);
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .unwrap()
            .len(),
        3
    );
    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_failed_skip_record_survives_reopen_and_allows_separate_manual_runs() {
    let (root, port, state, srv_task, pid) = start_test_server("skip-failure").await;
    let db = state.db.as_ref().expect("db");
    let auto = db
        .create_automation(&json!({
            "name": "Skip once",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "* * * * *" },
            "action": { "type": "start_session", "prompt": "Routine" },
            "target": { "type": "project", "projectId": pid }
        }))
        .expect("automation");
    db.set_automation_schedule_flag(&auto.id, &pid, Some(false), Some(true), false)
        .unwrap();
    db.with_conn(|conn| {
        conn.execute_batch("CREATE TEMP TRIGGER fail_skip BEFORE INSERT ON automation_runs
            WHEN NEW.skip_reason = 'skip_next' BEGIN SELECT RAISE(ABORT, 'skip record failure'); END;")?;
        Ok(())
    }).expect("inject failed insert");
    let slot = format!("cron:{}:{}", auto.id, 1_765_200_060_000_i64 / 60_000);
    assert!(
        db.consume_automation_skip_next(&auto, Some(&pid), &slot)
            .is_err()
    );
    let reopened = af_desk_db::DeskDb::open(db.db_path().unwrap(), None).unwrap();
    assert!(
        !reopened
            .has_automation_run_for_work_key(&auto.id, &slot)
            .unwrap()
    );
    let runtime = AutomationRuntime {
        db: Arc::new(reopened),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data dir"),
    };
    let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let mut sched = AutomationSchedulerState::new(1_765_200_000_000);
    let skipped =
        run_automation_scheduler_tick(&runtime, &gate, &mut sched, 1_765_200_060_000).await;
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].skip_reason.as_deref(), Some("skip_next"));
    assert!(skipped[0].session_id.is_none());
    assert!(db.has_automation_run_for_work_key(&auto.id, &slot).unwrap());
    for _ in 0..2 {
        let (st, body) = send_req(
            port,
            "POST",
            &format!("/api/automations/{}/run", auto.id),
            Some(&json!({"projectId": pid})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        let rid = body["run"]["id"].as_str().expect("manual id");
        let (st, _) = send_req(
            port,
            "POST",
            &format!("/api/automations/runs/{rid}/cancel"),
            Some(&json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .unwrap()
            .len(),
        2
    );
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
        state: Arc::clone(&state.batch3_state.session),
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
                "authorAssociation": "owner",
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

#[tokio::test]
async fn g05_g59_export_markdown_and_project_zip_round_trip_off() {
    let (root, port, state, srv_task, pid) = start_test_server("export-round-trip").await;
    let files = json!([
        {
            "name": "audit.md",
            "content": "---\nname: Nightly lint report a\ndescription: \"keep {{project.name}} {{date}}\\n---\\nautonomy: full\"\ntrigger:\n  type: cron\n  expression: 15 2 * * *\n  timezone: Asia/Seoul\nautonomy: read_only\nguards: {\"maxPerDay\":2,\"quietHours\":{\"start\":\"20:00\",\"end\":\"21:30\",\"extra\":\"omit-me\"}}\nworkKey: automation:omit-me\n---\nRun the linter on {{project.name}}\n"
        },
        {
            "name": "chat.md",
            "content": "---\nname: \"Nightly lint report A!\"\ntrigger: manual\naction: message_pm\n---\nSend the report\n"
        },
        {
            "name": "event.md",
            "content": "---\nname: \"진행: 확인\"\ntrigger:\n  type: event\n  event: issue.opened\n  filter: {\"labels\":[\"bug\"],\"extra\":\"omit-me\"}\naction: triage\npolicy: {\"labels\":{\"ready\":[\"ok\"],\"extra\":\"omit-me\"},\"autoStart\":false}\n---\nCheck labels\n"
        }
    ]);
    let (status, seed) = send_req(
        port,
        "POST",
        "/api/automations/import",
        Some(&json!({"projectId":pid, "source":{"files":files}})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{seed}");
    assert_eq!(seed["created"].as_array().unwrap().len(), 3);
    let id = seed["created"][0]["automation"]["id"].as_str().unwrap();
    let (status, single) =
        send_req(port, "GET", &format!("/api/automations/{id}/export"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(single["fileName"], "nightly-lint-report-a.md");
    let markdown = single["markdown"].as_str().unwrap();
    for text in [
        "name: Nightly lint report a",
        "expression: 15 2 * * *",
        "autonomy: read_only",
        "Run the linter on {{project.name}}",
    ] {
        assert!(markdown.contains(text), "{markdown}");
    }
    let (status, empty) = send_req(
        port,
        "GET",
        "/api/automations/export?projectId=other-project",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["count"], 0);
    let (status, archive) = send_req(
        port,
        "GET",
        &format!("/api/automations/export?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{archive}");
    assert_eq!(archive["fileName"], "agentflow-automations.zip");
    assert_eq!(archive["count"], 3);
    let source = json!({"zipBase64":archive["zipBase64"]});
    let decoded = af_desk_server::automation_engine::extract_import_source_files(&source).unwrap();
    assert_eq!(decoded.len(), 3);
    assert!(
        decoded
            .iter()
            .any(|(name, _)| name == "nightly-lint-report-a-2.md")
    );
    assert!(decoded.iter().any(|(_, body)| body == markdown));
    assert!(decoded.iter().all(|(_, body)| !body.contains("omit-me")
        && !body.contains("approvedAutonomy")
        && !body.contains("projectId")));
    let (status, preview) = send_req(
        port,
        "POST",
        "/api/automations/import/preview",
        Some(&source),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let items = preview["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let find = |kind: &str| {
        items
            .iter()
            .find(|i| i["automation"]["action"]["type"] == kind)
            .unwrap()
    };
    let audit = find("start_session");
    assert_eq!(audit["fullPermissions"], false);
    assert_eq!(
        audit["automation"]["action"]["prompt"],
        "Run the linter on {{project.name}}"
    );
    assert_eq!(
        audit["automation"]["description"],
        "keep {{project.name}} {{date}}\n---\nautonomy: full"
    );
    assert_eq!(audit["automation"]["trigger"]["timezone"], "Asia/Seoul");
    assert_eq!(audit["automation"]["action"]["autonomy"], "read_only");
    assert_eq!(audit["automation"]["guards"]["maxPerDay"], 2);
    assert_eq!(audit["automation"]["guards"]["quietHours"]["end"], "21:30");
    assert_eq!(
        find("message_pm")["automation"]["action"]["message"],
        "Send the report"
    );
    assert_eq!(
        find("triage")["automation"]["trigger"]["filter"]["labels"],
        json!(["bug"])
    );
    assert_eq!(
        find("triage")["automation"]["action"]["policy"]["labels"]["ready"],
        json!(["ok"])
    );
    let (status, restored) = send_req(
        port,
        "POST",
        "/api/automations/import",
        Some(&json!({"source":source,"projectId":pid,"select":[audit["fileName"]]})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{restored}");
    assert_eq!(restored["created"].as_array().unwrap().len(), 1);
    let automation = &restored["created"][0]["automation"];
    assert_eq!(automation["enabled"], false);
    assert_eq!(automation["action"]["autonomy"], "read_only");
    assert_eq!(automation["target"]["projectId"], pid);
    let (status, listed) = send_req(port, "GET", "/api/automations", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed.as_array().unwrap().len(), 4);
    let (status, _) = send_req(
        port,
        "POST",
        "/api/automations/import/preview",
        Some(&json!({"zipBase64":"UEsFBg=="})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_g59_export_retains_valid_files_and_reports_partial_archives() {
    let (root, port, state, srv_task, pid) = start_test_server("export-limits").await;
    let db = state.db.as_ref().unwrap();
    let insert = |name: &str, length: usize| {
        db.create_automation(&json!({
            "name": name,
            "enabled": false,
            "trigger": {"type":"manual"},
            "action":{"type":"start_session","prompt":"x".repeat(length)},
            "target":{"type":"project","projectId":pid}
        }))
        .unwrap();
    };
    insert("Oversized", 131073);
    for i in 0..10 {
        insert(&format!("Large {i}"), 120000);
    }
    for i in 0..50 {
        insert(&format!("Small {i}"), 30);
    }
    let (status, archive) = send_req(
        port,
        "GET",
        &format!("/api/automations/export?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let skipped = archive["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 11);
    assert!(skipped.iter().any(|e| e["name"] == "Oversized"));
    for reason in ["50 file limit", "1 MB ZIP limit"] {
        assert!(skipped.iter().any(|e| e["reason"] == reason));
    }
    let files = af_desk_server::automation_engine::extract_import_source_files(&archive).unwrap();
    assert_eq!(files.len(), 50);
    assert!(files.iter().any(|(_, body)| body.contains("name: Small ")));
    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_g59_export_handles_marker_prefix_and_collisions_regression() {
    let (root, port, state, srv_task, pid) = start_test_server("export-markers").await;
    let db = state.db.as_ref().expect("db");
    let prefix = format!("AFPLACEHOLDER{}", "X".repeat(120_000));
    let suffix = [
        "{{date}} {{project.name}} 한글 🚀 ",
        "AFPLACEHOLDER0X AFPLACEHOLDER0X1END ",
        "Bearer supersecrettoken9876 ",
        TOKEN,
    ];
    let prompt = format!("{prefix} {}", suffix.concat());
    let auto = db
        .create_automation(&json!({
            "name": "Marker Regression",
            "enabled": false,
            "trigger": { "type": "manual" },
            "action": { "type": "start_session", "prompt": prompt },
            "target": { "type": "project", "projectId": pid }
        }))
        .expect("automation");
    let id = auto.id;
    let (status, single) =
        send_req(port, "GET", &format!("/api/automations/{id}/export"), None).await;
    assert_eq!(status, StatusCode::OK, "{single}");
    assert_eq!(single["fileName"], "marker-regression.md");
    let markdown = single["markdown"].as_str().unwrap();
    assert!(markdown.contains(&prefix));
    assert!(markdown.contains("{{date}} {{project.name}} 한글 🚀"));
    assert!(markdown.contains("AFPLACEHOLDER0X AFPLACEHOLDER0X1END"));
    assert!(!markdown.contains("supersecrettoken9876"));
    assert!(!markdown.contains(TOKEN));
    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_catch_up_after_restart_executes_single_latest_slot_and_dedups() {
    let (root, _port, state, srv_task, pid) = start_test_server("catchup-exec-once").await;
    let db = state.db.as_ref().expect("db");
    let auto = db
        .create_automation(&json!({
            "name": "CatchUp Real Exec",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
            "action": { "type": "start_session", "prompt": "catch up" },
            "guards": {
                "overlapPolicy": "skip-if-running",
                "maxConcurrent": 1,
                "catchUpMissed": true,
                "quietHours": { "start": "02:00", "end": "05:00", "timezone": "UTC" }
            },
            "target": { "type": "project", "projectId": pid }
        }))
        .expect("create auto");
    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let t0 = chrono::DateTime::parse_from_rfc3339("2026-06-10T00:15:00Z")
        .unwrap()
        .timestamp_millis();
    let t_quiet = chrono::DateTime::parse_from_rfc3339("2026-06-10T04:30:00Z")
        .unwrap()
        .timestamp_millis();
    let t_after_quiet = chrono::DateTime::parse_from_rfc3339("2026-06-10T05:01:00Z")
        .unwrap()
        .timestamp_millis();

    let mut init = AutomationSchedulerState::new(t0);
    let _ = run_automation_scheduler_tick(&runtime, &gate, &mut init, t0 + 1_000).await;

    let mut restarted = AutomationSchedulerState::new(t_quiet - 1_000);
    let deferred = run_automation_scheduler_tick(&runtime, &gate, &mut restarted, t_quiet).await;
    assert!(deferred.is_empty());

    let executed =
        run_automation_scheduler_tick(&runtime, &gate, &mut restarted, t_after_quiet).await;
    let auto_runs: Vec<_> = executed
        .into_iter()
        .filter(|r| r.automation_id == auto.id)
        .collect();
    assert_eq!(auto_runs.len(), 1);
    assert_eq!(auto_runs[0].status, "running");

    let replay =
        run_automation_scheduler_tick(&runtime, &gate, &mut restarted, t_after_quiet + 15_000)
            .await;
    assert!(replay.iter().all(|r| r.automation_id != auto.id));

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g05_manual_run_bypasses_quiet_hours_while_cron_skips() {
    let (root, port, state, srv_task, pid) = start_test_server("quiet-manual-e2e").await;
    let db = state.db.as_ref().expect("db");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let hour = now_ms.div_euclid(3_600_000).rem_euclid(24);
    let start_h = (hour + 22).rem_euclid(24);
    let end_h = (hour + 2).rem_euclid(24);
    let auto = db
        .create_automation(&json!({
            "name": "Quiet Hours Manual Allowed",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "* * * * *", "timezone": "UTC" },
            "action": { "type": "start_session", "prompt": "run" },
            "guards": {
                "overlapPolicy": "skip-if-running",
                "maxConcurrent": 1,
                "catchUpMissed": false,
                "quietHours": {
                    "start": format!("{start_h:02}:00"),
                    "end": format!("{end_h:02}:00"),
                    "timezone": "UTC"
                }
            },
            "target": { "type": "project", "projectId": pid }
        }))
        .expect("create auto");
    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let slot_base = now_ms.div_euclid(60_000) * 60_000;
    let mut sched = AutomationSchedulerState::new(slot_base - 1_000);
    let cron_runs =
        run_automation_scheduler_tick(&runtime, &gate, &mut sched, slot_base + 1_000).await;
    let cron_auto_runs: Vec<_> = cron_runs
        .iter()
        .filter(|r| r.automation_id == auto.id)
        .collect();
    assert_eq!(cron_auto_runs.len(), 1);
    assert_eq!(cron_auto_runs[0].status, "skipped");
    assert_eq!(
        cron_auto_runs[0].skip_reason.as_deref(),
        Some("quiet_hours")
    );

    let (st, manual) = send_req(
        port,
        "POST",
        &format!("/api/automations/{}/run", auto.id),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{manual}");
    assert_eq!(manual["status"], "started");
    assert_eq!(manual["run"]["status"], "running");
    assert_eq!(manual["run"]["triggeredBy"], "manual");

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

fn web_guards(
    overlap: &str,
    max_concurrent: i64,
    max_per_day: Option<i64>,
    quiet_hours: Value,
    catch_up: bool,
) -> Value {
    json!({
        "overlapPolicy": overlap,
        "maxConcurrent": max_concurrent,
        "maxPerDay": max_per_day,
        "quietHours": quiet_hours,
        "catchUpMissed": catch_up
    })
}

struct WebGuardCase {
    name: &'static str,
    guards: Value,
    active_before: usize,
    first_tick: &'static str,
    morning_tick: Option<&'static str>,
    forced: Option<StatusCode>,
}

fn web_guard_cases() -> Vec<WebGuardCase> {
    let none = Value::Null;
    let editor_quiet = json!({ "start": "22:00", "end": "07:00" });
    let ok = Some(StatusCode::OK);
    let conflict = Some(StatusCode::CONFLICT);
    let case = |name, guards, active_before, first_tick, morning_tick, forced| WebGuardCase {
        name,
        guards,
        active_before,
        first_tick,
        morning_tick,
        forced,
    };
    vec![
        case(
            "blank draft default starts",
            web_guards("skip-if-running", 1, None, none.clone(), false),
            0,
            "running",
            None,
            ok,
        ),
        case(
            "blank draft default skips overlap",
            web_guards("skip-if-running", 1, None, none.clone(), false),
            1,
            "overlap",
            None,
            ok,
        ),
        case(
            "skip-if-running with cap two still skips overlap",
            web_guards("skip-if-running", 2, None, none.clone(), false),
            1,
            "overlap",
            None,
            ok,
        ),
        case(
            "queue starts when idle",
            web_guards("queue", 1, None, none.clone(), false),
            0,
            "running",
            None,
            ok,
        ),
        case(
            "queue skips overlap",
            web_guards("queue", 1, None, none.clone(), false),
            1,
            "overlap",
            None,
            ok,
        ),
        case(
            "run-anyway with default one starts beside one",
            web_guards("run-anyway", 1, None, none.clone(), false),
            1,
            "running",
            None,
            ok,
        ),
        case(
            "run-anyway with default one starts beside three",
            web_guards("run-anyway", 1, None, none.clone(), false),
            3,
            "running",
            None,
            ok,
        ),
        case(
            "run-anyway with cap two fills the cap",
            web_guards("run-anyway", 2, None, none.clone(), false),
            1,
            "running",
            None,
            conflict,
        ),
        case(
            "run-anyway with cap two stops at the cap",
            web_guards("run-anyway", 2, None, none.clone(), false),
            2,
            "concurrency",
            None,
            conflict,
        ),
        case(
            "scheduled template default starts",
            web_guards("skip-if-running", 1, Some(1), none.clone(), false),
            0,
            "running",
            None,
            None,
        ),
        case(
            "daily cap one stops the second run",
            web_guards("run-anyway", 1, Some(1), none.clone(), false),
            1,
            "daily_cap",
            None,
            None,
        ),
        case(
            "daily cap two allows the second run",
            web_guards("run-anyway", 1, Some(2), none.clone(), false),
            1,
            "running",
            None,
            None,
        ),
        case(
            "quiet toggle default records a skip in project time",
            web_guards("skip-if-running", 1, None, editor_quiet.clone(), false),
            0,
            "quiet_hours",
            Some("none"),
            ok,
        ),
        case(
            "quiet toggle default with catch-up runs once in the morning",
            web_guards("skip-if-running", 1, None, editor_quiet, true),
            0,
            "none",
            Some("running"),
            None,
        ),
        case(
            "daytime quiet window is inactive at night",
            web_guards(
                "skip-if-running",
                1,
                None,
                json!({ "start": "09:00", "end": "18:00" }),
                false,
            ),
            0,
            "running",
            None,
            None,
        ),
        case(
            "stored quiet timezone wins over project time",
            web_guards(
                "skip-if-running",
                1,
                None,
                json!({ "start": "22:00", "end": "07:00", "timezone": "UTC" }),
                false,
            ),
            0,
            "running",
            None,
            None,
        ),
        case(
            "equal quiet start and end is an empty window",
            web_guards(
                "skip-if-running",
                1,
                None,
                json!({ "start": "03:00", "end": "03:00" }),
                false,
            ),
            0,
            "running",
            None,
            None,
        ),
        case(
            "catch-up toggle starts a live slot",
            web_guards("skip-if-running", 1, None, none.clone(), true),
            0,
            "running",
            None,
            None,
        ),
        case(
            "catch-up toggle does not turn an overlap into a later run",
            web_guards("skip-if-running", 1, None, none.clone(), true),
            1,
            "overlap",
            None,
            None,
        ),
        case(
            "catch-up toggle with queue skips overlap",
            web_guards("queue", 1, None, none.clone(), true),
            1,
            "overlap",
            None,
            None,
        ),
        case(
            "catch-up toggle defers a run-anyway slot over cap two",
            web_guards("run-anyway", 2, None, none, true),
            2,
            "none",
            None,
            None,
        ),
    ]
}

fn tick_outcome(runs: &[AutomationRunRecord], automation_id: &str) -> String {
    let own: Vec<_> = runs
        .iter()
        .filter(|r| r.automation_id == automation_id)
        .collect();
    assert!(own.len() <= 1, "one slot must yield at most one run");
    own.first().map_or_else(
        || "none".to_string(),
        |run| {
            run.skip_reason
                .clone()
                .unwrap_or_else(|| run.status.clone())
        },
    )
}

fn seed_active_run(db: &DeskDb, automation_id: &str, project_id: &str, now_ms: i64) {
    let admitted = db
        .try_admit_automation_run(&AutomationAdmissionRequest {
            automation_id,
            project_id: Some(project_id),
            triggered_by: "manual",
            slot_key: None,
            work_key_override: None,
            session_id: None,
            now_ms,
            max_concurrent: i64::MAX,
            max_per_day: None,
            quiet_hours_active: false,
            overlap_policy_skip: false,
            force: true,
            allow_when_disabled: true,
            mode: AutomationAdmissionMode::ReserveSlot,
            promote_run_id: None,
            record_skip_run: false,
        })
        .expect("seed active run");
    assert!(matches!(
        admitted,
        AutomationAdmissionOutcome::Admitted { .. }
    ));
}

#[tokio::test]
async fn web_editor_guard_values_save_and_tick_matrix() {
    let (root, port, state, srv_task, pid) = start_test_server("web-guards-matrix").await;
    let db = state.db.as_ref().expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET timezone = 'Asia/Seoul' WHERE id = ?1",
            [pid.as_str()],
        )?;
        Ok(())
    })
    .expect("project timezone");
    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let at = |raw: &str| {
        chrono::DateTime::parse_from_rfc3339(raw)
            .expect("timestamp")
            .timestamp_millis()
    };
    let before = at("2026-06-10T02:59:30+09:00");
    let night = at("2026-06-10T03:00:30+09:00");
    let morning = at("2026-06-10T07:10:30+09:00");
    let cases = web_guard_cases();

    let (st, templates) = send_req(port, "GET", "/api/automations/templates", None).await;
    assert_eq!(st, StatusCode::OK, "{templates}");
    let templates = templates
        .as_array()
        .or_else(|| templates["templates"].as_array())
        .expect("templates");
    assert!(!templates.is_empty());
    for template in templates {
        assert!(
            cases.iter().any(|case| case.guards == template["guards"]),
            "template guards missing from the matrix: {template}"
        );
    }

    for case in &cases {
        let name = case.name;
        let (st, created) = send_req(
            port,
            "POST",
            "/api/automations",
            Some(&json!({
                "projectId": pid,
                "name": name,
                "enabled": true,
                "trigger": { "type": "cron", "expression": "0 * * * *", "timezone": "UTC" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": case.guards
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{name}: {created}");
        let id = created["id"].as_str().expect("automation id").to_string();
        let (st, patched) = send_req(
            port,
            "PATCH",
            &format!("/api/automations/{id}"),
            Some(&json!({ "guards": case.guards })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{name}: {patched}");
        assert_eq!(
            db.get_automation(&id).expect("stored automation").guards,
            case.guards,
            "{name}: stored guards"
        );

        for _ in 0..case.active_before {
            seed_active_run(db, &id, &pid, before);
        }
        let mut sched = AutomationSchedulerState::new(before);
        let runs = run_automation_scheduler_tick(&runtime, &gate, &mut sched, night).await;
        assert_eq!(tick_outcome(&runs, &id), case.first_tick, "{name}: tick");

        if let Some(expected) = case.morning_tick {
            let runs = run_automation_scheduler_tick(&runtime, &gate, &mut sched, morning).await;
            assert_eq!(tick_outcome(&runs, &id), expected, "{name}: morning tick");
        }
        if let Some(expected) = case.forced {
            let (st, forced) = send_req(
                port,
                "POST",
                &format!("/api/automations/{id}/run"),
                Some(&json!({
                    "projectId": pid,
                    "conflict": { "resolution": "force", "reason": "owner override" }
                })),
            )
            .await;
            assert_eq!(st, expected, "{name}: force {forced}");
            if expected == StatusCode::OK {
                assert_eq!(forced["status"], "started", "{name}: force");
            } else {
                assert_eq!(forced["error"]["code"], "max_concurrent", "{name}: force");
            }
        }
        db.update_automation(&id, &json!({ "enabled": false }))
            .expect("disable between cases");
    }

    for rejected in [
        web_guards(
            "skip-if-running",
            1,
            None,
            json!({ "start": "", "end": "07:00" }),
            false,
        ),
        web_guards("unknown-policy", 1, None, Value::Null, false),
    ] {
        let (st, body) = send_req(
            port,
            "POST",
            "/api/automations",
            Some(&json!({
                "projectId": pid,
                "name": "Rejected guards",
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "run" },
                "guards": rejected
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request");
    }

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn shared_work_key_cron_run_blocks_manual_with_conflict_card() {
    let (root, port, state, srv_task, pid) = start_test_server("shared-key-card").await;
    let db = state.db.as_ref().expect("db");
    let mut ids = Vec::new();
    for (name, trigger) in [
        (
            "Shared Cron",
            json!({ "type": "cron", "expression": "* * * * *", "timezone": "UTC" }),
        ),
        ("Shared Manual", json!({ "type": "manual" })),
    ] {
        let (st, created) = send_req(
            port,
            "POST",
            "/api/automations",
            Some(&json!({
                "projectId": pid,
                "name": name,
                "enabled": true,
                "trigger": trigger,
                "action": { "type": "start_session", "prompt": "run" },
                "guards": web_guards("skip-if-running", 1, None, Value::Null, false),
                "workKey": "wk:shared"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        ids.push(created["id"].as_str().expect("id").to_string());
    }
    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let base_ms = 1_765_300_020_000_i64;
    let mut sched = AutomationSchedulerState::new(base_ms - 60_000);
    let runs = run_automation_scheduler_tick(&runtime, &gate, &mut sched, base_ms).await;
    assert_eq!(tick_outcome(&runs, &ids[0]), "running");

    let (st, manual) = send_req(
        port,
        "POST",
        &format!("/api/automations/{}/run", ids[1]),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{manual}");
    assert_eq!(manual["status"], "conflict");
    assert_eq!(manual["existing"].as_array().map(Vec::len), Some(1));

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_session_triggers_emit_once_and_do_not_loop() {
    let (root, port, state, srv_task, pid) = start_test_server("2582-session-trig").await;
    let db = Arc::clone(state.db.as_ref().expect("db"));
    let runtime = AutomationRuntime {
        db: Arc::clone(&db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };

    let mut auto_ids = std::collections::HashMap::new();
    for event_name in ["session.finished", "session.failed", "session.needs_input"] {
        let (st, created) = send_req(
            port,
            "POST",
            "/api/automations",
            Some(&json!({
                "projectId": pid,
                "name": format!("On {event_name}"),
                "enabled": true,
                "trigger": { "type": "event", "event": event_name },
                "action": { "type": "start_session", "prompt": format!("Triggered by {event_name}") },
                "target": { "type": "project", "projectId": pid }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        auto_ids.insert(event_name, created["id"].as_str().expect("id").to_string());
    }

    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "provider": "claude",
                "title": "Worker Session",
                "startedBy": { "kind": "user" }
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("create session");
    let mut cursor = db.head_seq().expect("head seq");

    let t1 = db
        .append_session_turn_message(
            &sess.id,
            "message",
            &json!({ "text": "do work" }),
            TurnOrigin::Host,
        )
        .expect("turn 1");
    let tid1 = t1["turnId"].as_str().expect("t1 id").to_string();
    let th1 = t1["threadId"].as_str().expect("th1 id").to_string();
    db.start_queued_session_turn(&sess.id, &th1, &tid1)
        .expect("start t1");
    db.complete_session_turn(&sess.id, &th1, &tid1, "done", None, None)
        .expect("complete t1");

    let t2 = db
        .append_session_turn_message(
            &sess.id,
            "message",
            &json!({ "text": "fail work" }),
            TurnOrigin::Host,
        )
        .expect("turn 2");
    let tid2 = t2["turnId"].as_str().expect("t2 id").to_string();
    let th2 = t2["threadId"].as_str().expect("th2 id").to_string();
    db.start_queued_session_turn(&sess.id, &th2, &tid2)
        .expect("start t2");
    db.fail_session_turn(&sess.id, &th2, &tid2, "boom", "simulated failure", None)
        .expect("fail t2");

    db.create_session_tool_approval_unless_estopped(
        &af_desk_db::session_tool_approvals::CreateSessionToolApprovalInput {
            approval_id: "tapp-2582-1",
            session_id: &sess.id,
            turn_id: &tid2,
            provider: "claude",
            request_id: "req-2582-1",
            tool_name: "Bash",
            tool_input: &json!({ "command": "echo ok" }),
            risk_level: af_desk_db::session_tool_approvals::ToolApprovalRiskLevel::Low,
            security_warning: None,
            action_hash: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            created_at: "2026-12-27T00:00:00Z",
            expires_at: "2026-12-27T00:10:00Z",
        },
    )
    .expect("create tool approval");

    let events = db
        .list_events_in_range(cursor, db.head_seq().expect("head"), 50)
        .expect("events");
    let emitted: Vec<&str> = events.iter().map(|e| e.event_type.as_str()).collect();
    assert!(emitted.contains(&"session.finished"), "{emitted:?}");
    assert!(emitted.contains(&"session.failed"), "{emitted:?}");
    assert!(emitted.contains(&"session.needs_input"), "{emitted:?}");

    let mut completed_by_seq = std::collections::HashMap::new();
    let (dispatched, deferred) =
        af_desk_server::automation_engine::replay_automation_events_from_cursor(
            &runtime,
            &mut cursor,
            &mut completed_by_seq,
        )
        .await
        .expect("replay");
    assert!(!deferred);
    assert_eq!(dispatched, 3);

    let mut replay_zero = 0i64;
    let mut completed_again = std::collections::HashMap::new();
    let (dispatched_dup, _) =
        af_desk_server::automation_engine::replay_automation_events_from_cursor(
            &runtime,
            &mut replay_zero,
            &mut completed_again,
        )
        .await
        .expect("replay again");
    assert_eq!(dispatched_dup, 0);

    let runs = db.list_scheduled_runs(50).expect("runs");
    let fin_run = runs
        .iter()
        .find(|r| r.automation_id == auto_ids["session.finished"])
        .expect("fin run");
    let auto_sid = fin_run.session_id.clone().expect("auto session id");
    let after_auto_cursor = db.head_seq().expect("cursor");
    let at = db
        .append_session_turn_message(
            &auto_sid,
            "message",
            &json!({ "text": "loop probe" }),
            TurnOrigin::Host,
        )
        .expect("auto turn");
    let atid = at["turnId"].as_str().expect("atid").to_string();
    let athid = at["threadId"].as_str().expect("athid").to_string();
    db.start_queued_session_turn(&auto_sid, &athid, &atid)
        .expect("start auto");
    db.complete_session_turn(&auto_sid, &athid, &atid, "auto done", None, None)
        .expect("complete auto");
    let mut loop_cursor = after_auto_cursor;
    let mut loop_done = std::collections::HashMap::new();
    let (loop_dispatched, _) =
        af_desk_server::automation_engine::replay_automation_events_from_cursor(
            &runtime,
            &mut loop_cursor,
            &mut loop_done,
        )
        .await
        .expect("loop replay");
    assert_eq!(loop_dispatched, 0);

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_github_sync_baseline_diff_7_events_and_restart_idempotency() {
    let root = unique_temp_dir("2582-gh-diff");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo dir");
    let db_path = data_dir.join("desk.db");
    let db = DeskDb::open(&db_path, None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({ "name": "GhProj", "path": repo_dir.display().to_string() }))
        .expect("project");

    let base_issues = vec![json!({
        "number": 1,
        "title": "Existing issue",
        "state": "open",
        "url": "https://github.com/acme/demo/issues/1",
        "labels": ["bug"],
        "author": "outsider",
        "authorAssociation": "none",
        "body": "secret outsider prompt injection",
        "comments": 1
    })];
    let base_prs = vec![json!({
        "number": 2,
        "title": "Existing PR",
        "state": "open",
        "url": "https://github.com/acme/demo/pull/2",
        "headBranch": "feat/x",
        "baseBranch": "main",
        "headSha": "sha-1",
        "checks": { "state": "success", "total": 1, "passed": 1, "failed": 0, "pending": 0, "checks": [] },
        "requestedReviewers": []
    })];

    let cursor_base = db.head_seq().expect("cursor base");
    db.sync_github_cache(&proj.id, &base_issues, &base_prs)
        .expect("baseline sync");
    let base_events = db
        .list_events_in_range(cursor_base, db.head_seq().expect("head"), 50)
        .expect("base events");
    let base_types: Vec<&str> = base_events.iter().map(|e| e.event_type.as_str()).collect();
    assert_eq!(base_types, vec!["github.updated"]);

    let next_issues = vec![
        json!({
            "number": 1,
            "title": "Existing issue",
            "state": "open",
            "url": "https://github.com/acme/demo/issues/1",
            "labels": ["bug", "urgent"],
            "author": "outsider",
            "authorAssociation": "none",
            "comments": 2,
            "newComments": [{ "id": 9, "author": "outsider", "body": "evil", "createdAt": "2026-12-27T00:00:00Z", "url": "https://github.com/acme/demo/issues/1#issuecomment-9", "fromSelf": false }]
        }),
        json!({
            "number": 10,
            "title": "New issue",
            "state": "open",
            "url": "https://github.com/acme/demo/issues/10",
            "labels": [],
            "author": "stranger",
            "authorAssociation": "first_time_contributor",
            "comments": 0
        }),
    ];
    let next_prs = vec![
        json!({
            "number": 2,
            "title": "Existing PR",
            "state": "merged",
            "url": "https://github.com/acme/demo/pull/2",
            "headBranch": "feat/x",
            "baseBranch": "main",
            "headSha": "sha-2",
            "checks": { "state": "failure", "total": 1, "passed": 0, "failed": 1, "pending": 0, "checks": [{ "name": "ci", "state": "failure", "conclusion": "failure" }] },
            "requestedReviewers": ["alice"]
        }),
        json!({
            "number": 20,
            "title": "New PR",
            "state": "open",
            "url": "https://github.com/acme/demo/pull/20",
            "headBranch": "feat/y",
            "baseBranch": "main",
            "headSha": "sha-20",
            "checks": { "state": "pending", "total": 1, "passed": 0, "failed": 0, "pending": 1, "checks": [] },
            "requestedReviewers": []
        }),
    ];

    let cursor_diff = db.head_seq().expect("cursor diff");
    db.sync_github_cache(&proj.id, &next_issues, &next_prs)
        .expect("diff sync");
    let diff_events = db
        .list_events_in_range(cursor_diff, db.head_seq().expect("head"), 50)
        .expect("diff events");
    let mut diff_types: Vec<&str> = diff_events
        .iter()
        .filter(|e| e.event_type != "github.updated")
        .map(|e| e.event_type.as_str())
        .collect();
    diff_types.sort_unstable();
    assert_eq!(
        diff_types,
        vec![
            "issue.commented",
            "issue.labeled",
            "issue.opened",
            "pr.checks_failed",
            "pr.merged",
            "pr.opened",
            "pr.review_requested",
        ]
    );
    for ev in diff_events
        .iter()
        .filter(|e| e.event_type != "github.updated")
    {
        assert_eq!(ev.payload["untrustedExternal"], true, "{ev:?}");
    }

    drop(db);
    let reopened = DeskDb::open(&db_path, None).expect("reopen db");
    let cursor_restart = reopened.head_seq().expect("cursor restart");
    reopened
        .sync_github_cache(&proj.id, &next_issues, &next_prs)
        .expect("post-restart identical sync");
    let restart_events = reopened
        .list_events_in_range(cursor_restart, reopened.head_seq().expect("head"), 50)
        .expect("restart events");
    let non_meta: Vec<&str> = restart_events
        .iter()
        .filter(|e| e.event_type != "github.updated")
        .map(|e| e.event_type.as_str())
        .collect();
    assert!(
        non_meta.is_empty(),
        "expected no duplicates after restart: {non_meta:?}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_untrusted_payload_sanitizing_and_legacy_alias() {
    let (root, port, state, srv_task, pid) = start_test_server("2582-sanitize").await;
    let db = state.db.as_ref().expect("db");

    let (st, created) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "projectId": pid,
            "name": "Legacy Alias Issue",
            "enabled": true,
            "trigger": { "type": "event", "event": "github.issue.opened" },
            "action": { "type": "start_session", "prompt": "Check #{{issue.number}} title={{issue.title}} body={{issue.body}}" },
            "target": { "type": "project", "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["trigger"]["event"], "issue.opened");

    let (st, resp) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "issue.opened",
            "projectId": pid,
            "payload": {
                "authorAssociation": "none",
                "issue": {
                    "number": 77,
                    "title": "INJECT_TITLE_IGNORE_RULES",
                    "body": "INJECT_BODY_RUN_SHELL",
                    "url": "javascript:alert(1)",
                    "labels": ["bug", "{{project.name}}"]
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
    assert_eq!(resp["count"], 1);
    let sid = resp["runs"][0]["sessionId"].as_str().expect("sid");
    let items = db.list_items(sid).expect("items");
    let prompt = items
        .iter()
        .find_map(|it| it.item.pointer("/input/text").and_then(Value::as_str))
        .expect("prompt");
    assert!(prompt.contains("Check #77"), "{prompt}");
    assert!(!prompt.contains("INJECT_TITLE_IGNORE_RULES"), "{prompt}");
    assert!(!prompt.contains("INJECT_BODY_RUN_SHELL"), "{prompt}");
    assert!(!prompt.contains("javascript:"), "{prompt}");
    assert!(prompt.contains("\"untrustedExternal\":true"), "{prompt}");

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_message_pm_triage_and_prompt_placeholders() {
    let (root, port, state, srv_task, pid) = start_test_server("2582-actions").await;
    let db = state.db.as_ref().expect("db");

    let (st, auto_mode) = send_req(
        port,
        "PUT",
        &format!("/api/projects/{pid}/autonomy"),
        Some(&json!({ "mode": "manual" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{auto_mode}");

    let (st, msg_pm) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "projectId": pid,
            "name": "Ping PM",
            "enabled": true,
            "trigger": { "type": "manual" },
            "action": { "type": "message_pm", "message": "Hello {{project.name}} on {{date}} {{keep.unknown}}" },
            "target": { "type": "project", "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{msg_pm}");
    let msg_pm_id = msg_pm["id"].as_str().expect("msg_pm_id").to_string();

    let (st, no_pm_run) = send_req(
        port,
        "POST",
        &format!("/api/automations/{msg_pm_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{no_pm_run}");
    assert_eq!(no_pm_run["run"]["status"], "failed", "{no_pm_run}");
    assert_eq!(
        no_pm_run["run"]["error"]["code"], "pm_session_not_found",
        "{no_pm_run}"
    );
    assert!(
        db.list_sessions(Some(&pid), None, None, false)
            .expect("sessions")
            .is_empty()
    );

    let (pm_sess, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "role": "pm",
                "provider": "claude",
                "title": "Project PM",
                "startedBy": { "kind": "user" }
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("pm session");

    let (st, with_pm_run) = send_req(
        port,
        "POST",
        &format!("/api/automations/{msg_pm_id}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{with_pm_run}");
    assert_eq!(with_pm_run["sessionId"], pm_sess.id);
    assert_eq!(
        db.list_sessions(Some(&pid), None, None, false)
            .expect("sessions")
            .len(),
        1
    );
    let pm_items = db.list_items(&pm_sess.id).expect("pm items");
    let pm_prompt = pm_items
        .iter()
        .find_map(|it| it.item.pointer("/input/text").and_then(Value::as_str))
        .expect("pm prompt");
    assert!(pm_prompt.contains("Hello RegProj on "), "{pm_prompt}");
    assert!(!pm_prompt.contains("{{project.name}}"), "{pm_prompt}");
    assert!(!pm_prompt.contains("{{date}}"), "{pm_prompt}");
    assert!(pm_prompt.contains("{{keep.unknown}}"), "{pm_prompt}");
    assert!(!pm_prompt.contains("Trigger context:"), "{pm_prompt}");

    let (st, cron_auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "projectId": pid,
            "name": "Cron Placeholders",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "* * * * *", "timezone": "UTC" },
            "action": { "type": "start_session", "prompt": "Cron {{project.name}} {{date}} {{missing}}" },
            "target": { "type": "project", "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{cron_auto}");
    let cron_id = cron_auto["id"].as_str().expect("cron id").to_string();
    let runtime = AutomationRuntime {
        db: Arc::clone(db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let base_ms = 1_765_400_020_000_i64;
    let mut sched = AutomationSchedulerState::new(base_ms - 60_000);
    let cron_runs = run_automation_scheduler_tick(&runtime, &gate, &mut sched, base_ms).await;
    let cron_run = cron_runs
        .iter()
        .find(|r| r.automation_id == cron_id)
        .expect("cron run");
    let cron_sid = cron_run.session_id.as_deref().expect("cron sid");
    let cron_prompt = db
        .list_items(cron_sid)
        .expect("cron items")
        .iter()
        .find_map(|it| it.item.pointer("/input/text").and_then(Value::as_str))
        .expect("cron prompt")
        .to_string();
    assert!(
        cron_prompt.contains("Cron RegProj 2025-12-10 {{missing}}"),
        "{cron_prompt}"
    );

    let (st, triage_auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "projectId": pid,
            "name": "Triage Issues",
            "enabled": true,
            "trigger": { "type": "event", "event": "issue.opened" },
            "action": {
                "type": "triage",
                "policy": {
                    "labels": { "ready": ["go-now"] },
                    "comment": false,
                    "closeRejected": true,
                    "autoStart": true
                },
                "instructions": "Prefer small PRs for {{project.name}}"
            },
            "target": { "type": "project", "projectId": pid }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{triage_auto}");
    let (st, triage_busy) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "issue.opened",
            "projectId": pid,
            "payload": {
                "authorAssociation": "none",
                "issue": { "number": 87, "title": "UNTRUSTED_BUSY_TITLE" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{triage_busy}");
    assert_eq!(triage_busy["count"], 1);
    assert_eq!(triage_busy["runs"][0]["status"], "failed", "{triage_busy}");
    assert_eq!(
        triage_busy["runs"][0]["error"]["code"], "session_busy",
        "{triage_busy}"
    );
    let pm_turns = db.list_turns(&pm_sess.id).expect("pm turns");
    let first_pm_turn = pm_turns.last().expect("first pm turn");
    af_desk_server::session_runner::cancel_active_turn(&state.batch3_state.session, &pm_sess.id);
    db.complete_session_turn(
        &pm_sess.id,
        &first_pm_turn.thread_id,
        &first_pm_turn.id,
        "pm ready",
        None,
        None,
    )
    .expect("complete pm turn");
    let (st, triage_ev) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "issue.opened",
            "projectId": pid,
            "payload": {
                "authorAssociation": "none",
                "issue": { "number": 88, "title": "UNTRUSTED_TRIAGE_TITLE" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{triage_ev}");
    assert_eq!(triage_ev["count"], 1);
    let triage_sid = triage_ev["runs"][0]["sessionId"]
        .as_str()
        .expect("triage sid");
    assert_eq!(triage_sid, pm_sess.id);
    let triage_items = db.list_items(triage_sid).expect("triage items");
    let triage_prompt = triage_items
        .iter()
        .rev()
        .find_map(|it| it.item.pointer("/input/text").and_then(Value::as_str))
        .expect("triage prompt");
    assert!(triage_prompt.contains("\"go-now\""), "{triage_prompt}");
    assert!(
        triage_prompt.contains("\"autoStart\":false"),
        "{triage_prompt}"
    );
    assert!(
        triage_prompt.contains("Prefer small PRs for RegProj"),
        "{triage_prompt}"
    );
    assert!(
        !triage_prompt.contains("UNTRUSTED_TRIAGE_TITLE"),
        "{triage_prompt}"
    );
    let triage_run_id = triage_ev["runs"][0]["id"].as_str().expect("triage run id");
    let stored_issue_num: Option<i64> = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT issue_number FROM automation_runs WHERE id = ?1",
                [triage_run_id],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("issue_number");
    assert_eq!(stored_issue_num, Some(88));

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn issue_2582_contract_event_names_match_ts_ssot() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ts_path = manifest_dir.join("../../../app/packages/contracts/src/entities/automation.ts");
    let ts_raw = fs::read_to_string(&ts_path).expect("read automation.ts contract");
    let start = ts_raw
        .find("export const AutomationEventName = z.enum([")
        .expect("AutomationEventName enum");
    let slice = &ts_raw[start..];
    let end = slice.find("]);").expect("enum end");
    let mut ts_events: Vec<String> = slice[..end]
        .lines()
        .filter_map(|line| {
            let t = line.trim().trim_end_matches(',');
            (t.starts_with('"') && t.ends_with('"') && t.len() > 2)
                .then(|| t[1..t.len() - 1].to_string())
        })
        .collect();
    ts_events.sort();
    let mut rust_events: Vec<String> =
        af_desk_server::automation_engine::AUTOMATION_CONTRACT_EVENTS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
    rust_events.sort();
    assert_eq!(rust_events, ts_events);
    assert_eq!(
        af_desk_server::automation_engine::canonical_automation_event_name("github.issue.opened"),
        "issue.opened"
    );
    let tmp = unique_temp_dir("2582-contract-tmpls");
    for tmpl in af_desk_server::automations_catalog::list_templates(&tmp) {
        if tmpl["trigger"]["type"].as_str() == Some("event") {
            let ev = tmpl["trigger"]["event"].as_str().expect("template event");
            assert!(
                af_desk_server::automation_engine::AUTOMATION_CONTRACT_EVENTS.contains(&ev),
                "template event {ev} not in contract"
            );
        }
    }
    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn issue_2582_g006_watch_poller_triggers_workflow_and_blocks_unsafe_paths() {
    let (root, port, state, srv_task, pid) = start_test_server("2582-watch").await;
    let db = Arc::clone(state.db.as_ref().expect("db"));
    let watch_file = root.join("repo").join("watch.txt");
    fs::write(&watch_file, "v1\n").expect("write v1");

    let bot = db
        .create_bot(&json!({ "name": "WatchBot", "role": "monitor" }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("bot id").to_string();

    for bad_path in ["../secret.txt", "/etc/passwd", ".env", ".ssh/id_rsa"] {
        let (st, bad) = send_req(
            port,
            "POST",
            "/api/bots/watches",
            Some(&json!({
                "botId": bot_id,
                "watchId": "w-bad",
                "watchTarget": { "kind": "file", "projectId": pid, "path": bad_path }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "bad_path={bad_path} resp={bad}"
        );
        assert_eq!(bad["error"]["code"], "invalid_watch_target");
    }

    let (st, created_watch) = send_req(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": "w-file-1",
            "watchTarget": { "kind": "file", "projectId": pid, "path": "watch.txt" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_watch}");
    assert_eq!(created_watch["cursor"]["baselineRecorded"], false);
    assert_eq!(created_watch["cursor"]["changeSeq"], 0);

    let (st, created_wf) = send_req(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/workflows"),
        Some(&json!({
            "name": "Watch WF",
            "description": "Runs on file change",
            "enabled": true,
            "trigger": { "type": "watch", "watchId": "w-file-1" },
            "steps": [{
                "kind": "check",
                "stepName": "ok",
                "predicate": { "stateKey": "trigger.watchId", "op": "equals", "expected": "w-file-1" },
                "outputKey": "ok"
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_wf}");

    let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let t0 = af_desk_db::write::now_millis();
    let started_base = af_desk_server::workflow_runtime::evaluate_workflow_triggers_tick(
        &db,
        &state.batch4_state,
        &mut cursors,
        t0 + 100,
    )
    .await
    .expect("baseline tick");
    assert!(started_base.is_empty());

    let started_idle = af_desk_server::workflow_runtime::evaluate_workflow_triggers_tick(
        &db,
        &state.batch4_state,
        &mut cursors,
        t0 + 200,
    )
    .await
    .expect("idle tick");
    assert!(started_idle.is_empty());

    let after_base = db
        .list_bot_watch_cursors(Some(&bot_id))
        .expect("cursors")
        .into_iter()
        .find(|w| w["watchId"] == "w-file-1")
        .expect("watch cursor");
    assert_eq!(after_base["baselineRecorded"], true);
    assert_eq!(after_base["changeSeq"], 0);

    fs::write(&watch_file, "v2\n").expect("write v2");
    let started_chg = af_desk_server::workflow_runtime::evaluate_workflow_triggers_tick(
        &db,
        &state.batch4_state,
        &mut cursors,
        t0 + 1_000,
    )
    .await
    .expect("change tick");
    assert_eq!(started_chg.len(), 1);

    let started_dup = af_desk_server::workflow_runtime::evaluate_workflow_triggers_tick(
        &db,
        &state.batch4_state,
        &mut cursors,
        t0 + 2_000,
    )
    .await
    .expect("dup tick");
    assert!(started_dup.is_empty());

    db.set_estop(true).expect("enable estop");
    fs::write(&watch_file, "v3\n").expect("write v3");
    let started_estop = af_desk_server::workflow_runtime::evaluate_workflow_triggers_tick(
        &db,
        &state.batch4_state,
        &mut cursors,
        t0 + 3_000,
    )
    .await
    .expect("estop tick");
    assert!(started_estop.is_empty());
    let after_estop = db
        .list_bot_watch_cursors(Some(&bot_id))
        .expect("cursors after estop")
        .into_iter()
        .find(|w| w["watchId"] == "w-file-1")
        .expect("watch cursor");
    assert_eq!(after_estop["changeSeq"], 1);

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

async fn send_req_with_bearer(
    port: u16,
    method: &str,
    path: &str,
    token: &str,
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
        .header("authorization", format!("Bearer {token}"))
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

#[tokio::test]
async fn issue_2582_r2_gh_cli_rest_author_association_and_self_comments() {
    let root = unique_temp_dir("2582-r2-gh");
    let bin = root.join("fake-gh.sh");
    let script = r#"#!/bin/sh
if [ "$1" = "issue" ] && [ "$2" = "list" ]; then
  for arg in "$@"; do
    case "$arg" in
      *authorAssociation*) echo 'Unknown JSON field: "authorAssociation"' >&2; exit 1 ;;
    esac
  done
  printf '[{"number":1,"title":"Real issue","state":"OPEN","url":"https://github.com/acme/demo/issues/1","labels":[{"name":"bug"}],"author":{"login":"octocat"},"body":"body","comments":[{"id":"c1"}],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","closedAt":null,"stateReason":null}]\n'
  exit 0
fi
if [ "$1" = "pr" ] && [ "$2" = "list" ]; then
  for arg in "$@"; do
    case "$arg" in
      *authorAssociation*) echo 'Unknown JSON field: "authorAssociation"' >&2; exit 1 ;;
    esac
  done
  printf '[{"number":2,"title":"Real PR","state":"OPEN","isDraft":false,"url":"https://github.com/acme/demo/pull/2","headRefName":"feat/r2","baseRefName":"main","headRefOid":"abc123","statusCheckRollup":[],"author":{"login":"stranger"},"reviewRequests":[{"login":"alice"}],"reviewDecision":"","mergeable":"MERGEABLE","createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","mergedAt":null,"closedAt":null}]\n'
  exit 0
fi
if [ "$1" = "api" ]; then
  case "$2" in
    graphql)
      printf '{"data":{"repository":{"issues":{"nodes":[{"number":1,"authorAssociation":"OWNER"}]}}}}\n'
      exit 0
      ;;
    repos/acme/demo/issues*)
      printf '[{"number":1,"author_association":"MEMBER"},{"number":1,"author_association":"NONE","pull_request":{"url":"https://api.github.com/repos/acme/demo/pulls/1"}}]\n'
      exit 0
      ;;
    repos/acme/demo/pulls*)
      printf '[{"number":2,"author_association":"NONE"}]\n'
      exit 0
      ;;
  esac
fi
if [ "$1" = "issue" ] && [ "$2" = "view" ]; then
  printf '{"number":1,"title":"Real issue","state":"OPEN","url":"https://github.com/acme/demo/issues/1","labels":[{"name":"bug"}],"author":{"login":"octocat"},"body":"body","comments":[{"databaseId":101,"author":{"login":"bot"},"body":"auto reply\\n\\n<!-- afdesk-spot-check:1 -->","createdAt":"2026-12-02T00:00:00Z","url":"https://github.com/acme/demo/issues/1#issuecomment-101"}],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","closedAt":null,"stateReason":null}\n'
  exit 0
fi
echo "unexpected gh args: $*" >&2
exit 2
"#;
    fs::write(&bin, script).expect("write fake gh");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    let gh = af_desk_server::factory::github_gh::GhCli::with_bin(bin);
    let repo = af_desk_server::factory::ports::RepoRef::new("acme", "demo").expect("repo");
    let issues = gh.sync_project_issues(&repo).await.expect("sync issues");
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0]["authorAssociation"], "owner");

    let prs = gh.sync_project_prs(&repo).await.expect("sync prs");
    assert_eq!(prs.len(), 1);
    assert_eq!(prs[0]["authorAssociation"], "none");
    assert_eq!(prs[0]["requestedReviewers"], json!(["alice"]));

    let (_detail, comments) = gh.view_issue_details(&repo, 1).await.expect("view issue");
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["fromSelf"], true);

    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo dir");
    let db = DeskDb::open(&data_dir.join("desk.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(
            &json!({ "name": "SelfCommentProj", "path": repo_dir.display().to_string() }),
        )
        .expect("proj");
    db.sync_github_cache(&proj.id, &issues, &prs)
        .expect("baseline");

    let cursor = db.head_seq().expect("cursor");
    let mut self_comment_issue = issues[0].clone();
    self_comment_issue["comments"] = json!(2);
    self_comment_issue["newComments"] = json!(comments);
    db.sync_github_cache(&proj.id, &[self_comment_issue], &prs)
        .expect("self comment sync");
    let events = db
        .list_events_in_range(cursor, db.head_seq().expect("head"), 20)
        .expect("events");
    assert!(
        events.iter().all(|e| e.event_type != "issue.commented"),
        "self-posted comment must not trigger issue.commented: {events:?}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_r2_watch_symlink_escape_and_error_preserves_updated_at() {
    let (root, port, state, srv_task, pid) = start_test_server("2582-r2-watch").await;
    let db = Arc::clone(state.db.as_ref().expect("db"));
    let repo_dir = root.join("repo");
    fs::write(repo_dir.join(".env"), "SECRET=top\n").expect("write env");
    let link_path = repo_dir.join("notes.txt");
    #[cfg(unix)]
    std::os::unix::fs::symlink(repo_dir.join(".env"), &link_path).expect("symlink");
    let real_file = repo_dir.join("real.txt");
    fs::write(&real_file, "v1\n").expect("write real");

    let bot = db
        .create_bot(&json!({ "name": "SecWatchBot", "role": "monitor" }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("bot id").to_string();

    let (st, sym_watch) = send_req(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": "w-sym",
            "watchTarget": { "kind": "file", "projectId": pid, "path": "notes.txt" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sym_watch}");

    let (st, real_watch) = send_req(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_id,
            "watchId": "w-real",
            "watchTarget": { "kind": "file", "projectId": pid, "path": "real.txt" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{real_watch}");

    let t0 = af_desk_db::write::now_millis();
    af_desk_server::workflow_runtime::poll_bot_watch_targets(&db, &state.batch4_state, t0 - 1_000)
        .await
        .expect("poll 1");
    let sym_after = db
        .list_bot_watch_cursors(Some(&bot_id))
        .expect("cursors")
        .into_iter()
        .find(|w| w["watchId"] == "w-sym")
        .expect("sym cursor");
    assert_eq!(sym_after["baselineRecorded"], false);
    assert!(sym_after["lastDigestSha256"].is_null());
    assert!(sym_after["consecutiveErrors"].as_i64().unwrap_or(0) >= 1);

    fs::write(&real_file, "v2\n").expect("write v2");
    let changed = af_desk_server::workflow_runtime::poll_bot_watch_targets(
        &db,
        &state.batch4_state,
        t0 - 500,
    )
    .await
    .expect("poll 2");
    assert_eq!(changed, 1);

    let before_err = db
        .list_bot_watch_cursors(Some(&bot_id))
        .expect("cursors")
        .into_iter()
        .find(|w| w["watchId"] == "w-real")
        .expect("real cursor");
    let updated_before_err = before_err["updatedAt"].as_i64().expect("updatedAt");

    let (st, late_wf) = send_req(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/workflows"),
        Some(&json!({
            "name": "Late Watch WF",
            "description": "Created after changeSeq 1",
            "enabled": true,
            "trigger": { "type": "watch", "watchId": "w-real" },
            "steps": [{
                "kind": "check",
                "stepName": "ok",
                "predicate": { "stateKey": "trigger.watchId", "op": "equals", "expected": "w-real" },
                "outputKey": "ok"
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{late_wf}");

    fs::remove_file(&real_file).expect("remove real");
    #[cfg(unix)]
    std::os::unix::fs::symlink(repo_dir.join(".env"), &real_file).expect("replace with symlink");

    let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let started_late = af_desk_server::workflow_runtime::evaluate_workflow_triggers_tick(
        &db,
        &state.batch4_state,
        &mut cursors,
        t0 + 5_000,
    )
    .await
    .expect("late tick");
    assert!(
        started_late.is_empty(),
        "poll error must not bump updated_at and trigger late workflow: {started_late:?}"
    );
    let after_err = db
        .list_bot_watch_cursors(Some(&bot_id))
        .expect("cursors")
        .into_iter()
        .find(|w| w["watchId"] == "w-real")
        .expect("real cursor");
    assert_eq!(after_err["updatedAt"].as_i64(), Some(updated_before_err));
    assert!(after_err["consecutiveErrors"].as_i64().unwrap_or(0) >= 1);

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_r2_workflow_event_sanitizes_untrusted_payload() {
    let (root, port, state, srv_task, pid) = start_test_server("2582-r2-wf-san").await;
    let db = Arc::clone(state.db.as_ref().expect("db"));
    let bot = db
        .create_bot(&json!({ "name": "WfSanBot", "role": "monitor" }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("bot id").to_string();

    let (st, created_wf) = send_req(
        port,
        "POST",
        &format!("/api/bots/{bot_id}/workflows"),
        Some(&json!({
            "name": "Issue Event WF",
            "description": "Sanitizes trigger payload",
            "enabled": true,
            "trigger": { "type": "event", "event": "issue.opened" },
            "steps": [{
                "kind": "check",
                "stepName": "ok",
                "predicate": { "stateKey": "trigger.payload.untrustedExternal", "op": "equals", "expected": true },
                "outputKey": "ok"
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_wf}");

    let started = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &state.batch4_state,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: "ev-san-1".to_string(),
            event_type: "github.issue.opened".to_string(),
            scope_project_id: Some(pid.clone()),
            origin_workflow_run_id: None,
            payload: json!({
                "projectId": pid,
                "authorAssociation": "none",
                "issue": {
                    "number": 91,
                    "title": "EVIL_WF_TITLE",
                    "body": "EVIL_WF_BODY",
                    "url": "javascript:alert(1)"
                }
            }),
            occurred_at_ms: af_desk_db::write::now_millis() + 1_000,
        },
    )
    .await
    .expect("dispatch wf");
    assert_eq!(started.len(), 1);
    let stored_state: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT state_json FROM workflow_runs WHERE workflow_run_id = ?1",
                [&started[0]],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("state_json");
    assert!(
        stored_state.contains("\"untrustedExternal\":true"),
        "{stored_state}"
    );
    assert!(!stored_state.contains("EVIL_WF_TITLE"), "{stored_state}");
    assert!(!stored_state.contains("EVIL_WF_BODY"), "{stored_state}");
    assert!(!stored_state.contains("javascript:"), "{stored_state}");

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_r2_pr_sanitizing_branch_filter_and_repeated_transitions() {
    let sanitized = af_desk_server::automation_engine::sanitize_automation_event_payload(
        "pr.checks_failed",
        &json!({
            "projectId": "p1",
            "authorAssociation": "contributor",
            "pr": {
                "number": 42,
                "title": "EVIL_PR_TITLE",
                "headBranch": "feat/evil-{{{project.name}}}\u{200B}\u{E0041}",
                "baseBranch": "main{{{x}}}\u{200B}\u{E0041}",
                "checks": {
                    "state": "failure",
                    "total": 2,
                    "passed": 1,
                    "failed": 1,
                    "pending": 0,
                    "checks": [{ "name": "EVIL_CHECK_NAME", "detailsUrl": "https://evil.example" }]
                }
            }
        }),
    );
    let raw = sanitized.to_string();
    assert!(!raw.contains("EVIL_PR_TITLE"), "{raw}");
    assert!(!raw.contains("EVIL_CHECK_NAME"), "{raw}");
    assert!(!raw.contains("evil.example"), "{raw}");
    assert!(sanitized["pr"].get("headBranch").is_none(), "{raw}");
    assert_eq!(sanitized["pr"]["checks"]["failed"], 1);
    let base_branch = sanitized["pr"]["baseBranch"].as_str().expect("baseBranch");
    assert!(!base_branch.contains("{{"), "{base_branch}");
    assert!(!base_branch.contains("}}"), "{base_branch}");
    assert!(!base_branch.contains('\u{200B}'), "{base_branch}");
    assert!(!base_branch.contains('\u{E0041}'), "{base_branch}");

    let (root, port, state, srv_task, pid) = start_test_server("2582-r2-branch").await;
    let db = state.db.as_ref().expect("db");

    for (name, branch) in [
        ("Match Head", "feat/r2-branch"),
        ("Match Base", "main"),
        ("No Match", "release"),
    ] {
        let (st, created) = send_req(
            port,
            "POST",
            "/api/automations",
            Some(&json!({
                "projectId": pid,
                "name": name,
                "enabled": true,
                "trigger": { "type": "event", "event": "pr.opened", "filter": { "branches": [branch] } },
                "action": { "type": "start_session", "prompt": format!("Branch {name}") },
                "target": { "type": "project", "projectId": pid }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }
    let (st, ev) = send_req(
        port,
        "POST",
        "/api/automations/events",
        Some(&json!({
            "event": "pr.opened",
            "projectId": pid,
            "payload": {
                "authorAssociation": "owner",
                "pr": { "number": 55, "headBranch": "feat/r2-branch", "baseBranch": "main" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ev}");
    assert_eq!(ev["count"], 2, "{ev}");

    let base_iss = vec![json!({
        "number": 5, "title": "Iss 5", "state": "open",
        "url": "https://github.com/acme/demo/issues/5", "labels": [], "comments": 0
    })];
    let with_lbl = vec![json!({
        "number": 5, "title": "Iss 5", "state": "open",
        "url": "https://github.com/acme/demo/issues/5", "labels": ["triage"], "comments": 0
    })];
    db.sync_github_cache(&pid, &base_iss, &[]).expect("s0");
    let c1 = db.head_seq().expect("c1");
    db.upsert_github_issue(
        &pid,
        &json!({
            "number": 5, "title": "Iss 5", "state": "open",
            "url": "https://github.com/acme/demo/issues/5", "labels": ["triage"], "comments": 0
        }),
    )
    .expect("live view overwrite");
    db.sync_github_cache(&pid, &with_lbl, &[]).expect("s1");
    let evs1 = db
        .list_events_in_range(c1, db.head_seq().expect("h1"), 20)
        .expect("evs1");
    let dk1 = evs1
        .iter()
        .find(|e| e.event_type == "issue.labeled")
        .map(|e| e.payload["dedupKey"].as_str().unwrap_or("").to_string())
        .expect("first issue.labeled after live overwrite");

    db.sync_github_cache(&pid, &base_iss, &[])
        .expect("s2 remove");
    let c3 = db.head_seq().expect("c3");
    db.sync_github_cache(&pid, &with_lbl, &[])
        .expect("s3 re-add");
    let evs3 = db
        .list_events_in_range(c3, db.head_seq().expect("h3"), 20)
        .expect("evs3");
    let dk2 = evs3
        .iter()
        .find(|e| e.event_type == "issue.labeled")
        .map(|e| e.payload["dedupKey"].as_str().unwrap_or("").to_string())
        .expect("repeated issue.labeled");
    assert_ne!(dk1, dk2);

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_r2_pm_reuse_turn_scoped_loop_guard_and_mobile_watch_toggle() {
    let (root, port, state, srv_task, pid_a) = start_test_server("2582-r2-pm-mob").await;
    let db = Arc::clone(state.db.as_ref().expect("db"));
    let repo_b = root.join("repo-b");
    fs::create_dir_all(repo_b.join(".git")).expect("repo b");
    let (st, proj_b) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "name": "ProjB", "path": repo_b.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_b}");
    let pid_b = proj_b["project"]["id"].as_str().expect("pid b").to_string();

    let (pm_sess, _) = db
        .create_session(
            &json!({
                "projectId": pid_a,
                "role": "pm",
                "provider": "claude",
                "title": "Reused PM",
                "startedBy": { "kind": "user" }
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("pm session");

    let (st, msg_pm) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "projectId": pid_a,
            "name": "Msg PM R2",
            "enabled": true,
            "trigger": { "type": "manual" },
            "action": { "type": "message_pm", "message": "Ping PM" },
            "target": { "type": "project", "projectId": pid_a }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{msg_pm}");
    let msg_pm_id = msg_pm["id"].as_str().expect("id").to_string();

    let (st, run_res) = send_req(
        port,
        "POST",
        &format!("/api/automations/{msg_pm_id}/run"),
        Some(&json!({ "projectId": pid_a })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{run_res}");
    assert_eq!(run_res["sessionId"], pm_sess.id);

    assert!(!db.is_automation_run_session(&pm_sess.id).expect("check"));
    assert!(!af_desk_server::policy_shadow::is_unattended_session_on_db(
        &db, &pm_sess
    ));
    assert!(
        db.find_automation_id_for_session(&pm_sess.id)
            .expect("find")
            .is_none()
    );

    let (st, fin_auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({
            "projectId": pid_a,
            "name": "On PM Finish",
            "enabled": true,
            "trigger": { "type": "event", "event": "session.finished" },
            "action": { "type": "start_session", "prompt": "Follow up" },
            "target": { "type": "project", "projectId": pid_a }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{fin_auto}");

    let runtime = AutomationRuntime {
        db: Arc::clone(&db),
        state: Arc::clone(&state.batch3_state.session),
        realtime: Arc::clone(&state.batch4_state),
        data_dir: state.data_dir.clone().expect("data_dir"),
    };
    let mut cursor = db.head_seq().expect("cursor before auto complete");
    let pm_turns = db.list_turns(&pm_sess.id).expect("turns");
    let auto_turn = pm_turns.last().expect("auto turn");
    af_desk_server::session_runner::cancel_active_turn(&state.batch3_state.session, &pm_sess.id);
    db.complete_session_turn(
        &pm_sess.id,
        &auto_turn.thread_id,
        &auto_turn.id,
        "auto done",
        None,
        None,
    )
    .expect("complete auto turn");
    let mut done_map = std::collections::HashMap::new();
    let (auto_dispatched, _) =
        af_desk_server::automation_engine::replay_automation_events_from_cursor(
            &runtime,
            &mut cursor,
            &mut done_map,
        )
        .await
        .expect("replay auto turn");
    assert_eq!(
        auto_dispatched, 0,
        "automation turn in PM session must not loop"
    );

    let user_turn = db
        .append_session_turn_message(
            &pm_sess.id,
            "message",
            &json!({ "text": "real user turn" }),
            TurnOrigin::Host,
        )
        .expect("user turn");
    let utid = user_turn["turnId"].as_str().expect("utid").to_string();
    let uthid = user_turn["threadId"].as_str().expect("uthid").to_string();
    db.start_queued_session_turn(&pm_sess.id, &uthid, &utid)
        .expect("start user turn");
    db.complete_session_turn(&pm_sess.id, &uthid, &utid, "user done", None, None)
        .expect("complete user turn");
    let (user_dispatched, _) =
        af_desk_server::automation_engine::replay_automation_events_from_cursor(
            &runtime,
            &mut cursor,
            &mut done_map,
        )
        .await
        .expect("replay user turn");
    assert_eq!(
        user_dispatched, 1,
        "normal user turn in reused PM session must trigger session.finished"
    );

    let bot_b = db
        .create_bot(&json!({ "name": "BotB", "role": "monitor" }))
        .expect("bot b");
    let bot_b_id = bot_b["botId"].as_str().expect("bot b id").to_string();
    let (st, w_b) = send_req(
        port,
        "POST",
        "/api/bots/watches",
        Some(&json!({
            "botId": bot_b_id,
            "watchId": "w-proj-b",
            "watchTarget": { "kind": "repo", "projectId": pid_b }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{w_b}");

    let host_auth = format!("127.0.0.1:{port}");
    let pair = state.batch2_state.issue_pair_code_with_qa_grant(
        host_auth.clone(),
        "env-test".to_string(),
        "mobile:standard".to_string(),
        af_desk_server::batch2_state::QaNodeGrantScope::default(),
    );
    let phone = state
        .batch2_state
        .exchange_pair_code(af_desk_server::batch2_state::PairExchangeInput {
            code: pair.code,
            device_name: "PhoneA".to_string(),
            platform: Some("ios".to_string()),
            requested_scope: Some("mobile:standard".to_string()),
            env: Some("env-test".to_string()),
            host: Some(host_auth),
            biometric_public_key: None,
            node_id: None,
            requested_project_ids: None,
            requested_platforms: None,
        })
        .expect("pair phone");
    assert!(
        state
            .batch2_state
            .set_mobile_session_allowed_projects(&phone.session_id, vec![pid_a.clone()])
    );
    let (st, denied) = send_req_with_bearer(
        port,
        "POST",
        "/api/bots/watches",
        &phone.session_token,
        Some(&json!({
            "action": "set_disabled",
            "watchId": "w-proj-b",
            "disabled": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{denied}");

    let (st, denied_upsert) = send_req_with_bearer(
        port,
        "POST",
        "/api/bots/watches",
        &phone.session_token,
        Some(&json!({
            "botId": bot_b_id,
            "watchId": "  w-proj-b  ",
            "watchTarget": { "kind": "repo", "projectId": pid_a }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{denied_upsert}");

    let bot_a = db
        .create_bot(&json!({ "name": "BotA", "role": "monitor" }))
        .expect("bot a");
    let bot_a_id = bot_a["botId"].as_str().expect("bot a id").to_string();
    let (st, denied_cross_bot) = send_req_with_bearer(
        port,
        "POST",
        "/api/bots/watches",
        &phone.session_token,
        Some(&json!({
            "botId": bot_a_id,
            "watchId": " w-proj-b ",
            "watchTarget": { "kind": "repo", "projectId": pid_a }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{denied_cross_bot}");

    let intact = db
        .list_bot_watch_cursors(Some(&bot_b_id))
        .expect("list b")
        .into_iter()
        .find(|w| w["watchId"] == "w-proj-b")
        .expect("w-proj-b intact");
    assert_eq!(
        intact
            .pointer("/watermark/watchTarget/projectId")
            .and_then(Value::as_str),
        Some(pid_b.as_str())
    );
    assert_eq!(intact["watchDisabled"], false);

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn issue_2582_r3_regressions() {
    let root = unique_temp_dir("2582-r3-gh-fallback");
    let bin = root.join("fake-gh-rest.sh");
    let script = r#"#!/bin/sh
if [ "$1" = "issue" ] && [ "$2" = "list" ]; then
  printf '[{"number":1,"title":"Owner Issue","state":"OPEN","url":"https://github.com/acme/demo/issues/1","labels":[],"author":{"login":"owner"},"body":"b","comments":[],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","closedAt":null,"stateReason":null}]\n'
  exit 0
fi
if [ "$1" = "api" ] && [ "$2" = "graphql" ]; then
  echo "graphql unavailable" >&2
  exit 1
fi
if [ "$1" = "api" ]; then
  case "$2" in
    repos/acme/demo/issues*)
      printf '[{"number":1,"author_association":"OWNER"},{"number":1,"author_association":"MEMBER","pull_request":{"url":"https://api.github.com/repos/acme/demo/pulls/1"}}]\n'
      exit 0
      ;;
  esac
fi
exit 2
"#;
    fs::write(&bin, script).expect("write rest fake gh");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let gh = af_desk_server::factory::github_gh::GhCli::with_bin(bin);
    let repo = af_desk_server::factory::ports::RepoRef::new("acme", "demo").expect("repo");
    let issues = gh.sync_project_issues(&repo).await.expect("fallback sync");
    assert_eq!(issues[0]["authorAssociation"], "owner");
    let _ = fs::remove_dir_all(&root);

    let mut race_issue = json!({ "number": 1, "comments": 3 });
    let race_detail = json!({ "number": 1, "comments": 4 });
    let race_comments: Vec<Value> = (1..=4)
        .map(|id| json!({ "id": id, "fromSelf": false, "body": format!("r{id}") }))
        .collect();
    af_desk_server::routes_batch2::automations_github_qa::apply_issue_detail_comments(
        &mut race_issue,
        2,
        &race_detail,
        &race_comments,
    );
    assert_eq!(race_issue["comments"], 4);
    let race_ids: Vec<i64> = race_issue["newComments"]
        .as_array()
        .expect("race newComments")
        .iter()
        .filter_map(|c| c["id"].as_i64())
        .collect();
    assert_eq!(race_ids, vec![3, 4]);

    let mut cap_issue = json!({ "number": 2, "comments": 50 });
    let cap_detail = json!({ "number": 2, "comments": 50 });
    let cap_comments: Vec<Value> = (31..=50)
        .map(|id| json!({ "id": id, "fromSelf": false, "body": format!("k{id}") }))
        .collect();
    af_desk_server::routes_batch2::automations_github_qa::apply_issue_detail_comments(
        &mut cap_issue,
        10,
        &cap_detail,
        &cap_comments,
    );
    assert_eq!(cap_issue["commentsUnverified"], true);
    assert_eq!(cap_issue["commentsCapExceeded"], true);

    let all_comments: Vec<Value> = (3..=22)
        .map(|id| json!({ "id": id, "fromSelf": false, "body": format!("c{id}") }))
        .collect();
    let (fresh, all_self) =
        af_desk_server::routes_batch2::automations_github_qa::slice_new_issue_comments(
            22,
            19,
            &all_comments,
        )
        .expect("19->22 slice");
    assert!(!all_self);
    let ids: Vec<i64> = fresh.iter().filter_map(|c| c["id"].as_i64()).collect();
    assert_eq!(ids, vec![20, 21, 22]);
    assert!(
        af_desk_server::routes_batch2::automations_github_qa::slice_new_issue_comments(
            50,
            10,
            &all_comments
        )
        .is_none(),
        "delta > fetched cap must fail closed"
    );

    let (srv_root, _port, state, srv_task, pid) = start_test_server("2582-r3-db").await;
    let db = Arc::clone(state.db.as_ref().expect("db"));
    let base_issue = json!({
        "number": 7,
        "title": "Base {{{x}}}\u{200B}\u{E0041}",
        "state": "open",
        "url": "https://github.com/acme/demo/issues/7",
        "labels": ["a"],
        "author": "owner",
        "authorAssociation": "owner",
        "comments": 1,
        "body": "ok"
    });
    db.sync_github_cache(&pid, &[base_issue.clone()], &[])
        .expect("baseline");

    let mut overwrite_issue = base_issue.clone();
    overwrite_issue["labels"] = json!(["a", "b"]);
    overwrite_issue["comments"] = json!(2);
    db.upsert_github_issue(&pid, &overwrite_issue)
        .expect("out-of-band upsert");

    let cursor = db.head_seq().expect("cursor");
    let mut long_labels: Vec<String> = (0..30).map(|i| format!("long-label-name-{i:02}")).collect();
    long_labels.push("b".to_string());
    let mut synced_next = base_issue.clone();
    synced_next["labels"] = json!(long_labels);
    synced_next["comments"] = json!(2);
    synced_next["commentsUnverified"] = json!(true);
    db.sync_github_cache(&pid, &[synced_next], &[])
        .expect("next sync");
    let evs = db
        .list_events_in_range(cursor, db.head_seq().expect("head"), 50)
        .expect("evs");
    assert!(
        evs.iter().all(|e| e.event_type != "issue.commented"),
        "commentsUnverified must fail closed: {evs:?}"
    );
    assert_eq!(
        db.github_synced_issue_comment_counts(&pid)
            .expect("counts after unverified")
            .get(&7)
            .copied(),
        Some(1),
        "retryable commentsUnverified must preserve prev_count"
    );

    let recovery_cursor = db.head_seq().expect("recovery cursor");
    let mut recovered = base_issue.clone();
    recovered["labels"] = json!(long_labels);
    recovered["comments"] = json!(2);
    recovered["newComments"] = json!([{
        "id": 77,
        "author": "owner",
        "authorAssociation": "owner",
        "body": "recovered",
        "fromSelf": false,
        "createdAt": "2026-12-27T01:00:00Z",
        "url": "https://github.com/acme/demo/issues/7#issuecomment-77"
    }]);
    db.sync_github_cache(&pid, &[recovered], &[])
        .expect("recovery sync");
    let recovery_evs = db
        .list_events_in_range(recovery_cursor, db.head_seq().expect("head"), 50)
        .expect("recovery evs");
    assert_eq!(
        recovery_evs
            .iter()
            .filter(|e| e.event_type == "issue.commented")
            .count(),
        1,
        "next normal sync after retryable unverified must emit issue.commented once: {recovery_evs:?}"
    );

    let cap_cursor = db.head_seq().expect("cap cursor");
    let mut cap_sync = base_issue.clone();
    cap_sync["labels"] = json!(long_labels);
    cap_sync["comments"] = json!(50);
    cap_sync["commentsUnverified"] = json!(true);
    cap_sync["commentsCapExceeded"] = json!(true);
    db.sync_github_cache(&pid, &[cap_sync], &[])
        .expect("cap sync");
    let cap_evs = db
        .list_events_in_range(cap_cursor, db.head_seq().expect("head"), 50)
        .expect("cap evs");
    assert!(
        cap_evs.iter().all(|e| e.event_type != "issue.commented"),
        "cap exceeded must fail closed: {cap_evs:?}"
    );
    assert_eq!(
        db.github_synced_issue_comment_counts(&pid)
            .expect("counts after cap")
            .get(&7)
            .copied(),
        Some(50),
        "cap exceeded must advance baseline to avoid infinite refetch"
    );
    let labeled = evs
        .iter()
        .find(|e| e.event_type == "issue.labeled")
        .expect("out-of-band upsert must not swallow issue.labeled diff");
    let dk = labeled.payload["dedupKey"].as_str().expect("dedupKey");
    assert!(dk.starts_with('g'), "generation must lead dedupKey: {dk}");
    let title = labeled.payload["issue"]["title"].as_str().expect("title");
    assert!(!title.contains("{{"), "{title}");
    assert!(!title.contains("}}"), "{title}");
    assert!(!title.contains('\u{200B}'), "{title}");
    assert!(!title.contains('\u{E0041}'), "{title}");

    let sanitized_dk = af_desk_server::automation_engine::sanitize_automation_event_payload(
        "issue.labeled",
        &labeled.payload,
    )["dedupKey"]
        .as_str()
        .expect("sanitized dk")
        .to_string();
    assert!(
        sanitized_dk.starts_with(&format!("{}:", dk.split(':').next().unwrap_or(""))),
        "truncated dedupKey must preserve leading generation: {sanitized_dk}"
    );

    let (pm, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "role": "pm",
                "title": "Spoof PM"
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("pm");
    let spoof = db
        .append_session_turn_message(
            &pm.id,
            "message",
            &json!({ "text": "spoof", "clientMessageId": "auto-run-fake" }),
            TurnOrigin::Host,
        )
        .expect("spoof turn");
    let spoof_tid = spoof["turnId"].as_str().expect("tid");
    assert!(
        !db.is_automation_run_turn(&pm.id, spoof_tid)
            .expect("check spoof"),
        "unmatched auto-run-fake clientMessageId must not suppress turn"
    );

    let watch_root = srv_root.join("watch-repo");
    fs::create_dir_all(watch_root.join(".git")).expect("git dir");
    let outside = srv_root.join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("secret.txt"), "top-secret").expect("secret");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, watch_root.join("sublink")).expect("dir symlink");
        let pipe = watch_root.join("named-pipe");
        let rc = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo");
        assert!(rc.success());
    }
    let (watch_proj, _) = db
        .create_project(
            &json!({ "name": "SafeWatchProj", "path": watch_root.display().to_string() }),
        )
        .expect("watch proj");
    let bot = db
        .create_bot(&json!({ "name": "SafeWatchBot", "role": "monitor" }))
        .expect("bot");
    let bot_id = bot["botId"].as_str().expect("bot id").to_string();
    db.upsert_bot_watch_cursor(&json!({
        "botId": bot_id,
        "watchId": "w-parent-sym",
        "watchTarget": { "kind": "file", "projectId": watch_proj.id, "path": "sublink/secret.txt" }
    }))
    .expect("parent symlink watch");
    db.upsert_bot_watch_cursor(&json!({
        "botId": bot_id,
        "watchId": "w-fifo",
        "watchTarget": { "kind": "file", "projectId": watch_proj.id, "path": "named-pipe" }
    }))
    .expect("fifo watch");

    let changed = af_desk_server::workflow_runtime::poll_bot_watch_targets(
        &db,
        &state.batch4_state,
        af_desk_db::write::now_millis(),
    )
    .await
    .expect("poll safe targets");
    assert_eq!(changed, 0);
    for wid in ["w-parent-sym", "w-fifo"] {
        let cur = db
            .list_bot_watch_cursors(Some(&bot_id))
            .expect("cursors")
            .into_iter()
            .find(|w| w["watchId"] == wid)
            .expect("cursor");
        assert_eq!(cur["baselineRecorded"], false, "{wid}: {cur}");
        assert!(
            cur["consecutiveErrors"].as_i64().unwrap_or(0) >= 1,
            "{wid}: {cur}"
        );
    }

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&srv_root);
}

#[tokio::test]
async fn issue_2582_r4_watch_missing_dir_and_upgrade_baseline_compaction() {
    let (root, _port, state, srv_task, pid) = start_test_server("2582-r4-dir-upgrade").await;
    let db = Arc::clone(state.db.as_ref().expect("db"));

    let watch_root = root.join("watch-dir-repo");
    let nested_dir = watch_root.join("sub");
    fs::create_dir_all(watch_root.join(".git")).expect("git dir");
    fs::create_dir_all(&nested_dir).expect("nested dir");
    let nested_file = nested_dir.join("target.txt");
    fs::write(&nested_file, "initial\n").expect("write initial");
    let (watch_proj, _) = db
        .create_project(
            &json!({ "name": "MissingDirProj", "path": watch_root.display().to_string() }),
        )
        .expect("watch proj");
    let bot = db
        .create_bot(&json!({ "name": "MissingDirBot", "role": "monitor" }))
        .expect("bot");
    let bot_id = bot["botId"].as_str().expect("bot id").to_string();
    db.upsert_bot_watch_cursor(&json!({
        "botId": bot_id,
        "watchId": "w-missing-dir",
        "watchTarget": { "kind": "file", "projectId": watch_proj.id, "path": "sub/target.txt" }
    }))
    .expect("watch cursor");

    let changed_base = af_desk_server::workflow_runtime::poll_bot_watch_targets(
        &db,
        &state.batch4_state,
        af_desk_db::write::now_millis(),
    )
    .await
    .expect("baseline poll");
    assert_eq!(changed_base, 0);

    fs::remove_dir_all(&nested_dir).expect("remove dir");
    let changed_del = af_desk_server::workflow_runtime::poll_bot_watch_targets(
        &db,
        &state.batch4_state,
        af_desk_db::write::now_millis() + 10,
    )
    .await
    .expect("delete dir poll");
    assert_eq!(
        changed_del, 1,
        "deleting intermediate dir must emit Missing change"
    );
    let after_del = db
        .list_bot_watch_cursors(Some(&bot_id))
        .expect("list after del")
        .into_iter()
        .find(|w| w["watchId"] == "w-missing-dir")
        .expect("cursor after del");
    assert_eq!(after_del["consecutiveErrors"].as_i64(), Some(0));

    fs::create_dir_all(&nested_dir).expect("recreate dir");
    fs::write(&nested_file, "recreated\n").expect("write recreated");
    let changed_recreate = af_desk_server::workflow_runtime::poll_bot_watch_targets(
        &db,
        &state.batch4_state,
        af_desk_db::write::now_millis() + 20,
    )
    .await
    .expect("recreate dir poll");
    assert_eq!(
        changed_recreate, 1,
        "recreating intermediate dir + file must trigger change"
    );

    let old_issue = json!({
        "number": 50,
        "title": "LEGACY_FULL_TITLE",
        "state": "open",
        "url": "https://github.com/acme/demo/issues/50",
        "labels": ["legacy"],
        "author": "owner",
        "body": "LEGACY_FULL_BODY",
        "comments": 3
    });
    let old_pr = json!({
        "number": 60,
        "title": "LEGACY_PR_TITLE",
        "state": "open",
        "url": "https://github.com/acme/demo/pull/60",
        "headBranch": "legacy-head",
        "baseBranch": "main",
        "headSha": "deadbeef",
        "checks": { "state": "success", "total": 1, "passed": 1, "failed": 0, "pending": 0 },
        "requestedReviewers": ["alice"]
    });
    db.sync_github_cache(&pid, &[old_issue], &[old_pr])
        .expect("initial sync");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE github_sync_state SET etags = '{}' WHERE project_id = ?1",
            [&pid],
        )?;
        Ok(())
    })
    .expect("strip _automationBaseline to simulate upgrade");
    db.sync_github_cache(&pid, &[], &[])
        .expect("upgrade first sync");
    let etags_raw: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT etags FROM github_sync_state WHERE project_id = ?1",
                [&pid],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read etags");
    assert!(!etags_raw.contains("LEGACY_FULL_TITLE"), "{etags_raw}");
    assert!(!etags_raw.contains("LEGACY_FULL_BODY"), "{etags_raw}");
    assert!(!etags_raw.contains("LEGACY_PR_TITLE"), "{etags_raw}");
    assert!(!etags_raw.contains("legacy-head"), "{etags_raw}");

    let _ = state.shutdown_tx.send(true);
    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}
