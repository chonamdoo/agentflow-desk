#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::{AutomationRunRecord, DeskDb};
use af_desk_server::automation_engine::{
    AutomationRuntime, AutomationSchedulerState, run_automation_scheduler_tick,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::power_gate::{FakePowerStateProvider, PowerGate, PowerStateProvider};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "policy-stop-enforce-e2e-token-0123456789";
const POLL_TIMEOUT: Duration = Duration::from_secs(10);
const CRON_MINUTE_MS: i64 = 60_000;

struct StopFx {
    srv: Option<RunningServer>,
    root: PathBuf,
    repo: PathBuf,
    home: PathBuf,
    discovery_bin: PathBuf,
    invoke_log: PathBuf,
    pid_file: PathBuf,
}

impl StopFx {
    async fn start(host_mode: HostMode, slow_provider: bool) -> Self {
        let root = std::env::temp_dir().join(format!(
            "af-policy-stop-enforce-e2e-{}",
            uuid::Uuid::new_v4()
        ));
        let data = root.join("data");
        let lock = root.join("lock");
        let repo = root.join("repo");
        let home = root.join("home");
        let discovery_bin = root.join("discovery-bin");
        for dir in [&data, &lock, &repo, &home, &discovery_bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
        fs::write(repo.join("README.md"), "# Stop Enforce E2E\n").expect("write readme");

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "policy-stop-enforce-e2e".into(),
            instance_id: "policy-stop-enforce-e2e".into(),
            attach_port: None,
            headless_host: host_mode != HostMode::Normal,
            enable_ssh_attach: false,
            host_mode,
            resume_cmd: None,
        };
        let srv =
            spawn_server_with_isolated_discovery(cfg, home.clone(), discovery_bin.clone(), true)
                .await
                .expect("spawn server");
        let invoke_log = root.join("invocations.log");
        let pid_file = root.join("provider.pid");
        let cli = root.join("fake-provider.sh");
        write_fake_provider_script(&cli, &invoke_log, &pid_file, slow_provider);
        srv.set_test_provider_bin(Some(cli));

        Self {
            srv: Some(srv),
            root,
            repo,
            home,
            discovery_bin,
            invoke_log,
            pid_file,
        }
    }

    fn db(&self) -> DeskDb {
        let migrations = af_desk_db::test_support::migrations_dir();
        DeskDb::open(&self.root.join("data/agentflow.db"), Some(&migrations)).expect("open db")
    }

    fn invocation_count(&self) -> usize {
        fs::read_to_string(&self.invoke_log)
            .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0)
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.srv.as_ref().expect("running server").port();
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
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_for_pid_at(&self, index: usize) -> u32 {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            if let Ok(raw) = fs::read_to_string(&self.pid_file) {
                let pids: Vec<u32> = raw
                    .lines()
                    .filter_map(|line| line.trim().parse::<u32>().ok())
                    .filter(|&pid| pid > 1)
                    .collect();
                if let Some(&pid) = pids.get(index) {
                    return pid;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for fake provider pid #{index}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }
}

impl Drop for StopFx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_fake_provider_script(path: &Path, log_path: &Path, pid_path: &Path, slow: bool) {
    let body = if slow {
        format!(
            "#!/bin/sh\necho invoked >> '{}'\necho $$ >> '{}'\nsleep 30\nprintf '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"late\"}}\\n'\nexit 0\n",
            log_path.display(),
            pid_path.display()
        )
    } else {
        format!(
            "#!/bin/sh\necho invoked >> '{}'\nprintf '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}}\\n'\nexit 0\n",
            log_path.display()
        )
    };
    fs::write(path, body).expect("write fake provider script");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

async fn tick_over_cron_slot(
    rt: &AutomationRuntime,
    power_gate: &PowerGate,
    slot_ms: i64,
) -> Vec<AutomationRunRecord> {
    let mut sched_state = AutomationSchedulerState::new(slot_ms - 10_000);
    run_automation_scheduler_tick(rt, power_gate, &mut sched_state, slot_ms + 5_000).await
}

fn is_pid_alive(pid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|st| st.success())
}

#[tokio::test]
async fn stop_policy_enforces_estop_scope_pause_project_pause_and_boot_hold_e2e() {
    let fx = StopFx::start(HostMode::Normal, false).await;

    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "id": "proj-stop",
                "name": "StopProj",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    let (st, auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Stop Auto",
                "enabled": true,
                "target": { "projectId": "proj-stop" },
                "action": {
                    "prompt": "MUST_NOT_RUN",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{auto}");
    let auto_id = auto["id"].as_str().expect("auto id");

    let (st, _) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, auto_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{auto_res}");
    assert_eq!(auto_res["error"]["code"], "estop_active");

    let (st, sess_res) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "text": "blocked by estop",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{sess_res}");
    assert_eq!(sess_res["error"]["code"], "estop_active");

    let (st, af_res) = fx
        .req(
            Method::POST,
            "/api/af/start",
            Some(json!({
                "project": "proj-stop",
                "task": "blocked by estop",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{af_res}");
    assert_eq!(af_res["error"]["code"], "estop_active");
    assert_eq!(fx.invocation_count(), 0);

    let (st, _) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "automations": { "enabled": false } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, scope_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{scope_res}");
    assert_eq!(scope_res["error"]["code"], "scope_paused");

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "automations": { "enabled": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/projects/proj-stop/automations/settings",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, proj_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({ "projectId": "proj-stop" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{proj_res}");
    assert_eq!(proj_res["error"]["code"], "project_paused");

    let (st, created_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "name": "Paused Stop Bot",
                "role": "ops",
                "provider": "claude",
                "permissionTier": "T1",
                "domains": ["custom"],
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let bot_id = created_bot["bot"]["botId"]
        .as_str()
        .or_else(|| created_bot["botId"].as_str())
        .expect("botId")
        .to_string();
    let (st, _) = fx
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}"),
            Some(json!({ "state": "paused" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, paused_run) = fx
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/runs"),
            Some(json!({ "domain": "custom", "prompt": "blocked by paused bot" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{paused_run}");
    assert_eq!(paused_run["error"]["code"], "scope_paused");

    assert_eq!(fx.invocation_count(), 0);

    fx.shutdown().await;

    let bh = StopFx::start(HostMode::BootHold, false).await;
    let (st, bh_sess) = bh
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "text": "blocked by boot hold",
                "cwd": bh.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bh_sess}");
    assert_eq!(bh_sess["error"]["code"], "host_boot_hold");
    assert_eq!(bh.invocation_count(), 0);
    bh.shutdown().await;
}

#[tokio::test]
async fn estop_sweep_interrupts_running_desk_turns_and_leaves_af_bound_sessions_untouched_e2e() {
    let fx = StopFx::start(HostMode::Normal, true).await;

    let (st, af_prefix_rejected) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "id": "af:spoofed-client-session",
                "provider": "claude",
                "autonomy": "read_only",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{af_prefix_rejected}");
    assert_eq!(af_prefix_rejected["error"]["code"], "invalid_session_id");

    let (st, running_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "autonomy": "read_only",
                "text": "long running desk worker turn",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{running_sess}");
    let running_sid = running_sess["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let child_pid = fx.wait_for_pid_at(0).await;
    assert!(
        is_pid_alive(child_pid),
        "normal desk provider must be running"
    );

    let (st, spoof_sess_resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "autonomy": "read_only",
                "startMeta": {
                    "af_run": "spoofed-outer-run",
                    "meta": { "af_run": "spoofed-inner-run" }
                },
                "text": "spoofed startMeta.af_run turn must be swept",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{spoof_sess_resp}");
    let spoof_sid = spoof_sess_resp["sessionId"]
        .as_str()
        .expect("spoof sessionId")
        .to_string();
    let spoof_pid = fx.wait_for_pid_at(1).await;
    assert!(is_pid_alive(spoof_pid), "spoof provider must be running");

    let db = fx.db();
    let spoof_record = db.get_session(&spoof_sid).expect("load spoof session");
    assert!(
        !spoof_record.is_af_bound(),
        "client startMeta.af_run must NOT mark session as af_bound"
    );

    let (af_sess, _) = db
        .create_session(
            &json!({
                "title": "Coding AF Session",
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "autonomy": "read_only",
                "cwd": fx.repo.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session for af bind");
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE sessions SET af_run = 'run-coding-123' WHERE id = ?1",
            af_desk_db::rusqlite::params![af_sess.id],
        )?;
        Ok(())
    })
    .expect("bind trusted af_run column");
    let af_bound_record = db.get_session(&af_sess.id).expect("reload af session");
    assert!(
        af_bound_record.is_af_bound(),
        "trusted sessions.af_run column must mark session as af_bound"
    );

    let (st, af_msg_resp) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{}/messages", af_sess.id),
            Some(json!({ "text": "trusted af coding run turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{af_msg_resp}");
    let af_pid = fx.wait_for_pid_at(2).await;
    assert!(is_pid_alive(af_pid), "trusted af provider must be running");

    let af_handle_is_bound = fx
        .srv
        .as_ref()
        .expect("server")
        .batch3_state()
        .session
        .active_turns
        .lock()
        .expect("active_turns lock")
        .get(&af_sess.id)
        .is_some_and(|h| h.af_bound);
    assert!(
        af_handle_is_bound,
        "real session_runner path must register active_turns handle with af_bound=true"
    );

    let (st, estop_res) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_res}");

    let deadline = Instant::now() + POLL_TIMEOUT;
    while is_pid_alive(child_pid) || is_pid_alive(spoof_pid) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for estop sweep to terminate desk pid={child_pid} and spoof pid={spoof_pid}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert!(
        is_pid_alive(af_pid),
        "trusted af-bound provider pid {af_pid} must stay alive on estop sweep"
    );
    let af_open_turns: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM turns WHERE session_id = ?1 AND status IN ('running', 'starting', 'queued')",
                af_desk_db::rusqlite::params![af_sess.id],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count af open turns");
    assert!(
        af_open_turns >= 1,
        "trusted af-bound session turns row must remain open after estop sweep"
    );
    let af_still_registered = fx
        .srv
        .as_ref()
        .expect("server")
        .batch3_state()
        .session
        .active_turns
        .lock()
        .expect("lock")
        .contains_key(&af_sess.id);
    assert!(
        af_still_registered,
        "af-bound session handle must remain untouched in active_turns"
    );

    let events = db.list_events_after(0, 500).expect("list events");
    for swept_sid in [&running_sid, &spoof_sid] {
        let estop_interrupt_ev = events.iter().find(|ev| {
            ev.session_id.as_deref() == Some(swept_sid.as_str())
                && ev.event_type == "agent.turn.completed"
                && ev.payload["interrupted"] == json!(true)
                && ev.payload["reason"] == json!("estop_active")
        });
        assert!(
            estop_interrupt_ev.is_some(),
            "expected agent.turn.completed with interrupted=true and reason=estop_active for {swept_sid}"
        );
    }

    let (st, owner_int_res) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{}/interrupt", af_sess.id),
            Some(json!({ "reason": "estop_active", "message": "spoofed by client" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_int_res}");
    let deadline_af = Instant::now() + POLL_TIMEOUT;
    while is_pid_alive(af_pid) {
        assert!(
            Instant::now() < deadline_af,
            "timed out waiting for owner interrupt to stop af child pid {af_pid}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let after_int_events = db.list_events_after(0, 500).expect("list events after int");
    let spoofed_reason_ev = after_int_events.iter().find(|ev| {
        ev.session_id.as_deref() == Some(af_sess.id.as_str())
            && ev.event_type == "agent.turn.completed"
            && ev.payload.get("reason") == Some(&json!("estop_active"))
    });
    assert!(
        spoofed_reason_ev.is_none(),
        "owner interrupt request body must NOT forge reason=estop_active"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn d1_d2_owner_decisions_delegate_boot_hold_disabled_automation_and_dry_run_e2e() {
    let bh = StopFx::start(HostMode::BootHold, false).await;
    let (st_bot_del, bot_del) = bh
        .req(
            Method::POST,
            "/api/bots/bot-bh/delegate-af",
            Some(json!({ "task": "blocked by boot hold" })),
        )
        .await;
    assert_eq!(st_bot_del, StatusCode::CONFLICT, "{bot_del}");
    assert_eq!(bot_del["error"]["code"], "host_boot_hold");

    let (st_room_del, room_del) = bh
        .req(
            Method::POST,
            "/api/bots/rooms/room-bh/delegate-af",
            Some(json!({ "botId": "bot-bh", "task": "blocked by boot hold" })),
        )
        .await;
    assert_eq!(st_room_del, StatusCode::CONFLICT, "{room_del}");
    assert_eq!(room_del["error"]["code"], "host_boot_hold");

    let bh_db = bh.db();
    let bh_bot = bh_db
        .create_bot(&json!({
            "name": "BootHold DryRun Bot",
            "role": "ops",
            "provider": "claude",
            "permissionTier": "T1",
            "domains": ["custom"],
        }))
        .expect("seed bh bot");
    let bh_bot_id = bh_bot["bot"]["botId"]
        .as_str()
        .or_else(|| bh_bot["botId"].as_str())
        .expect("bh botId")
        .to_string();
    let bh_wf = bh_db
        .create_bot_workflow_definition(
            &bh_bot_id,
            &json!({
                "name": "BootHold DryRun WF",
                "steps": [{
                    "kind": "check",
                    "stepName": "check_ready",
                    "predicate": { "stateKey": "ready", "op": "equals", "expected": true },
                    "outputKey": "ready_ok"
                }]
            }),
        )
        .expect("seed bh wf");
    let bh_wf_id = bh_wf["workflowId"].as_str().expect("bh wfId").to_string();

    let (st_bh_dry, bh_dry) = bh
        .req(
            Method::POST,
            &format!("/api/bots/{bh_bot_id}/workflows/{bh_wf_id}/run"),
            Some(json!({ "dryRun": true })),
        )
        .await;
    assert_eq!(
        st_bh_dry,
        StatusCode::OK,
        "dryRun must bypass boot-hold: {bh_dry}"
    );

    let (st_bh_real, bh_real) = bh
        .req(
            Method::POST,
            &format!("/api/bots/{bh_bot_id}/workflows/{bh_wf_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_bh_real, StatusCode::CONFLICT, "{bh_real}");
    assert_eq!(bh_real["error"]["code"], "host_boot_hold");
    assert_eq!(bh.invocation_count(), 0);
    bh.shutdown().await;

    let fx = StopFx::start(HostMode::Normal, false).await;
    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "id": "proj-d2",
                "name": "D2Proj",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    let (st, disabled_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Disabled Auto D2",
                "enabled": false,
                "trigger": { "type": "cron", "cron": "* * * * *" },
                "target": { "projectId": "proj-d2" },
                "action": {
                    "prompt": "D2_MANUAL_ALLOWED_ON_DISABLED",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{disabled_auto}");
    let disabled_auto_id = disabled_auto["id"].as_str().expect("auto id").to_string();

    let srv_state = fx.srv.as_ref().expect("server").state();
    let rt = AutomationRuntime {
        db: Arc::clone(srv_state.db.as_ref().expect("db")),
        state: Arc::clone(&srv_state.batch3_state.session),
        realtime: Arc::clone(&srv_state.batch4_state),
        data_dir: srv_state.data_dir.clone().expect("data_dir"),
    };
    let awake_provider = FakePowerStateProvider::new(false, true, 1);
    let power_gate =
        PowerGate::from_provider(Arc::clone(&awake_provider) as Arc<dyn PowerStateProvider>);
    let first_slot_ms = (chrono::Utc::now()
        .timestamp_millis()
        .div_euclid(CRON_MINUTE_MS)
        + 3)
        * CRON_MINUTE_MS;
    let scheduled = tick_over_cron_slot(&rt, &power_gate, first_slot_ms).await;
    assert!(
        scheduled.is_empty(),
        "scheduler must not start an enabled=false automation"
    );
    assert_eq!(fx.invocation_count(), 0);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "automations": { "enabled": false } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, global_off_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{disabled_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{global_off_res}");
    assert_eq!(global_off_res["error"]["code"], "scope_paused");
    assert_eq!(fx.invocation_count(), 0);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "automations": { "enabled": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, manual_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{disabled_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{manual_res}");
    assert_eq!(manual_res["status"], "started");
    let deadline = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_count() < 1 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for fake provider invocation on enabled=false manual run"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(fx.invocation_count(), 1);

    let (st, paused_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Global Pause Auto D2",
                "enabled": true,
                "trigger": { "type": "cron", "cron": "* * * * *" },
                "target": { "projectId": "proj-d2" },
                "action": {
                    "prompt": "D2_MANUAL_ALLOWED_ON_GLOBAL_PAUSE",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{paused_auto}");
    let paused_auto_id = paused_auto["id"]
        .as_str()
        .expect("paused auto id")
        .to_string();

    let (st, pause_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{paused_auto_id}/pause"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pause_res}");

    let scheduled_after_pause =
        tick_over_cron_slot(&rt, &power_gate, first_slot_ms + CRON_MINUTE_MS).await;
    assert!(
        scheduled_after_pause.is_empty(),
        "scheduler must not start a globally paused automation: {scheduled_after_pause:?}"
    );
    assert_eq!(fx.invocation_count(), 1);

    let (st, manual_paused_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{paused_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{manual_paused_res}");
    assert_eq!(manual_paused_res["status"], "started");
    let deadline_p1 = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_count() < 2 {
        assert!(
            Instant::now() < deadline_p1,
            "timed out waiting for fake provider invocation on globally /pause'd manual run"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(fx.invocation_count(), 2);

    let (st, manual_force_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{paused_auto_id}/run"),
            Some(json!({ "force": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{manual_force_res}");
    assert_eq!(manual_force_res["status"], "started");
    let deadline_p2 = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_count() < 3 {
        assert!(
            Instant::now() < deadline_p2,
            "timed out waiting for fake provider invocation on force:true manual run"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(fx.invocation_count(), 3);

    let (st, proj_pause_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{paused_auto_id}/pause"),
            Some(json!({ "projectId": "proj-d2" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{proj_pause_res}");
    let (st, proj_paused_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{paused_auto_id}/run"),
            Some(json!({ "projectId": "proj-d2" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{proj_paused_run}");
    assert_eq!(proj_paused_run["error"]["code"], "project_paused");
    assert_eq!(fx.invocation_count(), 3);
    let (st, forced_paused_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{paused_auto_id}/run"),
            Some(json!({ "projectId": "proj-d2", "force": true })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{forced_paused_run}");
    assert_eq!(forced_paused_run["error"]["code"], "project_paused");
    assert_eq!(fx.invocation_count(), 3);

    let deadline_idle = Instant::now() + POLL_TIMEOUT;
    for automation_id in [&disabled_auto_id, &paused_auto_id] {
        while !rt
            .db
            .find_active_automation_runs(automation_id, automation_id, None)
            .expect("active runs")
            .is_empty()
        {
            assert!(
                Instant::now() < deadline_idle,
                "timed out waiting for manual runs to finish"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    for body in [json!({}), json!({ "projectId": "proj-d2" })] {
        let (st, resumed) = fx
            .req(
                Method::POST,
                &format!("/api/automations/{paused_auto_id}/resume"),
                Some(body),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{resumed}");
    }
    let (st, enabled_auto) = fx
        .req(
            Method::PATCH,
            &format!("/api/automations/{disabled_auto_id}"),
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{enabled_auto}");
    let started = tick_over_cron_slot(&rt, &power_gate, first_slot_ms + 2 * CRON_MINUTE_MS).await;
    let mut started_ids: Vec<&str> = started.iter().map(|r| r.automation_id.as_str()).collect();
    started_ids.sort_unstable();
    let mut expected_ids = [disabled_auto_id.as_str(), paused_auto_id.as_str()];
    expected_ids.sort_unstable();
    assert_eq!(
        started_ids, expected_ids,
        "scheduler must start each automation once after enable and resume: {started:?}"
    );
    assert!(
        started
            .iter()
            .all(|r| r.triggered_by == "cron" && r.status == "running" && r.session_id.is_some()),
        "{started:?}"
    );
    let deadline_cron = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_count() < 5 {
        assert!(
            Instant::now() < deadline_cron,
            "timed out waiting for fake provider invocations on scheduled runs"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(fx.invocation_count(), 5);

    let (st, bot_res) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "name": "Paused Workflow Bot",
                "role": "ops",
                "provider": "claude",
                "permissionTier": "T1",
                "domains": ["custom"],
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_res}");
    let bot_id = bot_res["bot"]["botId"]
        .as_str()
        .or_else(|| bot_res["botId"].as_str())
        .expect("botId")
        .to_string();
    let (st, wf_res) = fx
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "DryRun Paused Bot WF",
                "steps": [{
                    "kind": "check",
                    "stepName": "check_ready",
                    "predicate": { "stateKey": "ready", "op": "equals", "expected": true },
                    "outputKey": "ready_ok"
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{wf_res}");
    let wf_id = wf_res["workflow"]["workflowId"]
        .as_str()
        .or_else(|| wf_res["workflowId"].as_str())
        .expect("workflowId")
        .to_string();
    let (st, _) = fx
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}"),
            Some(json!({ "state": "paused" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, dry_res) = fx
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "dryRun must not be blocked: {dry_res}");

    let (st, real_wf_res) = fx
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{real_wf_res}");
    assert_eq!(real_wf_res["error"]["code"], "scope_paused");

    let (st_del_paused, del_paused_res) = fx
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/delegate-af"),
            Some(json!({ "task": "blocked while bot is paused" })),
        )
        .await;
    assert_eq!(st_del_paused, StatusCode::CONFLICT, "{del_paused_res}");
    assert_eq!(del_paused_res["error"]["code"], "scope_paused");

    fx.shutdown().await;
}

#[tokio::test]
async fn estop_sweep_terminates_running_codex_image_test_process_e2e() {
    let fx = StopFx::start(HostMode::Normal, false).await;
    let codex_pid_file = fx.root.join("codex-image.pid");
    let codex_script = format!(
        r#"#!/bin/sh
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":1,"result":{{}}}}\n'
        ;;
      *'"method":"thread/start"'*)
        printf '{{"jsonrpc":"2.0","id":2,"result":{{"thread":{{"id":"th-estop-img"}}}}}}\n'
        ;;
      *'"method":"turn/start"'*)
        echo $$ > '{}'
        /bin/sleep 30
        exit 0
        ;;
    esac
  done
fi
"#,
        codex_pid_file.display()
    );
    let codex_bin = fx.discovery_bin.join("codex");
    fs::write(&codex_bin, codex_script).expect("write fake codex");
    fs::set_permissions(&codex_bin, fs::Permissions::from_mode(0o755)).expect("chmod codex");
    fs::create_dir_all(fx.home.join(".codex")).expect("mkdir .codex");
    let (st_sec, sec_body) = fx
        .req(
            Method::PUT,
            "/api/secrets/openai.apiKey",
            Some(json!({ "value": "sk-test-codex-estop" })),
        )
        .await;
    assert_eq!(st_sec, StatusCode::OK, "{sec_body}");

    let port = fx.srv.as_ref().expect("running server").port();
    let img_task = tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect image req");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake image req");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = serde_json::to_vec(&json!({
            "engine": "codex",
            "generate": true,
            "prompt": "slow estop codex image"
        }))
        .expect("encode");
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/images/test")
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(payload)))
            .expect("build image req");
        let resp = sender.send_request(req).await.expect("send image req");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect image body")
            .to_bytes();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        (status, parsed)
    });

    let pid_deadline = Instant::now() + POLL_TIMEOUT;
    let codex_pid = loop {
        if let Ok(raw) = fs::read_to_string(&codex_pid_file)
            && let Ok(pid) = raw.trim().parse::<u32>()
            && pid > 1
        {
            break pid;
        }
        assert!(
            Instant::now() < pid_deadline,
            "timed out waiting for codex app-server image test pid"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert!(
        is_pid_alive(codex_pid),
        "codex pid {codex_pid} should be alive before estop"
    );

    let (st_estop, estop_body) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st_estop, StatusCode::OK, "{estop_body}");

    let exit_deadline = Instant::now() + POLL_TIMEOUT;
    while is_pid_alive(codex_pid) {
        assert!(
            Instant::now() < exit_deadline,
            "timed out waiting for estop to terminate codex app-server pid {codex_pid}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let (img_st, img_body) = tokio::time::timeout(POLL_TIMEOUT, img_task)
        .await
        .expect("image request timeout")
        .expect("image task join");
    assert_eq!(img_st, StatusCode::FORBIDDEN, "{img_body}");
    assert_eq!(img_body["error"]["code"], "estop_active");

    fx.shutdown().await;
}

#[tokio::test]
async fn event_dispatch_skips_global_pause_and_settings_disabled_automations_e2e() {
    let fx = StopFx::start(HostMode::Normal, false).await;
    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "id": "proj-ev",
                "name": "EventProj",
                "path": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    let (st, ev_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Event Auto Paused",
                "enabled": true,
                "trigger": { "type": "event", "event": "github.issue.opened" },
                "target": { "projectId": "proj-ev" },
                "action": {
                    "prompt": "EVENT_PATH_PAUSE_PROBE",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ev_auto}");
    let ev_auto_id = ev_auto["id"].as_str().expect("event auto id").to_string();
    let ev_body = json!({
        "event": "github.issue.opened",
        "projectId": "proj-ev",
        "payload": { "issueNumber": 7 },
    });
    let runs_for = |fx: &StopFx| {
        fx.db()
            .list_scheduled_runs(100)
            .expect("list runs")
            .into_iter()
            .filter(|r| r.automation_id == ev_auto_id)
            .count()
    };

    let (st, pause_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{ev_auto_id}/pause"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pause_res}");
    let (st, paused_ev) = fx
        .req(
            Method::POST,
            "/api/automations/events",
            Some(ev_body.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{paused_ev}");
    assert_eq!(
        paused_ev["count"], 0,
        "global /pause must skip event dispatch: {paused_ev}"
    );
    assert_eq!(runs_for(&fx), 0);
    assert_eq!(fx.invocation_count(), 0);

    let (st, resume_res) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{ev_auto_id}/resume"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{resume_res}");
    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "automations": { "enabled": false } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, scope_off_ev) = fx
        .req(
            Method::POST,
            "/api/automations/events",
            Some(ev_body.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{scope_off_ev}");
    assert_eq!(
        scope_off_ev["count"], 0,
        "settings.automations.enabled=false must skip event dispatch: {scope_off_ev}"
    );
    assert_eq!(runs_for(&fx), 0);
    assert_eq!(fx.invocation_count(), 0);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "automations": { "enabled": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, live_ev) = fx
        .req(Method::POST, "/api/automations/events", Some(ev_body))
        .await;
    assert_eq!(st, StatusCode::OK, "{live_ev}");
    assert_eq!(live_ev["count"], 1, "{live_ev}");
    assert_eq!(live_ev["runs"][0]["automationId"], ev_auto_id.as_str());
    assert_eq!(live_ev["runs"][0]["triggeredBy"], "event");
    assert_eq!(runs_for(&fx), 1);
    let deadline = Instant::now() + POLL_TIMEOUT;
    while fx.invocation_count() < 1 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for fake provider invocation on unpaused event dispatch"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(fx.invocation_count(), 1);

    fx.shutdown().await;
}

mod c19_estop_hold_resume {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_desk_db::bot_approvals::AttachPendingApprovalMetaInput;
    use af_desk_db::connectors::{CreateOutboundSendApprovalInput, OutboundSendPreviewData};
    use af_desk_db::limit_resume::{
        LimitFailure, LimitResumeAccount, LimitResumeRequest, LimitResumeTarget, USAGE_LIMIT_CODE,
    };
    use af_desk_db::write::AutomationRunSpec;
    use af_desk_db::write::now_millis;
    use af_desk_db::write_bots::ConsumeBotApprovalInput;
    use af_desk_db::write_sessions::{FailSessionTurnParams, TurnOrigin};
    use af_desk_db::{
        ConsumeSessionToolApprovalInput, CreateSessionToolApprovalInput,
        DecideSessionToolApprovalInput, DeskDb, TOOL_APPROVAL_DECISION_APPROVE,
        TOOL_APPROVAL_STATUS_APPROVED, TOOL_APPROVAL_STATUS_CONSUMED, TOOL_APPROVAL_STATUS_EXPIRED,
        ToolApprovalRiskLevel, compute_tool_action_hash,
    };
    use af_desk_server::config::{Config, HostMode};
    use af_desk_server::policy_shadow::{
        TurnProvenance, activate_estop_and_sweep, resolve_unattended_automation_retry_stop_flags,
        resolve_unattended_automation_stop_flags,
    };
    use af_desk_server::schedule::{RoutineSchedulerState, collect_due_routine_slots};
    use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
    use af_desk_server::tool_approvals::{
        LiveToolApprovalInput, ToolApprovalOrigin, ToolApprovalVerdict, TurnToolApprovalContext,
    };
    use af_policy::ElevationGrant;
    use http::StatusCode;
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
            "af-c19-estop-hold-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn migrations_dir() -> PathBuf {
        af_desk_db::test_support::migrations_dir()
    }

    async fn send(
        port: u16,
        method: &str,
        path: &str,
        bearer: Option<&str>,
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
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"));
        if let Some(tok) = bearer {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let payload = match body {
            Some(v) => {
                builder = builder.header("content-type", "application/json");
                serde_json::to_vec(v).expect("serialize body")
            }
            None => Vec::new(),
        };
        let req = builder
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    struct RunningServer {
        port: u16,
        state: Arc<ServerState>,
        task: tokio::task::JoinHandle<()>,
    }

    impl RunningServer {
        async fn start_in(root: &Path, label: &str, host_mode: HostMode) -> Self {
            let data_dir = root.join("data");
            let lock_dir = root.join("lock");
            fs::create_dir_all(&data_dir).expect("mkdir data");
            fs::create_dir_all(&lock_dir).expect("mkdir lock");
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let port = listener.local_addr().expect("addr").port();
            let cfg = Config {
                host: "127.0.0.1".to_string(),
                port,
                token: TEST_TOKEN.to_string(),
                version: "0.0.0-c19-estop-hold".to_string(),
                host_mode,
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                instance_id: format!("inst-c19-{label}"),
                legacy_upstream: None,
                shadow_log: None,
                allowed_origins: Vec::new(),
                resume_cmd: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir),
                migrations_dir: Some(migrations_dir()),
                web_dir: None,
            };
            let state = Arc::new(
                ServerState::from_config(cfg, port, None)
                    .await
                    .expect("server state"),
            );
            let signals = ShutdownSignals::register().expect("signals");
            let serve_state = Arc::clone(&state);
            let task = tokio::spawn(async move {
                let _ = serve_with_signals(listener, serve_state, signals).await;
            });
            Self { port, state, task }
        }

        fn db(&self) -> Arc<DeskDb> {
            Arc::clone(self.state.db.as_ref().expect("db"))
        }

        async fn owner(
            &self,
            method: &str,
            path: &str,
            body: Option<&Value>,
        ) -> (StatusCode, Value) {
            send(self.port, method, path, Some(TEST_TOKEN), body).await
        }

        async fn stop(self) {
            let _ = self.state.shutdown_tx.send(true);
            let _ = self.task.await;
            if let Some(db) = &self.state.db {
                let _ = db.close();
            }
            if let Ok(mut guard) = self.state.lock.lock() {
                *guard = None;
            }
        }
    }

    #[tokio::test]
    async fn c19_bot_pause_isolates_sibling_blocks_queued_promotion_and_persists_reboot() {
        let root = temp_dir("bot-pause-isolation");
        let srv = RunningServer::start_in(&root, "bot-pause-1", HostMode::Normal).await;
        let db = srv.db();

        let bot_a = db
            .create_bot(&json!({
                "botId": "bot-c19-a",
                "slug": "bot-c19-a",
                "displayName": "Bot A"
            }))
            .expect("create bot a")["botId"]
            .as_str()
            .expect("bot a id")
            .to_string();
        let bot_b = db
            .create_bot(&json!({
                "botId": "bot-c19-b",
                "slug": "bot-c19-b",
                "displayName": "Bot B"
            }))
            .expect("create bot b")["botId"]
            .as_str()
            .expect("bot b id")
            .to_string();

        let rid_a = format!("{bot_a}:rt-a");
        db.create_bot_routine(
            &bot_a,
            &json!({
                "routineId": "rt-a",
                "title": "Routine A",
                "cron": "* * * * *",
                "paused": false
            }),
        )
        .expect("create routine a");
        db.create_bot_routine(
            &bot_b,
            &json!({
                "routineId": "rt-b",
                "title": "Routine B",
                "cron": "* * * * *",
                "paused": false
            }),
        )
        .expect("create routine b");

        let r1 = db
            .create_bot_run(
                &bot_a,
                &json!({ "domain": "custom", "routineId": rid_a, "overlapPolicy": "queue" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("run 1");
        let r1_id = r1["runId"].as_str().expect("r1 id").to_string();
        let r2 = db
            .create_bot_run(
                &bot_a,
                &json!({ "domain": "custom", "routineId": rid_a, "overlapPolicy": "queue" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("run 2 queued");
        assert_eq!(r2["state"], "QUEUED");
        let r2_id = r2["runId"].as_str().expect("r2 id").to_string();

        let (st, patched) = srv
            .owner(
                "PATCH",
                &format!("/api/bots/{bot_a}"),
                Some(&json!({ "state": "paused" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");
        assert_eq!(patched["bot"]["state"], "paused");

        db.finish_bot_run(&r1_id, "DONE", None).expect("finish r1");

        assert!(
            !db.try_promote_queued_bot_run(&bot_a, &rid_a, &r2_id)
                .expect("try promote"),
            "paused bot must not promote queued routine run"
        );
        assert!(
            db.list_ready_queued_routine_runs_excluding(&std::collections::HashSet::new())
                .expect("list ready")
                .is_empty(),
            "batch promoter must skip paused bot"
        );

        let t0 = now_millis();
        let mut sched = RoutineSchedulerState::new(t0 - 120_000);
        let due = collect_due_routine_slots(&db, &mut sched, t0).expect("collect due");
        assert!(
            !due.iter().any(|slot| slot.bot_id == bot_a),
            "paused bot A must not produce due routine slots: {due:?}"
        );
        assert!(
            due.iter().any(|slot| slot.bot_id == bot_b),
            "active sibling bot B must remain schedulable: {due:?}"
        );

        let (st_a, err_a) = srv
            .owner(
                "POST",
                &format!("/api/bots/{bot_a}/runs"),
                Some(&json!({ "domain": "custom", "prompt": "blocked" })),
            )
            .await;
        assert_eq!(st_a, StatusCode::CONFLICT, "{err_a}");
        assert_eq!(err_a["error"]["code"], "scope_paused");

        let (st_b, ok_b) = srv
            .owner(
                "POST",
                &format!("/api/bots/{bot_b}/runs"),
                Some(&json!({ "domain": "custom", "prompt": "allowed" })),
            )
            .await;
        assert_eq!(st_b, StatusCode::CREATED, "{ok_b}");

        drop(db);
        srv.stop().await;

        let srv2 = RunningServer::start_in(&root, "bot-pause-2", HostMode::Normal).await;
        let db2 = srv2.db();
        assert_eq!(
            db2.get_bot(&bot_a).expect("bot a after reboot")["state"],
            "paused"
        );
        let mut sched2 = RoutineSchedulerState::new(now_millis() - 120_000);
        let due2 =
            collect_due_routine_slots(&db2, &mut sched2, now_millis()).expect("due after boot");
        assert!(!due2.iter().any(|slot| slot.bot_id == bot_a));
        assert!(
            !db2.try_promote_queued_bot_run(&bot_a, &rid_a, &r2_id)
                .expect("try promote after reboot")
        );

        let (st_resume, resumed) = srv2
            .owner(
                "PATCH",
                &format!("/api/bots/{bot_a}"),
                Some(&json!({ "state": "active" })),
            )
            .await;
        assert_eq!(st_resume, StatusCode::OK, "{resumed}");
        assert_eq!(resumed["bot"]["state"], "active");

        drop(db2);
        srv2.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_estop_voids_approvals_blocks_factory_rooms_and_persists_reboot() {
        let root = temp_dir("estop-reboot");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");
        let srv = RunningServer::start_in(&root, "estop-1", HostMode::Normal).await;
        let db = srv.db();

        let bot_id = db
            .create_bot(&json!({
                "botId": "bot-c19-estop",
                "slug": "bot-c19-estop",
                "displayName": "Estop Bot"
            }))
            .expect("create bot")["botId"]
            .as_str()
            .expect("bot id")
            .to_string();
        let run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "work" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        let approval = db
            .create_bot_approval(&bot_id, &run_id, "step-1", "write_external", None)
            .expect("create approval");
        let approval_id = approval["approvalId"]
            .as_str()
            .expect("approval id")
            .to_string();
        let payload_sha = approval["payloadSha256"].as_str().expect("sha").to_string();
        let policy_epoch = approval["policyEpoch"].as_i64().expect("epoch");
        db.attach_pending_approval_meta(&AttachPendingApprovalMetaInput {
            approval_id: &approval_id,
            bot_id: &bot_id,
            run_id: &run_id,
            action_id: "step-1",
            action_class: "write_external",
            payload_sha256: &payload_sha,
            policy_epoch,
            tool_name: Some("write_external"),
            target: Some("ext-target"),
            question_options: &[],
            prompt: Some("approve external write"),
        })
        .expect("attach pending action");

        let conn_rec = db
            .upsert_connector(&json!({
                "id": "conn-c19-estop",
                "kind": "slack",
                "label": "c19-slack",
                "transportMode": "webhook"
            }))
            .expect("upsert connector");
        let conn_id = conn_rec["id"].as_str().expect("conn id").to_string();
        db.upsert_bot_channel_binding(&bot_id, &conn_id, "send_with_approval", true, &json!({}))
            .expect("bind bot channel");
        let (outbound_rec, _) = db
            .create_outbound_send_approval(&CreateOutboundSendApprovalInput {
                bot_id: bot_id.clone(),
                run_id: run_id.clone(),
                action_id: Some("send-step-1".to_string()),
                action_class: "send".to_string(),
                preview: OutboundSendPreviewData {
                    connector_id: conn_id,
                    kind: "slack".to_string(),
                    account_label: "c19-slack".to_string(),
                    recipients_or_target: vec!["#ops".to_string()],
                    subject: None,
                    body_preview: "hello from c19".to_string(),
                    attachment_count: 0,
                    attachment_sha256s: Vec::new(),
                    thread_id: None,
                },
                ttl_ms: Some(300_000),
            })
            .expect("create outbound approval");
        assert_eq!(outbound_rec.send_status, "pending");

        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": repo_dir.to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let tool_hash = compute_tool_action_hash(
            &sess.id,
            "turn-1",
            "claude",
            "req-1",
            "Bash",
            &json!({ "command": "echo hi" }),
        );
        let now_utc = chrono::Utc::now();
        db.create_session_tool_approval(&CreateSessionToolApprovalInput {
            approval_id: "tapp-c19-1",
            session_id: &sess.id,
            turn_id: "turn-1",
            provider: "claude",
            request_id: "req-1",
            tool_name: "Bash",
            tool_input: &json!({ "command": "echo hi" }),
            risk_level: ToolApprovalRiskLevel::Medium,
            security_warning: None,
            action_hash: &tool_hash,
            created_at: &now_utc.to_rfc3339(),
            expires_at: &(now_utc + chrono::Duration::minutes(5)).to_rfc3339(),
        })
        .expect("create tool approval");
        let approved_hash = compute_tool_action_hash(
            &sess.id,
            "turn-1",
            "claude",
            "req-2",
            "Edit",
            &json!({ "file_path": "a.rs" }),
        );
        db.create_session_tool_approval(&CreateSessionToolApprovalInput {
            approval_id: "tapp-c19-approved",
            session_id: &sess.id,
            turn_id: "turn-1",
            provider: "claude",
            request_id: "req-2",
            tool_name: "Edit",
            tool_input: &json!({ "file_path": "a.rs" }),
            risk_level: ToolApprovalRiskLevel::Medium,
            security_warning: None,
            action_hash: &approved_hash,
            created_at: &now_utc.to_rfc3339(),
            expires_at: &(now_utc + chrono::Duration::minutes(5)).to_rfc3339(),
        })
        .expect("create approved tool approval");
        let pre_approved = db
            .decide_session_tool_approval(&DecideSessionToolApprovalInput {
                approval_id: "tapp-c19-approved",
                expected_session_id: Some(&sess.id),
                action_hash: &approved_hash,
                decision: TOOL_APPROVAL_DECISION_APPROVE,
                decision_reason: Some("ok before estop"),
                decided_by: "desktop_owner:local-human",
                now_rfc3339: &now_utc.to_rfc3339(),
            })
            .expect("approve before estop");
        assert_eq!(pre_approved.status, TOOL_APPROVAL_STATUS_APPROVED);

        let (project, _) = db
            .create_project(&json!({
                "name": "c19-proj",
                "path": repo_dir.to_string_lossy(),
            }))
            .expect("create project");
        db.set_project_kill_switch(&project.id, true)
            .expect("set project kill switch");

        let room = db
            .create_or_upsert_p4_room(&json!({
                "name": "c19-room",
                "members": [bot_id],
            }))
            .expect("create room");
        let room_id = room["roomId"].as_str().expect("room id").to_string();

        let (st_on, estop_on) = srv
            .owner("POST", "/api/bots/estop", Some(&json!({ "active": true })))
            .await;
        assert_eq!(st_on, StatusCode::OK, "{estop_on}");
        assert_eq!(estop_on["estop"], true);

        let (st_reactivate, reactivate_err) = srv
            .owner(
                "PATCH",
                &format!("/api/bots/{bot_id}"),
                Some(&json!({ "state": "active" })),
            )
            .await;
        assert_eq!(st_reactivate, StatusCode::FORBIDDEN, "{reactivate_err}");
        assert_eq!(reactivate_err["error"]["code"], "estop_active");

        let tapp_after = db
            .get_session_tool_approval("tapp-c19-1")
            .expect("get tapp")
            .expect("tapp exists");
        assert_eq!(tapp_after.status, TOOL_APPROVAL_STATUS_EXPIRED);
        let tapp_approved_after = db
            .get_session_tool_approval("tapp-c19-approved")
            .expect("get approved tapp")
            .expect("approved tapp exists");
        assert_eq!(tapp_approved_after.status, TOOL_APPROVAL_STATUS_EXPIRED);
        assert!(tapp_approved_after.consumed_at.is_none());

        let pending_action_status: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM bot_pending_actions WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?)
            })
            .expect("query bot_pending_actions");
        assert_eq!(pending_action_status, "denied");

        let outbound_after = db
            .load_outbound_send_approval(&outbound_rec.approval_id)
            .expect("load outbound")
            .expect("outbound exists");
        assert_eq!(outbound_after.send_status, "rejected");

        let (st_tapp, tapp_err) = srv
            .owner(
                "POST",
                "/api/tool-approvals/tapp-c19-1/decision",
                Some(&json!({ "decision": "approve", "actionHash": tool_hash })),
            )
            .await;
        assert_eq!(st_tapp, StatusCode::FORBIDDEN, "{tapp_err}");
        assert_eq!(tapp_err["error"]["code"], "estop_active");

        for path in [
            format!("/api/projects/{}/factory/resume", project.id),
            format!("/api/projects/{}/factory/tick", project.id),
            format!("/api/projects/{}/factory/scout", project.id),
            format!("/api/projects/{}/factory/admit", project.id),
        ] {
            let (st_f, f_err) = srv.owner("POST", &path, Some(&json!({}))).await;
            assert_eq!(st_f, StatusCode::FORBIDDEN, "{path}: {f_err}");
            assert_eq!(f_err["error"]["code"], "estop_active", "{path}: {f_err}");
        }
        assert!(
            db.get_project(&project.id)
                .expect("proj after estop")
                .kill_switch,
            "factory resume under estop must not clear project kill_switch"
        );

        let (st_sum, sum_err) = srv
            .owner(
                "POST",
                &format!("/api/rooms/{room_id}/summary-chain"),
                Some(&json!({ "prompt": "start new work" })),
            )
            .await;
        assert_eq!(st_sum, StatusCode::FORBIDDEN, "{sum_err}");
        assert_eq!(sum_err["error"]["code"], "estop_active");

        let (st_q, q_err) = srv
            .owner(
                "POST",
                &format!("/api/rooms/{room_id}/queue"),
                Some(&json!({ "content": "queued while estopped" })),
            )
            .await;
        assert_eq!(st_q, StatusCode::FORBIDDEN, "{q_err}");
        assert_eq!(q_err["error"]["code"], "estop_active");

        drop(db);
        srv.stop().await;

        let srv2 = RunningServer::start_in(&root, "estop-2", HostMode::Normal).await;
        let db2 = srv2.db();
        assert!(
            db2.get_estop_state().expect("estop after reboot").0,
            "estop must persist across server reboot"
        );
        assert!(
            srv2.state
                .batch3_state
                .orchestration()
                .fleet
                .with_projector(|p| p.hold_gate().is_active()),
            "fleet GlobalHoldGate must be synced immediately on boot when estop=1"
        );

        for provider in ["claude", "codex", "agy"] {
            let (st_p, p_err) = srv2
                .owner(
                    "POST",
                    "/api/sessions",
                    Some(&json!({
                        "provider": provider,
                        "cwd": repo_dir.to_string_lossy(),
                        "input": { "text": "must not execute" }
                    })),
                )
                .await;
            assert_eq!(st_p, StatusCode::FORBIDDEN, "{provider}: {p_err}");
            assert_eq!(
                p_err["error"]["code"], "estop_active",
                "{provider}: {p_err}"
            );
        }

        let (st_off, estop_off) = srv2
            .owner("POST", "/api/bots/estop", Some(&json!({ "active": false })))
            .await;
        assert_eq!(st_off, StatusCode::OK, "{estop_off}");
        assert_eq!(estop_off["estop"], false);

        let stale_approve = db2.approve_bot_approval_only(&bot_id, &approval_id, "owner");
        assert!(
            stale_approve.is_err(),
            "pre-estop bot approval must stay voided after estop release: {stale_approve:?}"
        );
        let stale_consume = db2.consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            decision: "approve",
            run_id: Some(&run_id),
            step_id: Some("step-1"),
            expected_payload_sha256: Some(&payload_sha),
            expected_policy_epoch: Some(policy_epoch),
            actor: "owner",
            channel: None,
        });
        assert!(
            stale_consume.is_err(),
            "pre-estop bot approval must not be consumable after estop release: {stale_consume:?}"
        );
        let stale_tool_consume = db2
            .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
                approval_id: "tapp-c19-approved",
                session_id: &sess.id,
                turn_id: "turn-1",
                provider: "claude",
                request_id: "req-2",
                action_hash: &approved_hash,
                now_rfc3339: &chrono::Utc::now().to_rfc3339(),
            })
            .expect("consume pre-estop approved tool action");
        assert!(
            !stale_tool_consume,
            "unconsumed approved session tool approval voided by estop must not be consumable after estop release"
        );

        drop(db2);
        srv2.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    fn store_limit_resume(db: &DeskDb) -> (String, String) {
        let (session, _) = db
            .create_session(
                &json!({ "provider": "codex", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "long task" }),
                TurnOrigin::Owner,
            )
            .expect("turn");
        let turn_id = turn["turnId"].as_str().expect("turn id").to_string();
        let resume_at = chrono::Utc::now() + chrono::TimeDelta::hours(1);
        db.fail_session_turn_with_params(FailSessionTurnParams {
            session_id: &session.id,
            thread_id: turn["threadId"].as_str().expect("thread id"),
            turn_id: &turn_id,
            error_code: USAGE_LIMIT_CODE,
            error_message: "usage limit reached",
            file_evidence: None,
            limit: LimitFailure {
                resets_at: Some(resume_at.to_rfc3339()),
                resume: Some(LimitResumeRequest {
                    resume_at: Ok(resume_at),
                    target: LimitResumeTarget::new(
                        &session,
                        LimitResumeAccount {
                            id: None,
                            auth_generation: Some(0),
                        },
                    ),
                    provenance: "owner:1".to_string(),
                    turn_wake: None,
                }),
            },
        })
        .expect("usage limit");
        (session.id, turn_id)
    }

    async fn limit_resume_of(srv: &RunningServer, session_id: &str) -> Value {
        let (st, detail) = srv
            .owner("GET", &format!("/api/sessions/{session_id}"), None)
            .await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        detail["session"]["limitResume"].clone()
    }

    #[tokio::test]
    async fn c19_estop_on_off_cancels_unregistered_session_usage_limit_retry_epoch() {
        let root = temp_dir("retry-epoch");
        let srv = RunningServer::start_in(&root, "retry-epoch", HostMode::Normal).await;
        let (st, body) = srv
            .owner(
                "PATCH",
                "/api/settings",
                Some(&json!({ "sessions": { "limitResumeMode": "auto_resume" } })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        let db = srv.db();
        let (plain, plain_turn) = store_limit_resume(&db);
        let (af_bound, _) = store_limit_resume(&db);
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET af_run = 'run-limit' WHERE id = ?1",
                [&af_bound],
            )?;
            Ok(())
        })
        .expect("bind af run");
        for sid in [&plain, &af_bound] {
            let resume = limit_resume_of(&srv, sid).await;
            assert_eq!(resume["state"], "scheduled", "{sid}: {resume}");
        }

        for is_active in [true, false] {
            let (st, body) = srv
                .owner(
                    "POST",
                    "/api/bots/estop",
                    Some(&json!({ "active": is_active })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let resume = limit_resume_of(&srv, &plain).await;
            assert_eq!(resume["state"], "not_scheduled", "{is_active}: {resume}");
            assert_eq!(resume["reason"], "stopped", "{is_active}: {resume}");
        }

        let late_resume = db.append_limit_resume_turn(&plain, &plain_turn, "continue");
        assert!(
            late_resume.is_err(),
            "lifting the emergency stop must not revive the resume of a chat with no live turn: {late_resume:?}"
        );
        assert_eq!(db.list_turns(&plain).expect("turns").len(), 1);
        let resume = limit_resume_of(&srv, &af_bound).await;
        assert_eq!(resume["state"], "scheduled", "af run chat: {resume}");

        drop(db);
        srv.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_project_pause_and_kill_switch_persist_reboot_and_require_explicit_resume() {
        let root = temp_dir("project-hold-reboot");
        let repo_a = root.join("repo-a");
        let repo_b = root.join("repo-b");
        fs::create_dir_all(&repo_a).expect("mkdir repo-a");
        fs::create_dir_all(&repo_b).expect("mkdir repo-b");

        let srv = RunningServer::start_in(&root, "proj-hold-1", HostMode::Normal).await;
        let db = srv.db();
        let (proj_a, _) = db
            .create_project(&json!({ "name": "proj-a", "path": repo_a.to_string_lossy() }))
            .expect("proj a");
        let (proj_b, _) = db
            .create_project(&json!({ "name": "proj-b", "path": repo_b.to_string_lossy() }))
            .expect("proj b");

        let settings_path = root.join("data").join("settings.json");
        fs::write(
            &settings_path,
            serde_json::to_vec_pretty(&json!({
                "factory": { "enabled": true, "killSwitch": false }
            }))
            .expect("settings json"),
        )
        .expect("write settings");

        let auto_a = db
            .create_automation(&json!({
                "name": "Auto A",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "provider": "claude", "prompt": "run a" },
                "target": { "type": "project", "projectId": proj_a.id }
            }))
            .expect("auto a");

        let (st_pause, _) = srv
            .owner(
                "POST",
                &format!("/api/automations/{}/pause", auto_a.id),
                Some(&json!({ "projectId": proj_a.id })),
            )
            .await;
        assert_eq!(st_pause, StatusCode::OK);

        let (st_ks, _) = srv
            .owner(
                "POST",
                &format!("/api/projects/{}/kill-switch", proj_a.id),
                Some(&json!({})),
            )
            .await;
        assert_eq!(st_ks, StatusCode::OK);

        let (st_run_a, err_run_a) = srv
            .owner(
                "POST",
                &format!("/api/automations/{}/run", auto_a.id),
                Some(&json!({})),
            )
            .await;
        assert_eq!(st_run_a, StatusCode::CONFLICT, "{err_run_a}");
        assert_eq!(err_run_a["error"]["code"], "project_paused");

        drop(db);
        srv.stop().await;

        let srv2 = RunningServer::start_in(&root, "proj-hold-2", HostMode::Normal).await;
        let db2 = srv2.db();

        assert!(db2.get_project(&proj_a.id).expect("proj a").kill_switch);
        assert!(!db2.get_project(&proj_b.id).expect("proj b").kill_switch);

        let (st_run_a2, err_run_a2) = srv2
            .owner(
                "POST",
                &format!("/api/automations/{}/run", auto_a.id),
                Some(&json!({})),
            )
            .await;
        assert_eq!(st_run_a2, StatusCode::CONFLICT, "{err_run_a2}");
        assert_eq!(err_run_a2["error"]["code"], "project_paused");

        let (st_admit_a, err_admit_a) = srv2
            .owner(
                "POST",
                &format!("/api/projects/{}/factory/admit", proj_a.id),
                Some(&json!({ "workKey": "issue:acme/a#1", "title": "blocked" })),
            )
            .await;
        assert_eq!(st_admit_a, StatusCode::CONFLICT, "{err_admit_a}");
        assert_eq!(err_admit_a["error"]["code"], "project_kill_switch_active");

        let (st_resume_a, resumed_a) = srv2
            .owner(
                "POST",
                &format!("/api/projects/{}/factory/resume", proj_a.id),
                Some(&json!({})),
            )
            .await;
        assert_eq!(st_resume_a, StatusCode::OK, "{resumed_a}");
        assert_eq!(resumed_a["killSwitch"], false);

        drop(db2);
        srv2.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_boot_hold_blocks_room_mutations_and_reboot_expires_orphaned_tool_approvals() {
        let root = temp_dir("boot-hold-reboot");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");

        let srv = RunningServer::start_in(&root, "bh-1", HostMode::Normal).await;
        let db = srv.db();
        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "cwd": repo_dir.to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let hash = compute_tool_action_hash(
            &sess.id,
            "turn-bh",
            "codex",
            "req-bh",
            "Edit",
            &json!({ "path": "a.txt" }),
        );
        let now_utc = chrono::Utc::now();
        db.create_session_tool_approval(&CreateSessionToolApprovalInput {
            approval_id: "tapp-c19-bh",
            session_id: &sess.id,
            turn_id: "turn-bh",
            provider: "codex",
            request_id: "req-bh",
            tool_name: "Edit",
            tool_input: &json!({ "path": "a.txt" }),
            risk_level: ToolApprovalRiskLevel::Low,
            security_warning: None,
            action_hash: &hash,
            created_at: &now_utc.to_rfc3339(),
            expires_at: &(now_utc + chrono::Duration::minutes(5)).to_rfc3339(),
        })
        .expect("create tool approval");
        let bot_id = db
            .create_bot(&json!({ "botId": "bot-bh", "slug": "bot-bh", "displayName": "BH" }))
            .expect("bot")["botId"]
            .as_str()
            .expect("bot id")
            .to_string();
        let room_id = db
            .create_or_upsert_p4_room(&json!({ "name": "bh-room", "members": [bot_id] }))
            .expect("room")["roomId"]
            .as_str()
            .expect("room id")
            .to_string();
        drop(db);
        srv.stop().await;

        let srv2 = RunningServer::start_in(&root, "bh-2", HostMode::BootHold).await;
        let db2 = srv2.db();
        let orphaned = db2
            .get_session_tool_approval("tapp-c19-bh")
            .expect("get tapp")
            .expect("exists");
        assert_eq!(orphaned.status, TOOL_APPROVAL_STATUS_EXPIRED);

        for path in [
            format!("/api/rooms/{room_id}/summary-chain"),
            format!("/api/rooms/{room_id}/queue"),
            format!("/api/bots/rooms/{room_id}/summary-chain"),
            format!("/api/bots/rooms/{room_id}/queue"),
        ] {
            let (st, err) = srv2
                .owner("POST", &path, Some(&json!({ "content": "blocked" })))
                .await;
            assert_eq!(st, StatusCode::CONFLICT, "{path}: {err}");
            assert_eq!(err["error"]["code"], "host_boot_hold", "{path}: {err}");
        }

        drop(db2);
        srv2.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_estop_on_off_fences_live_tool_approval_and_expires_unconsumed_approved_row() {
        let root = temp_dir("tool-approval-epoch");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");

        let srv = RunningServer::start_in(&root, "tapp-epoch", HostMode::Normal).await;
        let db = srv.db();
        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": repo_dir.to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'turn-epoch', 'th-epoch', 'running', '2026-12-07T00:00:00Z')",
                af_desk_db::rusqlite::params![sess.id],
            )?;
            Ok(())
        })
        .expect("seed turn-epoch");

        let ctx = TurnToolApprovalContext {
            broker: Arc::clone(&srv.state.batch3_state.session.tool_approvals),
            db: Arc::clone(&db),
            realtime: Arc::clone(&srv.state.batch4_state),
            session_id: sess.id.clone(),
            turn_id: "turn-epoch".to_string(),
            provider: "claude".to_string(),
            public_project_id: None,
            cwd: Some(repo_dir.clone()),
            execution_cwd: None,
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };
        let tool_input = json!({ "file_path": "src/main.rs" });
        let req_task = tokio::spawn({
            let ctx = ctx.clone();
            let tool_input = tool_input.clone();
            async move {
                ctx.request_approval(
                    LiveToolApprovalInput {
                        request_id: "req-epoch-1",
                        tool_name: "Edit",
                        acp_kind: None,
                        tool_input: &tool_input,
                        security_warning: None,
                        origin: ToolApprovalOrigin::Standard,
                    },
                    None,
                )
                .await
            }
        });

        let created = loop {
            let now_rfc = chrono::Utc::now().to_rfc3339();
            let rows = db
                .list_session_tool_approvals(Some(&sess.id), Some("pending"), &now_rfc)
                .expect("list pending");
            if let Some(rec) = rows.into_iter().next() {
                break rec;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };

        let approved = db
            .decide_session_tool_approval(&DecideSessionToolApprovalInput {
                approval_id: &created.approval_id,
                expected_session_id: Some(&sess.id),
                action_hash: &created.action_hash,
                decision: TOOL_APPROVAL_DECISION_APPROVE,
                decision_reason: Some("approved right before estop blink"),
                decided_by: "desktop_owner:local-human",
                now_rfc3339: &chrono::Utc::now().to_rfc3339(),
            })
            .expect("approve in db");
        assert_eq!(approved.status, TOOL_APPROVAL_STATUS_APPROVED);

        db.set_estop(true).expect("estop on");
        db.set_estop(false).expect("estop off");
        srv.state
            .batch3_state
            .session
            .tool_approvals
            .notify_decided(&created.approval_id);

        let verdict = req_task.await.expect("join request_approval");
        assert_eq!(
            verdict,
            ToolApprovalVerdict::Cancelled,
            "estop ON->OFF epoch advance before consume must cancel tool execution"
        );

        let after = db
            .get_session_tool_approval(&created.approval_id)
            .expect("get after")
            .expect("exists");
        assert_eq!(after.status, TOOL_APPROVAL_STATUS_EXPIRED);
        assert!(after.consumed_at.is_none());

        drop(db);
        srv.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_estop_active_allows_af_bound_session_live_tool_approval() {
        let root = temp_dir("af-bound-estop-tapp");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");

        let srv = RunningServer::start_in(&root, "af-estop-tapp", HostMode::Normal).await;
        let db = srv.db();
        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": repo_dir.to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET af_run = 'run-c19-af-bound-1' WHERE id = ?1",
                af_desk_db::rusqlite::params![sess.id],
            )?;
            Ok(())
        })
        .expect("bind trusted af_run column");
        let bound_sess = db.get_session(&sess.id).expect("reload af session");
        assert!(bound_sess.is_af_bound());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'turn-af-estop', 'th-af-estop', 'running', '2026-12-07T00:00:00Z')",
                af_desk_db::rusqlite::params![sess.id],
            )?;
            Ok(())
        })
        .expect("seed turn-af-estop");

        let ctx = TurnToolApprovalContext {
            broker: Arc::clone(&srv.state.batch3_state.session.tool_approvals),
            db: Arc::clone(&db),
            realtime: Arc::clone(&srv.state.batch4_state),
            session_id: sess.id.clone(),
            turn_id: "turn-af-estop".to_string(),
            provider: "claude".to_string(),
            public_project_id: None,
            cwd: Some(repo_dir.clone()),
            execution_cwd: None,
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };
        let tool_input = json!({ "file_path": "src/main.rs" });
        let req_task = tokio::spawn({
            let ctx = ctx.clone();
            let tool_input = tool_input.clone();
            async move {
                ctx.request_approval(
                    LiveToolApprovalInput {
                        request_id: "req-af-estop-1",
                        tool_name: "Edit",
                        acp_kind: None,
                        tool_input: &tool_input,
                        security_warning: None,
                        origin: ToolApprovalOrigin::Standard,
                    },
                    None,
                )
                .await
            }
        });

        let created = loop {
            let now_rfc = chrono::Utc::now().to_rfc3339();
            let rows = db
                .list_session_tool_approvals(Some(&sess.id), Some("pending"), &now_rfc)
                .expect("list pending");
            if let Some(rec) = rows.into_iter().next() {
                break rec;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };

        let (st_estop, estop_body) = srv
            .owner("POST", "/api/bots/estop", Some(&json!({ "active": true })))
            .await;
        assert_eq!(st_estop, StatusCode::OK, "{estop_body}");
        assert_eq!(estop_body["estop"], true);

        let still_pending = db
            .get_session_tool_approval(&created.approval_id)
            .expect("get pending during estop")
            .expect("approval exists");
        assert_eq!(
            still_pending.status, "pending",
            "estop sweep must not expire af_bound session tool approval"
        );

        let (st_dec, dec_body) = srv
            .owner(
                "POST",
                &format!(
                    "/api/sessions/{}/tool-approvals/{}/decision",
                    sess.id, created.approval_id
                ),
                Some(&json!({
                    "decision": TOOL_APPROVAL_DECISION_APPROVE,
                    "actionHash": created.action_hash,
                    "reason": "allow af_bound during estop"
                })),
            )
            .await;
        assert_eq!(st_dec, StatusCode::OK, "{dec_body}");

        let verdict = req_task.await.expect("join af_bound request_approval");
        assert_eq!(
            verdict,
            ToolApprovalVerdict::Allow,
            "af_bound session tool approval must consume as Allow while estop is active"
        );

        let after = db
            .get_session_tool_approval(&created.approval_id)
            .expect("get after consume")
            .expect("exists");
        assert_eq!(after.status, TOOL_APPROVAL_STATUS_CONSUMED);
        assert_eq!(
            after.decision.as_deref(),
            Some(TOOL_APPROVAL_DECISION_APPROVE)
        );
        assert!(after.consumed_at.is_some());

        let reconsume = db
            .consume_approved_session_tool_action(&ConsumeSessionToolApprovalInput {
                approval_id: &created.approval_id,
                session_id: &sess.id,
                turn_id: "turn-af-estop",
                provider: "claude",
                request_id: "req-af-estop-1",
                action_hash: &created.action_hash,
                now_rfc3339: &chrono::Utc::now().to_rfc3339(),
            })
            .expect("re-consume check");
        assert!(
            !reconsume,
            "consumed approval must reject any second consumption attempt"
        );
        let after_reconsume = db
            .get_session_tool_approval(&created.approval_id)
            .expect("get after re-consume attempt")
            .expect("exists");
        assert_eq!(after_reconsume.status, TOOL_APPROVAL_STATUS_CONSUMED);
        assert_eq!(after_reconsume.consumed_at, after.consumed_at);

        drop(db);
        srv.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_global_pause_and_null_project_automation_stop_flags() {
        let root = temp_dir("auto-stop-flags");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");

        let srv = RunningServer::start_in(&root, "auto-flags", HostMode::Normal).await;
        let db = srv.db();
        let data_dir = root.join("data");
        let (proj, _) = db
            .create_project(&json!({
                "name": "flags-proj",
                "path": repo_dir.to_string_lossy(),
            }))
            .expect("create project");
        let auto = db
            .create_automation(&json!({
                "name": "Flags Auto",
                "enabled": true,
                "trigger": { "type": "schedule", "cron": "0 * * * *" },
                "action": { "type": "start_session", "provider": "claude", "prompt": "check" },
                "target": { "type": "project", "projectId": proj.id }
            }))
            .expect("create automation");

        let (sched_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": repo_dir.to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create sched session");
        assert!(sched_sess.project_id.is_none());
        db.create_automation_run_with_details(AutomationRunSpec {
            automation_id: &auto.id,
            project_id: None,
            triggered_by: "schedule",
            status: "running",
            session_id: Some(&sched_sess.id),
            skip_reason: None,
            work_key_override: None,
        })
        .expect("create sched run");

        let (manual_sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": repo_dir.to_string_lossy(),
                    "projectId": proj.id,
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create manual session");
        db.create_automation_run_with_details(AutomationRunSpec {
            automation_id: &auto.id,
            project_id: Some(&proj.id),
            triggered_by: "manual",
            status: "running",
            session_id: Some(&manual_sess.id),
            skip_reason: None,
            work_key_override: None,
        })
        .expect("create manual run");

        let unattended = TurnProvenance::unattended(ElevationGrant::Absent);
        assert_eq!(
            resolve_unattended_automation_stop_flags(&db, &data_dir, &sched_sess, unattended),
            (false, false)
        );
        assert_eq!(
            resolve_unattended_automation_retry_stop_flags(
                &db,
                &data_dir,
                &manual_sess,
                unattended
            ),
            (false, false)
        );

        let (st_gp, _) = srv
            .owner(
                "POST",
                &format!("/api/automations/{}/pause", auto.id),
                Some(&json!({})),
            )
            .await;
        assert_eq!(st_gp, StatusCode::OK);

        assert_eq!(
            resolve_unattended_automation_stop_flags(&db, &data_dir, &sched_sess, unattended),
            (true, false),
            "globally paused automation must block scheduled unattended turn"
        );
        assert_eq!(
            resolve_unattended_automation_stop_flags(&db, &data_dir, &manual_sess, unattended),
            (false, false),
            "manual run remains allowed under _global pause per CONTRACTS 30.3"
        );
        assert_eq!(
            resolve_unattended_automation_retry_stop_flags(
                &db,
                &data_dir,
                &manual_sess,
                unattended
            ),
            (true, false),
            "automatic retry must be blocked under _global pause"
        );

        let (st_gr, _) = srv
            .owner(
                "POST",
                &format!("/api/automations/{}/resume", auto.id),
                Some(&json!({})),
            )
            .await;
        assert_eq!(st_gr, StatusCode::OK);

        let (st_pp, _) = srv
            .owner(
                "POST",
                &format!("/api/automations/{}/pause", auto.id),
                Some(&json!({ "projectId": proj.id })),
            )
            .await;
        assert_eq!(st_pp, StatusCode::OK);

        assert_eq!(
            resolve_unattended_automation_stop_flags(&db, &data_dir, &sched_sess, unattended),
            (false, true),
            "session with project_id=None must resolve effective project_id from automation target"
        );
        assert_eq!(
            resolve_unattended_automation_retry_stop_flags(&db, &data_dir, &sched_sess, unattended),
            (false, true)
        );

        drop(db);
        srv.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_estop_db_rollback_preserves_flags_epoch_and_keeps_live_waiter_unwoken() {
        let root = temp_dir("estop-rollback-live-waiter");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");

        let srv = RunningServer::start_in(&root, "estop-rb", HostMode::Normal).await;
        let db = srv.db();
        let bot = db
            .create_bot(&json!({ "displayName": "Rollback Bot", "role": "ops" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id").to_string();
        let run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "rb" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        let conn_rec = db
            .upsert_connector(&json!({
                "id": "conn-c19-rb",
                "kind": "slack",
                "label": "c19-rb-slack",
                "transportMode": "webhook"
            }))
            .expect("upsert connector");
        let conn_id = conn_rec["id"].as_str().expect("conn id").to_string();
        db.upsert_bot_channel_binding(&bot_id, &conn_id, "send_with_approval", true, &json!({}))
            .expect("bind bot channel");
        let _ = db
            .create_outbound_send_approval(&CreateOutboundSendApprovalInput {
                bot_id: bot_id.clone(),
                run_id: run_id.clone(),
                action_id: Some("send-rb-1".to_string()),
                action_class: "send".to_string(),
                preview: OutboundSendPreviewData {
                    connector_id: conn_id,
                    kind: "slack".to_string(),
                    account_label: "c19-rb-slack".to_string(),
                    recipients_or_target: vec!["#ops".to_string()],
                    subject: None,
                    body_preview: "rollback live waiter check".to_string(),
                    attachment_count: 0,
                    attachment_sha256s: Vec::new(),
                    thread_id: None,
                },
                ttl_ms: Some(300_000),
            })
            .expect("create outbound approval");

        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": repo_dir.to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'turn-rb', 'th-rb', 'running', '2026-12-07T00:00:00Z')",
                af_desk_db::rusqlite::params![sess.id],
            )?;
            Ok(())
        })
        .expect("seed turn-rb");
        let ctx = TurnToolApprovalContext {
            broker: Arc::clone(&srv.state.batch3_state.session.tool_approvals),
            db: Arc::clone(&db),
            realtime: Arc::clone(&srv.state.batch4_state),
            session_id: sess.id.clone(),
            turn_id: "turn-rb".to_string(),
            provider: "claude".to_string(),
            public_project_id: None,
            cwd: Some(repo_dir.clone()),
            execution_cwd: None,
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };
        let tool_input = json!({ "command": "echo rollback" });
        let mut req_task = tokio::spawn({
            let ctx = ctx.clone();
            let tool_input = tool_input.clone();
            async move {
                ctx.request_approval(
                    LiveToolApprovalInput {
                        request_id: "req-rb-1",
                        tool_name: "Bash",
                        acp_kind: None,
                        tool_input: &tool_input,
                        security_warning: None,
                        origin: ToolApprovalOrigin::Standard,
                    },
                    None,
                )
                .await
            }
        });

        let created = loop {
            let now_rfc = chrono::Utc::now().to_rfc3339();
            let rows = db
                .list_session_tool_approvals(Some(&sess.id), Some("pending"), &now_rfc)
                .expect("list pending");
            if let Some(rec) = rows.into_iter().next() {
                break rec;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };

        let (estop_before, _, epoch_before) = db.get_estop_state().expect("estop before");
        assert!(!estop_before);

        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_estop_e2e_rollback \
                 BEFORE UPDATE ON outbound_send_approvals \
                 BEGIN SELECT RAISE(ABORT, 'injected_e2e_estop_rollback'); END;",
            )?;
            Ok(())
        })
        .expect("install rollback trigger");

        let (st_rb, _rb_body) = srv
            .owner("POST", "/api/bots/estop", Some(&json!({ "active": true })))
            .await;
        assert!(
            !st_rb.is_success(),
            "DB rollback during estop activation must return non-2xx error, got {st_rb}"
        );

        let (estop_after_rb, _, epoch_after_rb) = db.get_estop_state().expect("estop after rb");
        assert!(!estop_after_rb);
        assert_eq!(epoch_after_rb, epoch_before);
        let still_pending = db
            .get_session_tool_approval(&created.approval_id)
            .expect("get after rb")
            .expect("exists");
        assert_eq!(still_pending.status, "pending");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(150), &mut req_task)
                .await
                .is_err(),
            "live approval waiter must remain unwoken after DB rollback"
        );

        db.with_write_tx(|tx| {
            tx.execute_batch("DROP TRIGGER fail_estop_e2e_rollback;")?;
            Ok(())
        })
        .expect("drop rollback trigger");

        let (st_ok, ok_body) = srv
            .owner("POST", "/api/bots/estop", Some(&json!({ "active": true })))
            .await;
        assert_eq!(st_ok, StatusCode::OK, "{ok_body}");
        assert_eq!(ok_body["estop"], true);

        let verdict = tokio::time::timeout(std::time::Duration::from_secs(3), req_task)
            .await
            .expect("waiter must wake after atomic estop commit")
            .expect("join req_task");
        assert_eq!(verdict, ToolApprovalVerdict::Cancelled);
        let expired = db
            .get_session_tool_approval(&created.approval_id)
            .expect("get after commit")
            .expect("exists");
        assert_eq!(expired.status, TOOL_APPROVAL_STATUS_EXPIRED);

        drop(db);
        srv.stop().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c19_estop_post_commit_wakes_expired_waiter_even_when_cleanup_sweep_fails() {
        let root = temp_dir("estop-wakeup-cleanup-err");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");

        let srv = RunningServer::start_in(&root, "estop-wake", HostMode::Normal).await;
        let db = srv.db();
        let (proj, _) = db
            .create_project(&json!({
                "name": "wake-proj",
                "path": repo_dir.to_string_lossy(),
            }))
            .expect("create project");
        let auto = db
            .create_automation(&json!({
                "name": "Wake Auto",
                "enabled": true,
                "trigger": { "type": "schedule", "cron": "0 * * * *" },
                "action": { "type": "start_session", "provider": "claude", "prompt": "check" },
                "target": { "type": "project", "projectId": proj.id }
            }))
            .expect("create automation");
        let (sess, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": repo_dir.to_string_lossy(),
                    "projectId": proj.id,
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.create_automation_run_with_details(AutomationRunSpec {
            automation_id: &auto.id,
            project_id: Some(&proj.id),
            triggered_by: "schedule",
            status: "running",
            session_id: Some(&sess.id),
            skip_reason: None,
            work_key_override: None,
        })
        .expect("create running automation run");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'turn-wake', 'th-wake', 'running', '2026-12-07T00:00:00Z')",
                af_desk_db::rusqlite::params![sess.id],
            )?;
            Ok(())
        })
        .expect("seed turn-wake");

        let ctx = TurnToolApprovalContext {
            broker: Arc::clone(&srv.state.batch3_state.session.tool_approvals),
            db: Arc::clone(&db),
            realtime: Arc::clone(&srv.state.batch4_state),
            session_id: sess.id.clone(),
            turn_id: "turn-wake".to_string(),
            provider: "claude".to_string(),
            public_project_id: None,
            cwd: Some(repo_dir.clone()),
            execution_cwd: None,
            shell_sandboxed: true,
            redact_for_record: Arc::new(|name, input| (name.to_string(), input.clone())),
            attempt: Arc::default(),
        };
        let tool_input = json!({ "command": "echo wake" });
        let req_task = tokio::spawn({
            let ctx = ctx.clone();
            let tool_input = tool_input.clone();
            async move {
                ctx.request_approval(
                    LiveToolApprovalInput {
                        request_id: "req-wake-1",
                        tool_name: "Bash",
                        acp_kind: None,
                        tool_input: &tool_input,
                        security_warning: None,
                        origin: ToolApprovalOrigin::Standard,
                    },
                    None,
                )
                .await
            }
        });

        let created = loop {
            let now_rfc = chrono::Utc::now().to_rfc3339();
            let rows = db
                .list_session_tool_approvals(Some(&sess.id), Some("pending"), &now_rfc)
                .expect("list pending");
            if let Some(rec) = rows.into_iter().next() {
                break rec;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };

        let (_, _, epoch_before) = db.get_estop_state().expect("estop before");

        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_cleanup_automation_runs \
                 BEFORE UPDATE ON automation_runs \
                 BEGIN SELECT RAISE(ABORT, 'injected_post_commit_cleanup_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install cleanup failure trigger");

        let sweep_err = activate_estop_and_sweep(
            &db,
            &srv.state.batch3_state.session,
            &srv.state.batch4_state,
        )
        .await
        .expect_err("post-commit cleanup failure must still surface Err");
        assert!(format!("{sweep_err}").contains("injected_post_commit_cleanup_failure"));

        let (estop_after, _, epoch_after) = db.get_estop_state().expect("estop after");
        assert!(estop_after);
        assert_eq!(epoch_after, epoch_before + 1);

        let verdict = tokio::time::timeout(std::time::Duration::from_secs(3), req_task)
            .await
            .expect("committed expired waiter must wake independently of post-commit cleanup error")
            .expect("join req_task");
        assert_eq!(verdict, ToolApprovalVerdict::Cancelled);

        let expired = db
            .get_session_tool_approval(&created.approval_id)
            .expect("get expired")
            .expect("exists");
        assert_eq!(expired.status, TOOL_APPROVAL_STATUS_EXPIRED);

        drop(db);
        srv.stop().await;
        let _ = fs::remove_dir_all(&root);
    }
}
