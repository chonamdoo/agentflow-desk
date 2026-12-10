#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "policy-provider-model-e2e-token-0123456789";
const POLL_TIMEOUT: Duration = Duration::from_secs(10);

struct ProviderPolicyFx {
    srv: Option<RunningServer>,
    root: PathBuf,
    repo: PathBuf,
    invoke_log: PathBuf,
}

impl ProviderPolicyFx {
    async fn start(script_body: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "af-policy-provider-model-e2e-{}",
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
        fs::write(repo.join("README.md"), "# PR6 Policy E2E\n").expect("write readme");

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
            version: "policy-provider-model-e2e".into(),
            instance_id: "policy-provider-model-e2e".into(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv =
            spawn_server_with_isolated_discovery(cfg, home.clone(), discovery_bin.clone(), true)
                .await
                .expect("spawn server");
        let invoke_log = root.join("invocations.log");
        let cli = root.join("fake-provider.sh");
        write_executable(
            &cli,
            &script_body.replace("__LOG__", &invoke_log.display().to_string()),
        );
        srv.set_test_provider_bin(Some(cli));

        Self {
            srv: Some(srv),
            root,
            repo,
            invoke_log,
        }
    }

    fn db(&self) -> DeskDb {
        let migrations = af_desk_db::test_support::migrations_dir();
        DeskDb::open(&self.root.join("data/agentflow.db"), Some(&migrations)).expect("open db")
    }

    fn invocation_lines(&self) -> Vec<String> {
        fs::read_to_string(&self.invoke_log)
            .map(|s| {
                s.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_with_token(method, path, body, TOKEN).await
    }

    async fn req_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        bearer: &str,
    ) -> (StatusCode, Value) {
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
            .header("authorization", format!("Bearer {bearer}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        let json: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        (status, json)
    }

    async fn wait_bot_terminal(&self, bot_id: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                .await;
            if st == StatusCode::OK
                && let Some(arr) = body.get("messages").and_then(Value::as_array)
                && let Some(last) = arr.iter().rev().find(|m| m["role"] == "assistant")
                && matches!(last["phase"].as_str(), Some("done" | "failed"))
            {
                return last.clone();
            }
            assert!(Instant::now() < deadline, "bot {bot_id} did not settle");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn wait_session_terminal(&self, sid: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            if st == StatusCode::OK
                && let Some(turns) = body.get("turns").and_then(Value::as_array)
                && let Some(last) = turns.last()
                && matches!(
                    last["status"].as_str(),
                    Some("completed" | "failed" | "interrupted")
                )
            {
                return body;
            }
            assert!(Instant::now() < deadline, "session {sid} did not settle");
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }
}

impl Drop for ProviderPolicyFx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    let mut perms = fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

const DEFAULT_FAKE_SCRIPT: &str = r#"#!/bin/sh
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "__LOG__"
case "$*" in
  *"--model unsupported-codex-model"*|*"-m unsupported-codex-model"*)
    printf '%s\n' "The 'unsupported-codex-model' model is not supported when using Codex." >&2
    exit 1
    ;;
  *"--model claude-opus-4-6"*)
    printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"rateLimitType":"seven_day_opus","status":"rejected","resetsAt":"2099-01-01T00:00:00Z"}}'
    printf '%s\n' '{"type":"result","is_error":true,"result":"You have hit your limit · resets 2099-01-01T00:00:00Z"}'
    exit 0
    ;;
esac
case "$*" in
  *"exec"*)
    printf '%s\n' '{"type":"thread.started","thread_id":"codex-th-1"}'
    printf '%s\n' '{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"codex ok"}}'
    printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
    ;;
  *)
    printf '%s\n' '{"type":"result","result":"claude ok","session_id":"claude-s-1"}'
    ;;
esac
exit 0
"#;

