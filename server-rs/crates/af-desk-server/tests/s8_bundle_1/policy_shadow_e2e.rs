#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::{DeskDb, EventRecord};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::policy_shadow::POLICY_SHADOW_MISMATCH_EVENT_TYPE;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "policy-shadow-e2e-token-0123456789abcdef";
const POLL_TIMEOUT: Duration = Duration::from_secs(10);
const QUIET_WINDOW: Duration = Duration::from_millis(500);

struct ShadowFx {
    srv: Option<RunningServer>,
    root: PathBuf,
    repo: PathBuf,
}

impl ShadowFx {
    async fn start() -> Self {
        let root =
            std::env::temp_dir().join(format!("af-policy-shadow-e2e-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let repo = root.join("repo");
        let home = root.join("home");
        let discovery_bin = root.join("discovery-bin");
        for dir in [&data, &lock, &repo, &home, &discovery_bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
        fs::write(
            repo.join(".git/config"),
            "[core]\n\trepositoryformatversion = 0\n",
        )
        .expect("write git config");
        fs::write(repo.join("README.md"), "# Shadow E2E Repo\n").expect("write readme");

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
            version: "policy-shadow-e2e".into(),
            instance_id: "policy-shadow-e2e".into(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home, discovery_bin, true)
            .await
            .expect("spawn server");
        let cli = root.join("fake-provider.sh");
        write_fake_provider_script(&cli);
        srv.set_test_provider_bin(Some(cli));

        let fx = Self {
            srv: Some(srv),
            root,
            repo,
        };
        let (st, proj) = fx
            .req(
                Method::POST,
                "/api/projects",
                Some(json!({
                    "id": "proj-shadow",
                    "name": "ShadowProj",
                    "path": fx.repo.display().to_string(),
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{proj}");
        fx
    }

    fn db(&self) -> DeskDb {
        let migrations = af_desk_db::test_support::migrations_dir();
        DeskDb::open(&self.root.join("data/agentflow.db"), Some(&migrations)).expect("open db")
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

    async fn wait_session_done(&self, session_id: &str) {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/sessions/{session_id}"), None)
                .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let status = body["session"]["status"]
                .as_str()
                .or_else(|| body["status"].as_str())
                .unwrap_or("");
            if matches!(status, "idle" | "completed" | "failed" | "stopped") {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for session {session_id}: {body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn wait_bot_message_terminal(&self, bot_id: &str, message_id: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let found = body["messages"].as_array().and_then(|arr| {
                arr.iter()
                    .find(|m| m["messageId"].as_str() == Some(message_id))
            });
            if let Some(msg) = found {
                let phase = msg["phase"].as_str().unwrap_or("");
                if matches!(phase, "done" | "failed" | "cancelled") {
                    return msg.clone();
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for bot message {message_id}: {body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn wait_bot_message_done(&self, bot_id: &str, message_id: &str) {
        let msg = self.wait_bot_message_terminal(bot_id, message_id).await;
        assert_eq!(
            msg["phase"].as_str(),
            Some("done"),
            "expected bot turn done in shadow mode: {msg}"
        );
    }

    fn shadow_events(&self) -> Vec<EventRecord> {
        self.db()
            .list_events_after(0, 500)
            .expect("list events")
            .into_iter()
            .filter(|ev| ev.event_type == POLICY_SHADOW_MISMATCH_EVENT_TYPE)
            .collect()
    }

    async fn assert_no_shadow_events_for(&self, label: &str, window: Duration) {
        let deadline = Instant::now() + window;
        loop {
            let events = self.shadow_events();
            assert!(
                events.is_empty(),
                "{label}: expected 0 shadow mismatches, got: {events:?}"
            );
            if Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }
}

impl Drop for ShadowFx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_fake_provider_script(path: &Path) {
    let script = r#"#!/bin/sh
printf '{"type":"result","subtype":"success","result":"ok"}\n'
exit 0
"#;
    fs::write(path, script).expect("write fake provider script");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

#[tokio::test]
async fn policy_shadow_records_exact_mismatch_payloads_and_stays_silent_on_normal_runs_e2e() {
    let fx = ShadowFx::start().await;

    let (st, normal_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "text": "normal shadow session",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{normal_sess}");
    let normal_sid = normal_sess["sessionId"].as_str().expect("sessionId");
    fx.wait_session_done(normal_sid).await;

    let (st, bot_res) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "shadow-claude-bot",
                "slug": "shadow-claude-bot",
                "displayName": "Shadow Claude Bot",
                "agentHarness": "claude",
                "model": "claude-sonnet-4-6",
                "instructionsMd": "Normal bot",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_res}");

    let (st, bot_msg) = fx
        .req(
            Method::POST,
            "/api/bots/shadow-claude-bot/messages",
            Some(json!({ "content": "normal bot turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_msg}");
    let assistant_id = bot_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant messageId");
    fx.wait_bot_message_done("shadow-claude-bot", assistant_id)
        .await;

    let (st, normal_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Shadow Normal Auto",
                "enabled": true,
                "action": {
                    "prompt": "normal auto",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{normal_auto}");
    let normal_auto_id = normal_auto["id"].as_str().expect("auto id");
    let (st, normal_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{normal_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{normal_run}");
    let normal_auto_sid = normal_run["sessionId"].as_str().expect("auto sessionId");
    fx.wait_session_done(normal_auto_sid).await;
    fx.assert_no_shadow_events_for("normal session, bot, and automation", QUIET_WINDOW)
        .await;

    let (st, _) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, estop_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "text": "session under estop",
                "cwd": fx.repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_sess}");
    assert_eq!(estop_sess["error"]["code"], "estop_active");

    let (st, estop_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Shadow Estop Auto",
                "enabled": true,
                "action": {
                    "prompt": "auto under estop",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{estop_auto}");
    let estop_auto_id = estop_auto["id"].as_str().expect("estop auto id");
    let (st, estop_auto_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{estop_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_auto_run}");
    assert_eq!(estop_auto_run["error"]["code"], "estop_active");
    fx.assert_no_shadow_events_for("estop enforced with zero stop mismatches", QUIET_WINDOW)
        .await;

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
            Some(json!({ "providers": { "disabled": ["codex"] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, codex_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Shadow Codex Auto",
                "enabled": true,
                "action": {
                    "prompt": "codex disabled auto",
                    "provider": "codex",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{codex_auto}");
    let codex_auto_id = codex_auto["id"].as_str().expect("codex auto id");
    let (st, codex_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{codex_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{codex_run}");
    assert_eq!(codex_run["error"]["code"], "provider_disabled");

    let (st, codex_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "shadow-codex-bot",
                "slug": "shadow-codex-bot",
                "displayName": "Shadow Codex Bot",
                "agentHarness": "codex",
                "model": "gpt-5.4",
                "instructionsMd": "Codex bot",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{codex_bot}");
    let (st, codex_bot_msg) = fx
        .req(
            Method::POST,
            "/api/bots/shadow-codex-bot/messages",
            Some(json!({ "content": "codex bot fallback turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{codex_bot_msg}");
    let codex_bot_msg_id = codex_bot_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("codex bot messageId");
    let codex_bot_terminal = fx
        .wait_bot_message_terminal("shadow-codex-bot", codex_bot_msg_id)
        .await;
    assert_eq!(
        codex_bot_terminal["phase"], "failed",
        "{codex_bot_terminal}"
    );
    assert_eq!(
        codex_bot_terminal["reasonCode"], "provider_disabled",
        "{codex_bot_terminal}"
    );
    fx.assert_no_shadow_events_for(
        "provider_disabled enforced with zero provider mismatches",
        QUIET_WINDOW,
    )
    .await;

    let git_cfg_path = fx.repo.join(".git").join("config");
    let git_cfg_before = fs::read_to_string(&git_cfg_path).ok();
    let (st, git_write) = fx
        .req(
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "project",
                "projectId": "proj-shadow",
                "path": ".git/config",
                "content": "# shadow probe\n",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{git_write}");
    assert_eq!(git_write["error"]["code"], "forbidden_file", "{git_write}");
    assert_eq!(fs::read_to_string(&git_cfg_path).ok(), git_cfg_before);
    fx.assert_no_shadow_events_for(
        "protected_path enforced with zero agent_config_write mismatches",
        QUIET_WINDOW,
    )
    .await;

    let (st, full_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Shadow Full Auto",
                "enabled": true,
                "approvedAutonomy": "full",
                "action": {
                    "prompt": "auto full elevation",
                    "provider": "claude",
                },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{full_auto}");
    let full_auto_id = full_auto["id"].as_str().expect("full auto id");
    let (st, full_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{full_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{full_run}");
    let full_auto_sid = full_run["sessionId"].as_str().expect("full auto sessionId");
    fx.wait_session_done(full_auto_sid).await;
    let (st, full_auto_session) = fx
        .req(Method::GET, &format!("/api/sessions/{full_auto_sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{full_auto_session}");
    assert_eq!(
        full_auto_session["session"]["autonomy"], "full",
        "{full_auto_session}"
    );
    fx.assert_no_shadow_events_for(
        "automation_run autonomy enforced with zero autonomy mismatches",
        QUIET_WINDOW,
    )
    .await;

    fx.shutdown().await;
}

#[tokio::test]
async fn workflow_step_shadow_uses_the_bot_default_provider_and_records_no_false_mismatch_e2e() {
    let fx = ShadowFx::start().await;

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": ["claude"] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "wf-default-bot",
                "slug": "wf-default-bot",
                "displayName": "Workflow Default Bot"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, wf) = fx
        .req(
            Method::POST,
            "/api/bots/wf-default-bot/workflows",
            Some(json!({
                "workflowId": "wf-default",
                "name": "Default Provider Workflow",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate-1",
                        "kind": "ask_owner",
                        "question": "Proceed?",
                        "outputKey": "d1"
                    },
                    {
                        "stepName": "gate-2",
                        "kind": "ask_owner",
                        "question": "Finish?",
                        "outputKey": "d2"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{wf}");

    let (st, started) = fx
        .req(
            Method::POST,
            "/api/bots/wf-default-bot/workflows/wf-default/run",
            Some(json!({ "workflowRunId": "wf-default-run" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();

    let (st, advanced) = fx
        .req(
            Method::POST,
            &format!("/api/bots/workflows/wf-default-run/handoffs/{hid}/complete"),
            Some(json!({ "approved": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{advanced}");

    fx.assert_no_shadow_events_for(
        "workflow start and advance on the bot default provider",
        QUIET_WINDOW,
    )
    .await;
    fx.shutdown().await;
}
