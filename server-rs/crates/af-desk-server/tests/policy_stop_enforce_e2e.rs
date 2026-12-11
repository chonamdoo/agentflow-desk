#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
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
        .create_session(&json!({
            "title": "Coding AF Session",
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "autonomy": "read_only",
            "cwd": fx.repo.display().to_string(),
        }))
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
        state: Arc::clone(&srv_state.batch3_state),
        realtime: Arc::clone(&srv_state.batch4_state),
        data_dir: srv_state.data_dir.clone().expect("data_dir"),
    };
    let awake_provider = FakePowerStateProvider::new(false, true, 1);
    let power_gate =
        PowerGate::from_provider(Arc::clone(&awake_provider) as Arc<dyn PowerStateProvider>);
    let mut sched_state = AutomationSchedulerState::new(1_760_000_000_000);
    let scheduled =
        run_automation_scheduler_tick(&rt, &power_gate, &mut sched_state, 1_760_000_180_000).await;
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
        run_automation_scheduler_tick(&rt, &power_gate, &mut sched_state, 1_760_000_360_000).await;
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
