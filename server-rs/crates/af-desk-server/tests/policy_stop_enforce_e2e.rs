#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch3::ActiveTurnHandle;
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
        let srv = spawn_server_with_isolated_discovery(cfg, home, discovery_bin, true)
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

    async fn wait_for_pid(&self) -> u32 {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            if let Ok(raw) = fs::read_to_string(&self.pid_file)
                && let Ok(pid) = raw.trim().parse::<u32>()
                && pid > 1
            {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for fake provider pid file"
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
            "#!/bin/sh\necho invoked >> '{}'\necho $$ > '{}'\nsleep 30\nprintf '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"late\"}}\\n'\nexit 0\n",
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

    let (st, running_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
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

    let child_pid = fx.wait_for_pid().await;
    assert!(is_pid_alive(child_pid), "fake provider must be running");

    let db = fx.db();
    let (af_sess, _) = db
        .create_session(&json!({
            "title": "Coding AF Session",
            "provider": "claude",
            "cwd": fx.repo.display().to_string(),
            "afRun": "run-coding-123",
            "status": "running",
        }))
        .expect("create af-bound session");
    let (af_cancel_tx, mut af_cancel_rx) = tokio::sync::oneshot::channel::<()>();
    {
        let mut guard = fx
            .srv
            .as_ref()
            .expect("server")
            .batch3_state()
            .active_turns
            .lock()
            .expect("active_turns lock");
        guard.insert(
            af_sess.id.clone(),
            ActiveTurnHandle {
                turn_id: "turn-af-1".to_string(),
                cancel_tx: af_cancel_tx,
                af_bound: true,
            },
        );
    }

    let (st, estop_res) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_res}");

    let deadline = Instant::now() + POLL_TIMEOUT;
    while is_pid_alive(child_pid) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for estop sweep to terminate child pid {child_pid}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert!(
        matches!(
            af_cancel_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ),
        "af-bound session must NOT receive cancellation on estop sweep"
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
    let estop_interrupt_ev = events.iter().find(|ev| {
        ev.session_id.as_deref() == Some(running_sid.as_str())
            && ev.event_type == "agent.turn.completed"
            && ev.payload["interrupted"] == json!(true)
            && ev.payload["reason"] == json!("estop_active")
    });
    assert!(
        estop_interrupt_ev.is_some(),
        "expected agent.turn.completed with interrupted=true and reason=estop_active for {running_sid}; events={events:?}"
    );

    fx.shutdown().await;
}
