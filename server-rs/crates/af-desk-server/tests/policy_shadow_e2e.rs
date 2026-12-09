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

    async fn wait_bot_message_done(&self, bot_id: &str, message_id: &str) {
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
                    assert_eq!(
                        phase, "done",
                        "expected bot turn done in shadow mode: {msg}"
                    );
                    return;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for bot message {message_id}: {body}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    fn shadow_events(&self) -> Vec<EventRecord> {
        self.db()
            .list_events_after(0, 500)
            .expect("list events")
            .into_iter()
            .filter(|ev| ev.event_type == POLICY_SHADOW_MISMATCH_EVENT_TYPE)
            .collect()
    }

    async fn wait_for_shadow_event<F>(&self, label: &str, predicate: F) -> EventRecord
    where
        F: Fn(&EventRecord) -> bool,
    {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            if let Some(ev) = self.shadow_events().into_iter().find(|e| predicate(e)) {
                return ev;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for shadow mismatch event '{label}'; got={:?}",
                self.shadow_events()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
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
    assert_eq!(st, StatusCode::CREATED, "{estop_sess}");
    let estop_sid = estop_sess["sessionId"].as_str().expect("estop sessionId");
    fx.wait_session_done(estop_sid).await;
    let sess_ev = fx
        .wait_for_shadow_event("session_turn estop", |ev| {
            ev.session_id.as_deref() == Some(estop_sid)
                && ev.payload["site"].as_str() == Some("session_turn")
        })
        .await;
    assert_eq!(sess_ev.payload["policyDecision"], "deny");
    assert_eq!(sess_ev.payload["policyDenyReason"], "estop_active");
    assert_eq!(
        sess_ev.payload["mismatches"],
        json!(["policy_deny_but_actual_start"])
    );
    assert_eq!(sess_ev.payload["actualWillStart"], true);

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
    assert_eq!(st, StatusCode::OK, "{estop_auto_run}");
    let estop_auto_sid = estop_auto_run["sessionId"]
        .as_str()
        .expect("estop auto sessionId");
    fx.wait_session_done(estop_auto_sid).await;
    let auto_estop_ev = fx
        .wait_for_shadow_event("automation_run estop", |ev| {
            ev.payload["site"].as_str() == Some("automation_run")
                && ev.payload["referenceId"].as_str() == Some(estop_auto_id)
        })
        .await;
    assert_eq!(auto_estop_ev.payload["policyDecision"], "deny");
    assert_eq!(auto_estop_ev.payload["policyDenyReason"], "estop_active");
    assert_eq!(
        auto_estop_ev.payload["mismatches"],
        json!(["policy_deny_but_actual_start"])
    );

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
    assert_eq!(st, StatusCode::OK, "{codex_run}");
    let codex_auto_sid = codex_run["sessionId"]
        .as_str()
        .expect("codex auto sessionId");
    fx.wait_session_done(codex_auto_sid).await;
    let auto_prov_ev = fx
        .wait_for_shadow_event("automation_run provider_disabled", |ev| {
            ev.payload["site"].as_str() == Some("automation_run")
                && ev.payload["referenceId"].as_str() == Some(codex_auto_id)
        })
        .await;
    assert_eq!(auto_prov_ev.payload["policyDecision"], "deny");
    assert_eq!(
        auto_prov_ev.payload["policyDenyReason"],
        "provider_disabled"
    );
    assert_eq!(
        auto_prov_ev.payload["mismatches"],
        json!(["policy_deny_but_actual_start"])
    );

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
    fx.wait_bot_message_done("shadow-codex-bot", codex_bot_msg_id)
        .await;
    let bot_ev = fx
        .wait_for_shadow_event("bot_turn provider_disabled", |ev| {
            ev.payload["site"].as_str() == Some("bot_turn")
                && ev.payload["botId"].as_str() == Some("shadow-codex-bot")
        })
        .await;
    assert_eq!(bot_ev.payload["policyDecision"], "deny");
    assert_eq!(bot_ev.payload["policyDenyReason"], "provider_disabled");
    assert_eq!(bot_ev.payload["actualProvider"], "claude");
    assert_eq!(
        bot_ev.payload["mismatches"],
        json!(["policy_deny_but_actual_start"])
    );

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
    assert_eq!(st, StatusCode::OK, "{git_write}");
    let git_ev = fx
        .wait_for_shadow_event("agent_config_write protected_path", |ev| {
            ev.payload["site"].as_str() == Some("agent_config_write")
        })
        .await;
    assert_eq!(git_ev.payload["policyDecision"], "deny");
    assert_eq!(git_ev.payload["policyDenyReason"], "protected_path");
    assert_eq!(
        git_ev.payload["mismatches"],
        json!(["policy_deny_but_actual_start"])
    );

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
    let elev_ev = fx
        .wait_for_shadow_event("automation_run autonomy_mismatch", |ev| {
            ev.payload["site"].as_str() == Some("automation_run")
                && ev.payload["referenceId"].as_str() == Some(full_auto_id)
        })
        .await;
    assert_eq!(elev_ev.payload["policyDecision"], "allow");
    assert_eq!(elev_ev.payload["policyAutonomy"], "supervised");
    assert_eq!(elev_ev.payload["actualAutonomy"], "full");
    assert_eq!(elev_ev.payload["mismatches"], json!(["autonomy_mismatch"]));

    fx.shutdown().await;
}