#[tokio::test]
async fn b1_initial_allowlist_default_models_and_new_account_seeding() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;

    let (st, initial_unregistered_deny) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "unregistered-pr6-model-xyz",
                "text": "INITIAL_UNREGISTERED_SHOULD_FAIL",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{initial_unregistered_deny}");
    assert_eq!(
        initial_unregistered_deny["error"]["code"],
        "model_not_allowed"
    );
    assert_eq!(fx.invocation_lines().len(), 0);

    let (st, builtin_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "text": "INITIAL_BUILTIN_MODEL_OK",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{builtin_sess}");
    let builtin_sid = builtin_sess["sessionId"].as_str().expect("sid").to_string();
    let builtin_settled = fx.wait_session_terminal(&builtin_sid).await;
    assert_eq!(
        builtin_settled["turns"][0]["status"], "completed",
        "{builtin_settled}"
    );
    assert_eq!(fx.invocation_lines().len(), 1);

    let (st, created_acc) = fx
        .req(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-b1-new",
                "providerKind": "claude",
                "label": "B1 New Account",
                "authMode": "subscription_cli"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_acc}");
    let (st, new_acc_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "acc-b1-new",
                "text": "NEW_ACCOUNT_AUTO_ALLOWLIST_OK",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{new_acc_sess}");
    let new_acc_sid = new_acc_sess["sessionId"].as_str().expect("sid").to_string();
    let new_acc_settled = fx.wait_session_terminal(&new_acc_sid).await;
    assert_eq!(
        new_acc_settled["turns"][0]["status"], "completed",
        "{new_acc_settled}"
    );
    assert_eq!(fx.invocation_lines().len(), 2);

    fx.shutdown().await;
}

#[tokio::test]
async fn p3_p4_p5_enforces_disabled_allowlist_default_model_no_fallback_and_owner_only_settings() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;

    let (st, bot_created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "pr6-codex-bot",
                "slug": "pr6-codex-bot",
                "displayName": "PR6 Codex Bot",
                "agentHarness": "codex",
                "model": "gpt-5.4",
                "instructionsMd": "PR6 bot"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_created}");
    let default_sub = fx
        .db()
        .get_bot_subagent_config("pr6-codex-bot")
        .expect("read subagent config");
    assert!(default_sub.is_none());
    let fallback_cfg = af_desk_db::read_bots::BotSubagentConfig::default();
    assert_eq!(fallback_cfg.mode, af_desk_db::read_bots::SUBAGENT_MODE_OFF);
    assert!(!fallback_cfg.failover_on_limit);

    let (st, auto_codex) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "PR6 Codex Auto",
                "enabled": true,
                "action": { "prompt": "PR6_CODEX_AUTO", "provider": "codex" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_codex}");
    let auto_codex_id = auto_codex["id"].as_str().expect("auto id").to_string();

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": ["codex"] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, auto_deny) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_codex_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{auto_deny}");
    assert_eq!(auto_deny["error"]["code"], "provider_disabled");

    let (st, msg_resp) = fx
        .req(
            Method::POST,
            "/api/bots/pr6-codex-bot/messages",
            Some(json!({ "content": "PR6_BOT_BLOCKED" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{msg_resp}");
    let bot_msg = fx.wait_bot_terminal("pr6-codex-bot").await;
    assert_eq!(bot_msg["phase"], "failed", "{bot_msg}");
    assert_eq!(bot_msg["reasonCode"], "provider_disabled", "{bot_msg}");
    assert_eq!(fx.invocation_lines().len(), 0);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "disabled": [],
                    "defaultModels": { "claude": null },
                    "allowlist": [
                        { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" },
                        { "provider": "codex", "model": "unsupported-codex-model", "account": "default" },
                        { "provider": "claude", "model": "claude-opus-4-6", "account": "default" }
                    ],
                    "accountFailover": {
                        "claude": {
                            "autoDowngradeModelOnLimit": true,
                            "fallbackModels": ["claude-sonnet-4-6"]
                        }
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, model_deny) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-haiku-4-5",
                "text": "SHOULD_NOT_RUN",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{model_deny}");
    assert_eq!(model_deny["error"]["code"], "model_not_allowed");

    let (st, no_default_auto) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "PR6 Claude Default Auto",
                "enabled": true,
                "action": { "prompt": "PR6_CLAUDE_AUTO_PROMPT", "provider": "claude" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{no_default_auto}");
    let claude_auto_id = no_default_auto["id"].as_str().expect("id").to_string();

    let (st, missing_default_deny) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{claude_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{missing_default_deny}");
    assert_eq!(missing_default_deny["error"]["code"], "model_not_allowed");
    assert_eq!(fx.invocation_lines().len(), 0);

    let (st, issued) = fx
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let (st, exchanged) = fx
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": "pr6-mobile-device",
                "deviceName": "PR6 Mobile",
                "platform": "ios"
            })),
            "",
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    let mobile_token = exchanged["sessionToken"]
        .as_str()
        .expect("mobile sessionToken")
        .to_string();

    let (st, mobile_allowlist_deny) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "allowlist": [
                        { "provider": "claude", "model": "claude-haiku-4-5", "account": "default" }
                    ]
                }
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mobile_allowlist_deny}");
    assert_eq!(mobile_allowlist_deny["error"]["code"], "owner_required");

    let (st, mobile_default_deny) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "defaultModels": { "claude": "claude-haiku-4-5" }
                }
            })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mobile_default_deny}");
    assert_eq!(mobile_default_deny["error"]["code"], "owner_required");

    let (st, mobile_null_providers_deny) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": null })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mobile_null_providers_deny}");
    assert_eq!(
        mobile_null_providers_deny["error"]["code"],
        "owner_required"
    );

    let (st, owner_null_providers_deny) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": null })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{owner_null_providers_deny}");
    assert_eq!(
        owner_null_providers_deny["error"]["code"],
        "invalid_settings_patch"
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "defaultModels": {
                        "claude": "claude-sonnet-4-6"
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, auto_ok) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{claude_auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{auto_ok}");
    let auto_sid = auto_ok["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let auto_settled = fx.wait_session_terminal(&auto_sid).await;
    assert_eq!(
        auto_settled["turns"][0]["status"], "completed",
        "{auto_settled}"
    );
    let invs_after_auto = fx.invocation_lines();
    assert_eq!(invs_after_auto.len(), 1, "{invs_after_auto:?}");
    assert!(
        invs_after_auto[0].contains("--model claude-sonnet-4-6"),
        "{invs_after_auto:?}"
    );

    let (st, codex_unsup_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "model": "unsupported-codex-model",
                "text": "TRIGGER_UNSUPPORTED_MODEL",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{codex_unsup_sess}");
    let codex_sid = codex_unsup_sess["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let codex_settled = fx.wait_session_terminal(&codex_sid).await;
    assert_eq!(
        codex_settled["turns"][0]["status"], "failed",
        "{codex_settled}"
    );
    let invs_after_unsup = fx.invocation_lines();
    assert_eq!(
        invs_after_unsup.len(),
        2,
        "unsupported_model must not retry with fallback model: {invs_after_unsup:?}"
    );

    let (st, opus_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-opus-4-6",
                "text": "TRIGGER_PER_MODEL_LIMIT",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{opus_sess}");
    let opus_sid = opus_sess["sessionId"].as_str().expect("sid").to_string();
    let opus_settled = fx.wait_session_terminal(&opus_sid).await;
    assert_eq!(
        opus_settled["turns"][0]["status"], "failed",
        "{opus_settled}"
    );
    let invs_after_limit = fx.invocation_lines();
    assert_eq!(
        invs_after_limit.len(),
        3,
        "autoDowngradeModelOnLimit must be locked false with zero downgrade retries: {invs_after_limit:?}"
    );

    fx.shutdown().await;
}

const FAILOVER_FAKE_SCRIPT: &str = r#"#!/bin/sh
printf 'dir=%s args=%s\n' "${CLAUDE_CONFIG_DIR:-default}" "$(printf '%s ' "$@" | tr '\n' ' ')" >> "__LOG__"
case "${CLAUDE_CONFIG_DIR:-}" in
  *acc-m8-primary*)
    printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"rateLimitType":"five_hour","status":"rejected","resetsAt":"2099-01-01T00:00:00Z"}}'
    printf '%s\n' '{"type":"result","is_error":true,"result":"You have hit your limit · resets 2099-01-01T00:00:00Z"}'
    exit 0
    ;;
  *)
    printf '%s\n' '{"type":"result","result":"backup ok","session_id":"claude-backup-s1"}'
    exit 0
    ;;
esac
"#;

#[tokio::test]
async fn m8_session_backup_account_failover_enforces_allowlist_without_polluting_session() {
    let fx = ProviderPolicyFx::start(FAILOVER_FAKE_SCRIPT).await;
    for (id, label) in [
        ("acc-m8-primary", "M8 Primary"),
        ("acc-m8-backup-unlisted", "M8 Backup Unlisted"),
        ("acc-m8-backup-listed", "M8 Backup Listed"),
    ] {
        let profile_dir = fx.root.join("data").join("profiles").join(id);
        fs::create_dir_all(&profile_dir).expect("mkdir profile");
        let (st, created) = fx
            .req(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": id,
                    "providerKind": "claude",
                    "label": label,
                    "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir",
                    "profileDir": format!("profiles/{id}")
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "allowlist": [
                        { "provider": "claude", "model": "claude-sonnet-4-6", "account": "acc-m8-primary" }
                    ],
                    "accountFailover": {
                        "claude": {
                            "autoSwitchOnLimit": true,
                            "backupAccountIds": ["acc-m8-backup-unlisted"]
                        }
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sess_unlisted) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "acc-m8-primary",
                "text": "M8_UNLISTED_BACKUP_MUST_FAIL",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_unlisted}");
    let sid_unlisted = sess_unlisted["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let settled_unlisted = fx.wait_session_terminal(&sid_unlisted).await;
    assert_eq!(
        settled_unlisted["turns"][0]["status"], "failed",
        "{settled_unlisted}"
    );
    let stored_unlisted = fx.db().get_session(&sid_unlisted).expect("get session");
    assert_eq!(
        stored_unlisted.account_id.as_deref(),
        Some("acc-m8-primary"),
        "denied backup account must not overwrite sessions.account_id"
    );
    let invs_unlisted = fx.invocation_lines();
    assert_eq!(invs_unlisted.len(), 1, "{invs_unlisted:?}");
    assert!(
        !invs_unlisted
            .iter()
            .any(|l| l.contains("acc-m8-backup-unlisted")),
        "{invs_unlisted:?}"
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "allowlist": [
                        { "provider": "claude", "model": "claude-sonnet-4-6", "account": "acc-m8-primary" },
                        { "provider": "claude", "model": "claude-sonnet-4-6", "account": "acc-m8-backup-listed" }
                    ],
                    "accountFailover": {
                        "claude": {
                            "autoSwitchOnLimit": true,
                            "backupAccountIds": ["acc-m8-backup-unlisted", "acc-m8-backup-listed"]
                        }
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sess_listed) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "acc-m8-primary",
                "text": "M8_LISTED_BACKUP_MUST_SUCCEED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_listed}");
    let sid_listed = sess_listed["sessionId"].as_str().expect("sid").to_string();
    let settled_listed = fx.wait_session_terminal(&sid_listed).await;
    assert_eq!(
        settled_listed["turns"][0]["status"], "completed",
        "{settled_listed}"
    );
    let stored_listed = fx.db().get_session(&sid_listed).expect("get session");
    assert_eq!(
        stored_listed.account_id.as_deref(),
        Some("acc-m8-backup-listed"),
        "listed backup account must become active session account"
    );
    let invs_listed = fx.invocation_lines();
    assert!(
        invs_listed
            .iter()
            .any(|l| l.contains("acc-m8-backup-listed"))
            && !invs_listed
                .iter()
                .any(|l| l.contains("acc-m8-backup-unlisted")),
        "{invs_listed:?}"
    );

    fx.shutdown().await;
}
