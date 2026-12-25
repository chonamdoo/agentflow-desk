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
        Self::start_with_settings(script_body, None).await
    }

    async fn start_with_settings(script_body: &str, initial_settings: Option<Value>) -> Self {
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
        if let Some(settings) = initial_settings {
            fs::write(
                data.join("settings.json"),
                serde_json::to_vec_pretty(&settings).expect("encode initial settings"),
            )
            .expect("write initial settings.json");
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
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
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

    let (st, mobile_sandbox) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({"providers":{"agyReadOnlySandbox":true}})),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mobile_sandbox}");
    assert_eq!(mobile_sandbox["error"]["code"], "owner_required");
    let (st, preflight) = fx
        .req_with_token(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({"surface":"session","provider":"claude","model":"not-listed"})),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{preflight}");
    assert_eq!(preflight["code"], "model_not_allowed");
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

fn login_dir_of(invocation: &str) -> &str {
    invocation
        .split_once(" args=")
        .map_or(invocation, |(dir, _)| dir)
}

const FAILOVER_FAKE_SCRIPT: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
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
        invs_unlisted
            .iter()
            .all(|l| login_dir_of(l).ends_with("/profiles/acc-m8-primary")),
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
        settled_listed["turns"][0]["status"], "failed",
        "{settled_listed}"
    );
    let stored_before = fx.db().get_session(&sid_listed).expect("get session");
    assert_eq!(
        stored_before.account_id.as_deref(),
        Some("acc-m8-primary"),
        "subscription auto-failover must remain unconditionally blocked"
    );
    let invs_before = fx.invocation_lines();
    assert!(
        invs_before
            .iter()
            .all(|l| login_dir_of(l).ends_with("/profiles/acc-m8-primary")),
        "{invs_before:?}"
    );
    let (sw_st, sw_body) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid_listed}/switch-account"),
            Some(json!({ "accountId": "acc-m8-backup-listed" })),
        )
        .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");
    let stored_listed = fx.db().get_session(&sid_listed).expect("get session");
    assert_eq!(
        stored_listed.account_id.as_deref(),
        Some("acc-m8-backup-listed"),
        "explicit manual switch to listed backup account must succeed"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn r2_unspecified_provider_and_default_model_match_main_and_refuse_disabled_default() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;

    let (st, initial_settings) = fx.req(Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK, "{initial_settings}");
    let default_models_empty = initial_settings
        .pointer("/providers/defaultModels")
        .and_then(Value::as_object)
        .map(serde_json::Map::is_empty)
        .unwrap_or(true);
    assert!(
        default_models_empty,
        "boot seeding must not populate handwritten providers.defaultModels: {initial_settings}"
    );

    let (st, bot_created) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "r2-default-bot",
                "slug": "r2-default-bot",
                "displayName": "R2 Default Bot",
                "instructionsMd": "R2 unspecified provider/model bot"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_created}");

    let (st, bot_send) = fx
        .req(
            Method::POST,
            "/api/bots/r2-default-bot/messages",
            Some(json!({ "content": "R2_BOT_DEFAULT_MSG" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_send}");
    let bot_msg = fx.wait_bot_terminal("r2-default-bot").await;
    assert_eq!(bot_msg["phase"], "done", "{bot_msg}");
    let invs_after_bot = fx.invocation_lines();
    assert_eq!(invs_after_bot.len(), 1, "{invs_after_bot:?}");
    assert!(
        invs_after_bot[0].contains("exec "),
        "unspecified bot must use codex like main: {}",
        invs_after_bot[0]
    );
    assert!(
        !invs_after_bot[0].contains("-m ") && !invs_after_bot[0].contains("--model "),
        "unspecified bot model must omit -m/--model like main: {}",
        invs_after_bot[0]
    );

    let (st, auto_created) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "R2 Default Auto",
                "enabled": true,
                "action": { "prompt": "R2_AUTO_DEFAULT_PROMPT" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_created}");
    let auto_id = auto_created["id"].as_str().expect("auto id").to_string();

    let (st, auto_run) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{auto_run}");
    let auto_sid = auto_run["sessionId"]
        .as_str()
        .expect("automation sessionId")
        .to_string();
    let auto_settled = fx.wait_session_terminal(&auto_sid).await;
    assert_eq!(
        auto_settled["turns"][0]["status"], "completed",
        "{auto_settled}"
    );
    assert_eq!(
        auto_settled["session"]["provider"], "claude",
        "{auto_settled}"
    );
    let invs_after_auto = fx.invocation_lines();
    assert_eq!(invs_after_auto.len(), 2, "{invs_after_auto:?}");
    assert!(
        !invs_after_auto[1].contains("exec "),
        "unspecified automation must use claude like main: {}",
        invs_after_auto[1]
    );
    assert!(
        !invs_after_auto[1].contains("-m ") && !invs_after_auto[1].contains("--model "),
        "unspecified automation model must omit -m/--model like main: {}",
        invs_after_auto[1]
    );

    let (st, sess_default_claude) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "text": "R2_SESSION_DEFAULT_CLAUDE",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_default_claude}");
    let sid_claude = sess_default_claude["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let settled_claude = fx.wait_session_terminal(&sid_claude).await;
    assert_eq!(
        settled_claude["turns"][0]["status"], "completed",
        "{settled_claude}"
    );
    assert_eq!(
        settled_claude["session"]["provider"], "claude",
        "{settled_claude}"
    );
    let invs_after_sess_claude = fx.invocation_lines();
    assert_eq!(
        invs_after_sess_claude.len(),
        3,
        "{invs_after_sess_claude:?}"
    );
    assert!(
        !invs_after_sess_claude[2].contains("exec "),
        "unspecified session must use providers.default (claude): {}",
        invs_after_sess_claude[2]
    );
    assert!(
        !invs_after_sess_claude[2].contains("-m ")
            && !invs_after_sess_claude[2].contains("--model "),
        "unspecified session model must omit -m/--model like main: {}",
        invs_after_sess_claude[2]
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "default": "codex" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sess_default_codex) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "text": "R2_SESSION_DEFAULT_CODEX",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_default_codex}");
    let sid_codex = sess_default_codex["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let settled_codex = fx.wait_session_terminal(&sid_codex).await;
    assert_eq!(
        settled_codex["turns"][0]["status"], "completed",
        "{settled_codex}"
    );
    assert_eq!(
        settled_codex["session"]["provider"], "codex",
        "{settled_codex}"
    );
    let invs_after_sess_codex = fx.invocation_lines();
    assert_eq!(invs_after_sess_codex.len(), 4, "{invs_after_sess_codex:?}");
    assert!(
        invs_after_sess_codex[3].contains("exec "),
        "unspecified session must follow providers.default (codex): {}",
        invs_after_sess_codex[3]
    );
    assert!(
        !invs_after_sess_codex[3].contains("-m ") && !invs_after_sess_codex[3].contains("--model "),
        "unspecified codex session model must omit -m/--model like main: {}",
        invs_after_sess_codex[3]
    );

    let (st, auto_run_after_default) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{auto_run_after_default}");
    let auto_sid_after_default = auto_run_after_default["sessionId"]
        .as_str()
        .expect("automation sessionId")
        .to_string();
    let auto_settled_after_default = fx.wait_session_terminal(&auto_sid_after_default).await;
    assert_eq!(
        auto_settled_after_default["turns"][0]["status"], "completed",
        "{auto_settled_after_default}"
    );
    assert_eq!(
        auto_settled_after_default["session"]["provider"], "claude",
        "unspecified automation must keep its fixed claude default after providers.default changes: {auto_settled_after_default}"
    );
    let invs_after_auto_default = fx.invocation_lines();
    assert_eq!(
        invs_after_auto_default.len(),
        5,
        "{invs_after_auto_default:?}"
    );
    assert!(
        !invs_after_auto_default[4].contains("exec "),
        "unspecified automation must not follow providers.default (codex): {}",
        invs_after_auto_default[4]
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": ["codex"] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bot_disabled_send) = fx
        .req(
            Method::POST,
            "/api/bots/r2-default-bot/messages",
            Some(json!({ "content": "R2_BOT_DISABLED_DEFAULT" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_disabled_send}");
    let bot_disabled_msg = fx.wait_bot_terminal("r2-default-bot").await;
    assert_eq!(bot_disabled_msg["phase"], "failed", "{bot_disabled_msg}");
    assert_eq!(
        bot_disabled_msg["reasonCode"], "provider_disabled",
        "{bot_disabled_msg}"
    );
    assert_eq!(fx.invocation_lines().len(), 5);

    let (st, sess_codex_disabled) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "text": "R2_SESSION_DISABLED_CODEX",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{sess_codex_disabled}");
    assert_eq!(sess_codex_disabled["error"]["code"], "provider_disabled");
    assert_eq!(fx.invocation_lines().len(), 5);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "default": "claude", "disabled": ["claude"] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, auto_claude_disabled) = fx
        .req(
            Method::POST,
            &format!("/api/automations/{auto_id}/run"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{auto_claude_disabled}");
    assert_eq!(auto_claude_disabled["error"]["code"], "provider_disabled");
    assert_eq!(fx.invocation_lines().len(), 5);

    let (st, sess_claude_disabled) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "text": "R2_SESSION_DISABLED_CLAUDE",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{sess_claude_disabled}");
    assert_eq!(sess_claude_disabled["error"]["code"], "provider_disabled");
    assert_eq!(fx.invocation_lines().len(), 5);

    fx.shutdown().await;
}

#[tokio::test]
async fn r3_unknown_provider_bot_keeps_listing_200_and_refuses_execution_with_zero_invocations() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;

    let (st, good_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "r3-good-bot",
                "slug": "r3-good-bot",
                "displayName": "R3 Good Bot",
                "agentHarness": "codex",
                "instructionsMd": "healthy bot"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{good_bot}");

    let (st, bad_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "r3-unknown-bot",
                "slug": "r3-unknown-bot",
                "displayName": "R3 Unknown Harness Bot",
                "instructionsMd": "corrupted harness bot"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bad_bot}");

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_pref:r3-unknown-bot', ?1, 0)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [r#"{"harness":"legacy-unsupported-harness"}"#],
            )?;
            Ok(())
        })
        .expect("seed unsupported harness preference");

    let (st, list_body) = fx.req(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{list_body}");
    let bots = list_body["bots"].as_array().expect("bots array");
    assert_eq!(bots.len(), 2, "{list_body}");
    let bad_entry = bots
        .iter()
        .find(|b| b["botId"] == "r3-unknown-bot")
        .expect("unknown harness bot in list");
    assert_eq!(
        bad_entry["providerPreference"]["harness"], "legacy-unsupported-harness",
        "{bad_entry}"
    );
    assert!(
        bad_entry["effectiveWriteScope"]["direct"]["mode"].is_string(),
        "{bad_entry}"
    );
    let good_entry = bots
        .iter()
        .find(|b| b["botId"] == "r3-good-bot")
        .expect("healthy bot in list");
    assert!(
        good_entry["effectiveWriteScope"]["direct"]["mode"].is_string(),
        "{good_entry}"
    );

    let (st, detail_body) = fx.req(Method::GET, "/api/bots/r3-unknown-bot", None).await;
    assert_eq!(st, StatusCode::OK, "{detail_body}");
    assert!(
        detail_body["effectiveWriteScope"]["direct"]["mode"].is_string(),
        "{detail_body}"
    );

    let (st, board_body) = fx.req(Method::GET, "/api/bots/board", None).await;
    assert_eq!(st, StatusCode::OK, "{board_body}");
    assert_eq!(
        board_body["bots"].as_array().map(Vec::len),
        Some(2),
        "{board_body}"
    );

    let (st, send_resp) = fx
        .req(
            Method::POST,
            "/api/bots/r3-unknown-bot/messages",
            Some(json!({ "content": "R3_UNKNOWN_HARNESS_EXEC" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{send_resp}");
    assert_eq!(
        send_resp["error"]["code"], "unknown_provider",
        "{send_resp}"
    );
    assert_eq!(fx.invocation_lines().len(), 0);

    let (st, good_send) = fx
        .req(
            Method::POST,
            "/api/bots/r3-good-bot/messages",
            Some(json!({ "content": "R3_GOOD_BOT_OK" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{good_send}");
    let good_msg = fx.wait_bot_terminal("r3-good-bot").await;
    assert_eq!(good_msg["phase"], "done", "{good_msg}");
    assert_eq!(fx.invocation_lines().len(), 1);

    fx.db()
        .with_conn(|conn| {
            for bot_id in ["r3-good-bot", "r3-unknown-bot"] {
                conn.execute(
                    "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
                     VALUES ('board-' || ?1, ?1, 'custom', ?1, 'owner', 0, 1, 1, 'RUNNING', 1, 1, 1)",
                    [bot_id],
                )?;
            }
            Ok(())
        })
        .expect("seed board runs");
    let (st, snapshot) = fx
        .req(Method::GET, "/api/bots/board?view=snapshot", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{snapshot}");
    let board_row = |bot_id: &str| {
        let run_id = format!("board-{bot_id}");
        snapshot["rows"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["runId"] == run_id.as_str()))
            .map(|row| {
                (
                    row["bucket"].clone(),
                    row["botRunState"].clone(),
                    row["stopReason"].clone(),
                )
            })
            .expect("run on the work board")
    };
    assert_eq!(board_row("r3-unknown-bot"), board_row("r3-good-bot"));
    assert_eq!(board_row("r3-unknown-bot").0, "in_progress", "{snapshot}");
    assert!(!snapshot.to_string().contains("legacy-unsupported-harness"));

    fx.shutdown().await;
}

#[tokio::test]
async fn mc_owner_only_allowlist_auto_enroll_on_provider_enable_and_account_default_model_patch() {
    let fx = ProviderPolicyFx::start_with_settings(
        DEFAULT_FAKE_SCRIPT,
        Some(json!({ "providers": { "disabled": ["codex"] } })),
    )
    .await;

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
                "deviceId": "mc-mobile-device",
                "deviceName": "MC Mobile",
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

    let (st, seed_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "text": "MC_TRIGGER_INITIAL_SEED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{seed_sess}");
    let seed_sid = seed_sess["sessionId"].as_str().expect("sid").to_string();
    let seed_settled = fx.wait_session_terminal(&seed_sid).await;
    assert_eq!(
        seed_settled["turns"][0]["status"], "completed",
        "{seed_settled}"
    );
    assert_eq!(fx.invocation_lines().len(), 1);

    let (st, off_acc) = fx
        .req(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-mc-codex-off",
                "providerKind": "codex",
                "label": "MC Codex Off Account",
                "authMode": "subscription_cli",
                "defaultModel": "codex-off-model-1"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{off_acc}");
    let (st, off_patch_acc) = fx
        .req(
            Method::PATCH,
            "/api/provider-accounts/acc-mc-codex-off",
            Some(json!({ "defaultModel": "codex-off-model-2" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{off_patch_acc}");
    let settings_while_off = af_desk_db::read_settings_json(&fx.root.join("data"));
    let allowlist_while_off =
        af_desk_db::read_provider_allowlist(&settings_while_off).expect("seeded allowlist");
    assert!(
        !allowlist_while_off.iter().any(|e| e.provider == "codex"),
        "disabled provider must not auto-enroll on account creation or defaultModel patch: {allowlist_while_off:?}"
    );

    let (st, non_owner_toggle) = fx
        .req_with_token(
            Method::PATCH,
            "/api/providers/codex",
            Some(json!({ "enabled": true })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{non_owner_toggle}");
    let (st, codex_after_non_owner_toggle) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "text": "MC_NON_OWNER_TOGGLE_NO_ENROLL",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "non-owner PATCH /api/providers/:id must not enroll allowlist: {codex_after_non_owner_toggle}"
    );
    assert_eq!(
        codex_after_non_owner_toggle["error"]["code"],
        "model_not_allowed"
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/providers/codex",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, non_owner_settings_enable) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": [] } })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{non_owner_settings_enable}");
    let (st, codex_after_non_owner_settings) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "text": "MC_NON_OWNER_SETTINGS_NO_ENROLL",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "non-owner PATCH /api/settings disabled removal must not enroll allowlist: {codex_after_non_owner_settings}"
    );
    assert_eq!(
        codex_after_non_owner_settings["error"]["code"],
        "model_not_allowed"
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/providers/codex",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, owner_toggle) = fx
        .req(
            Method::PATCH,
            "/api/providers/codex",
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_toggle}");
    let (st, codex_owner_ok) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "model": "codex-off-model-2",
                "accountId": "acc-mc-codex-off",
                "text": "MC_OWNER_TOGGLE_ENROLLED_OK",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "owner PATCH /api/providers/:id enable must auto-enroll allowlist: {codex_owner_ok}"
    );
    let codex_ok_sid = codex_owner_ok["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let codex_ok_settled = fx.wait_session_terminal(&codex_ok_sid).await;
    assert_eq!(
        codex_ok_settled["turns"][0]["status"], "completed",
        "{codex_ok_settled}"
    );
    assert_eq!(fx.invocation_lines().len(), 2);

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/providers/codex",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, explicit) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "disabled": [],
                    "allowlist": [
                        { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{explicit}");
    assert_eq!(
        explicit["providers"]["allowlist"],
        json!([
            { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" }
        ])
    );
    let (st, owner_noop_enable) = fx
        .req(
            Method::PATCH,
            "/api/providers/codex",
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_noop_enable}");
    let (st, codex_noop_deny) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "text": "MC_NOOP_ENABLE_MUST_NOT_REENROLL",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{codex_noop_deny}");
    assert_eq!(codex_noop_deny["error"]["code"], "model_not_allowed");

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": ["codex"] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, owner_settings_enable) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": [] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_settings_enable}");
    let (st, codex_settings_ok) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "text": "MC_OWNER_SETTINGS_ENABLE_OK",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "owner PATCH /api/settings disabled removal must auto-enroll allowlist: {codex_settings_ok}"
    );
    let codex_settings_sid = codex_settings_ok["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let codex_settings_settled = fx.wait_session_terminal(&codex_settings_sid).await;
    assert_eq!(
        codex_settings_settled["turns"][0]["status"], "completed",
        "{codex_settings_settled}"
    );
    assert_eq!(fx.invocation_lines().len(), 3);

    let (st, created_claude_acc) = fx
        .req(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-mc-patch",
                "providerKind": "claude",
                "label": "MC Patch Target",
                "authMode": "subscription_cli"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_claude_acc}");

    let (st, non_owner_patch_acc) = fx
        .req_with_token(
            Method::PATCH,
            "/api/provider-accounts/acc-mc-patch",
            Some(json!({ "defaultModel": "claude-mobile-unlisted-1" })),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{non_owner_patch_acc}");
    assert_eq!(non_owner_patch_acc["error"]["code"], "forbidden");
    let (st, non_owner_model_deny) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-mobile-unlisted-1",
                "accountId": "acc-mc-patch",
                "text": "MC_NON_OWNER_PATCH_MODEL_DENY",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "mobile PATCH defaultModel is denied and must not enroll allowlist: {non_owner_model_deny}"
    );
    assert_eq!(non_owner_model_deny["error"]["code"], "model_not_allowed");

    let (st, owner_patch_acc) = fx
        .req(
            Method::PATCH,
            "/api/provider-accounts/acc-mc-patch",
            Some(json!({ "defaultModel": "claude-owner-patched-1" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_patch_acc}");
    let (st, owner_patched_acc_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-owner-patched-1",
                "accountId": "acc-mc-patch",
                "text": "MC_OWNER_PATCHED_MODEL_ACC_OK",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "owner PATCH defaultModel must enroll (provider, model, account): {owner_patched_acc_sess}"
    );
    let patched_acc_sid = owner_patched_acc_sess["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let patched_acc_settled = fx.wait_session_terminal(&patched_acc_sid).await;
    assert_eq!(
        patched_acc_settled["turns"][0]["status"], "completed",
        "{patched_acc_settled}"
    );
    assert_eq!(fx.invocation_lines().len(), 4);

    let (st, owner_patched_default_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-owner-patched-1",
                "text": "MC_OWNER_PATCHED_MODEL_DEFAULT_ACCT_OK",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "owner PATCH defaultModel must also enroll (provider, model, default): {owner_patched_default_sess}"
    );
    let patched_def_sid = owner_patched_default_sess["sessionId"]
        .as_str()
        .expect("sid")
        .to_string();
    let patched_def_settled = fx.wait_session_terminal(&patched_def_sid).await;
    assert_eq!(
        patched_def_settled["turns"][0]["status"], "completed",
        "{patched_def_settled}"
    );
    assert_eq!(fx.invocation_lines().len(), 5);

    fx.shutdown().await;
}

#[tokio::test]
async fn snapshot_and_preflight_match_policy_for_all_execution_slots() {
    use af_policy::{
        AccountCandidate, AllowlistEntry, AutonomyInput, AutonomyLevel, ElevationGrant,
        ModelResolutionInput, PolicyDecision, PolicyInput, PolicyModelTarget, StopInput,
    };
    let providers = ["claude", "codex", "agy"];
    let model = "matrix-model";
    let account = af_desk_server::policy_shadow::IMPLICIT_DEFAULT_ACCOUNT;
    let allowlist: Vec<_> = providers
        .iter()
        .map(|p| AllowlistEntry {
            provider: p.to_string(),
            model: model.into(),
            account: account.into(),
        })
        .collect();
    let fx = ProviderPolicyFx::start_with_settings(DEFAULT_FAKE_SCRIPT, Some(json!({
        "providers": {"allowlist": allowlist, "defaultModels": {"claude":model,"codex":model,"agy":model}},
        "autonomy": {"default":"auto","ownerCap":"auto"},
        "automations":{"enabled":true}
    }))).await;
    let protected = fx.repo.join(".git");
    let (status, preview) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({"provider":"codex","surface":"session","cwd":protected})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let (status, blocked) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({"provider":"codex","cwd":protected,"text":"check protected cwd"})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{blocked}");
    assert_eq!(preview["code"], "protected_path");
    assert_eq!(preview["code"], blocked["error"]["code"]);
    for (estop, disabled) in [(false, false), (false, true), (true, true)] {
        if disabled && !estop {
            let (status, body) = fx
                .req(
                    Method::PATCH,
                    "/api/settings",
                    Some(json!({"providers":{"disabled":["codex"]}})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        if estop {
            let (status, body) = fx
                .req(
                    Method::POST,
                    "/api/bots/estop",
                    Some(json!({"active":true})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        let (status, snapshot) = fx.req(Method::GET, "/api/snapshot", None).await;
        assert_eq!(status, StatusCode::OK);
        let matrix = &snapshot["executionMatrix"];
        assert_eq!(matrix.as_object().expect("matrix").len(), 3);
        let seq = fx.db().head_seq().expect("read sequence");
        let settings_path = fx.root.join("data/settings.json");
        let settings_before = fs::read(&settings_path).expect("read settings");
        for provider in providers {
            assert_eq!(
                matrix[provider].as_object().expect("provider slots").len(),
                6
            );
            for (surface, requested) in [
                ("session", AutonomyLevel::WorkspaceAuto),
                ("bot", AutonomyLevel::ReadOnly),
                ("room", AutonomyLevel::ReadOnly),
                ("automation", AutonomyLevel::Supervised),
                ("workflow", AutonomyLevel::ReadOnly),
                ("swarm", AutonomyLevel::ReadOnly),
            ] {
                let model_input = ModelResolutionInput {
                    provider: provider.into(),
                    requested_model: None,
                    default_model: Some(model.into()),
                    requested_account: AccountCandidate {
                        account: account.into(),
                        ready: true,
                    },
                    allowlist: allowlist.clone(),
                    backup_accounts: Vec::new(),
                    backup_switch_enabled: false,
                };
                let target = if provider == "agy"
                    && snapshot["capabilities"]["items"]["providers.agy_read_only"]["state"]
                        != "available"
                {
                    PolicyModelTarget::ProviderWithoutReadOnly(model_input)
                } else {
                    PolicyModelTarget::Provider(model_input)
                };
                let decision = af_policy::effective_policy(&PolicyInput {
                    stop: StopInput {
                        estop,
                        ..StopInput::default()
                    },
                    disabled_providers: if disabled {
                        vec!["codex".into()]
                    } else {
                        Vec::new()
                    },
                    target,
                    protected_paths: Default::default(),
                    autonomy: AutonomyInput {
                        requested,
                        owner_cap: AutonomyLevel::WorkspaceAuto,
                        unattended_cap: AutonomyLevel::Full,
                        shape_cap: requested,
                        parent_cap: AutonomyLevel::Full,
                        grant: ElevationGrant::Owner,
                        attended: matches!(surface, "session" | "bot" | "room"),
                        is_blackbox: false,
                    },
                    provider_contract: Default::default(),
                });
                let expected = match decision {
                    PolicyDecision::Deny(reason) => {
                        json!({"allowed":false,"code":reason.as_str(),"reason":af_desk_server::policy_shadow::stop_deny_message(reason),"effectiveAutonomy":null})
                    }
                    PolicyDecision::Allow { autonomy, .. } => {
                        json!({"allowed":true,"code":null,"reason":null,"effectiveAutonomy":autonomy.as_str()})
                    }
                };
                assert_eq!(matrix[provider][surface], expected, "{provider}/{surface}");
                let (status, evaluated) = fx
                    .req(
                        Method::POST,
                        "/api/policy/evaluate",
                        Some(json!({"provider":provider,"surface":surface})),
                    )
                    .await;
                assert_eq!(status, StatusCode::OK, "{evaluated}");
                assert_eq!(evaluated, expected);
            }
        }
        assert_eq!(fx.db().head_seq().expect("read sequence"), seq);
        assert_eq!(
            fs::read(&settings_path).expect("read settings"),
            settings_before
        );
        let requested_model = if estop || disabled { model } else { "unlisted" };
        let (_, evaluated) = fx
            .req(
                Method::POST,
                "/api/policy/evaluate",
                Some(json!({"provider":"codex","surface":"session","model":requested_model})),
            )
            .await;
        let (status, denied) = fx.req(Method::POST, "/api/sessions", Some(json!({"provider":"codex","model":requested_model,"text":"check policy","cwd":fx.repo}))).await;
        assert!(status.is_client_error(), "{denied}");
        assert_eq!(evaluated["code"], denied["error"]["code"]);
        assert_eq!(evaluated["allowed"], false);
    }
    assert!(fx.invocation_lines().is_empty());
    fx.shutdown().await;
}

#[tokio::test]
async fn reply_style_settings_require_an_owner_and_cannot_enable_before_release() {
    let enable = json!({"personalAssist":{"replyStyleEnabled":true}});
    let disable = json!({"personalAssist":{"replyStyleEnabled":false}});
    let legacy = json!({"personalAssist":{"replyStyleEnabled":true,"other":"keep"}});
    let fx = ProviderPolicyFx::start_with_settings(DEFAULT_FAKE_SCRIPT, Some(legacy)).await;
    let mobile = pair_mobile_token(&fx, "reply-style-device").await;
    let path = "/api/settings";
    let settings_file = fx.root.join("data/settings.json");
    let before = fs::read(&settings_file).expect("settings");
    let (status, initial) = fx.req(Method::GET, path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(initial["personalAssist"]["replyStyleEnabled"], false);
    assert_eq!(initial["personalAssist"]["other"], "keep");
    for body in [enable.clone(), disable.clone()] {
        for (token, expected) in [
            ("", StatusCode::UNAUTHORIZED),
            (mobile.as_str(), StatusCode::FORBIDDEN),
        ] {
            let (status, _) = fx
                .req_with_token(Method::PATCH, path, Some(body.clone()), token)
                .await;
            assert_eq!(status, expected);
        }
    }
    for body in [
        json!({"personalAssist":null}),
        json!({"personalAssist":{}}),
        json!({"personalAssist":{"replyStyleEnabled":"false"}}),
        json!({"personalAssist":{"replyStyleEnabled":false,"other":true}}),
        json!({"personalAssist":{"replyStyleEnabled":true},"theme":"dark"}),
        json!({"personalAssist":{"replyStyleEnabled":false},"theme":"dark"}),
        json!({"personalAssist":{"replyStyleEnabled":null}}),
    ] {
        let (status, _) = fx.req(Method::PATCH, path, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, _) = fx.req(Method::PATCH, path, Some(enable)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(fs::read(&settings_file).unwrap(), before);
    let db = fx.db();
    let event_count = || {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'settings.updated'",
                [],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap()
    };
    let prior_events = event_count();
    for _ in 0..2 {
        let (status, off) = fx.req(Method::PATCH, path, Some(disable.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(off["personalAssist"]["replyStyleEnabled"], false);
        let persisted: Value = serde_json::from_slice(&fs::read(&settings_file).unwrap()).unwrap();
        assert_eq!(
            persisted["personalAssist"],
            json!({"replyStyleEnabled":false,"other":"keep"})
        );
        assert_eq!(event_count(), prior_events + 1);
    }
    drop(db);
    let (status, context) = fx
        .req(Method::GET, "/api/personal-assist/context", None)
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(context["error"]["code"], "capability_unavailable");
    assert!(fx.invocation_lines().is_empty());
    fx.shutdown().await;
}

#[tokio::test]
async fn http_endpoint_hosts_setting_is_owner_only_and_mobile_standard_is_refused() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let mobile_token = pair_mobile_token(&fx, "hosts-mobile-device").await;
    let settings_path = fx.root.join("data/settings.json");
    let before = fs::read(&settings_path).ok();
    for body in [
        json!({"providers": {"httpEndpointHosts": ["api.anthropic.com"]}}),
        json!({"providers": {"httpEndpointHosts": []}}),
        json!({"providers": {"disabled": [], "httpEndpointHosts": ["api.openai.com"]}}),
    ] {
        let (st, denied) = fx
            .req_with_token(Method::PATCH, "/api/settings", Some(body), &mobile_token)
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
        assert_eq!(denied["error"]["code"], "owner_required", "{denied}");
    }
    assert_eq!(fs::read(&settings_path).ok(), before);

    let (st, saved) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({"providers": {"httpEndpointHosts": ["api.anthropic.com"]}})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    assert_eq!(
        saved["providers"]["httpEndpointHosts"],
        json!(["api.anthropic.com"]),
        "{saved}"
    );
    fx.shutdown().await;
}

#[tokio::test]
async fn remote_registry_hosts_setting_is_owner_only_and_other_mcp_keys_stay_open() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let mobile_token = pair_mobile_token(&fx, "registry-hosts-mobile-device").await;
    let settings_path = fx.root.join("data/settings.json");
    let saved_mcp = || {
        let bytes = fs::read(&settings_path).expect("read settings");
        serde_json::from_slice::<Value>(&bytes).expect("settings json")["mcp"].clone()
    };
    let (st, saved) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({"mcp": {"remoteRegistryHosts": ["registry.example.com"]}})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    let before = fs::read(&settings_path).expect("read settings");

    for body in [
        json!({"mcp": {"remoteRegistryHosts": ["other.example.com"]}}),
        json!({"mcp": {"remoteRegistryHosts": ["registry.example.com", "other.example.com"]}}),
        json!({"mcp": {"remoteRegistryHosts": []}}),
        json!({"mcp": {"remoteRegistryHosts": null}}),
        json!({"mcp": {"futureKey": true, "remoteRegistryHosts": []}}),
        json!({"mcp": null}),
        json!({"mcp": []}),
    ] {
        let (st, denied) = fx
            .req_with_token(
                Method::PATCH,
                "/api/settings",
                Some(body.clone()),
                &mobile_token,
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{body}: {denied}");
        assert_eq!(
            denied["error"]["code"], "owner_required",
            "{body}: {denied}"
        );
    }
    assert_eq!(fs::read(&settings_path).expect("read settings"), before);

    let (st, saved) = fx
        .req_with_token(
            Method::PATCH,
            "/api/settings",
            Some(json!({"mcp": {}})),
            &mobile_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    assert_eq!(
        saved_mcp(),
        json!({"remoteRegistryHosts": ["registry.example.com"]})
    );

    let (st, saved) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({"mcp": {"remoteRegistryHosts": []}})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    assert_eq!(saved_mcp()["remoteRegistryHosts"], json!([]));
    fx.shutdown().await;
}

async fn pair_mobile_token(fx: &ProviderPolicyFx, device_id: &str) -> String {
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
                "deviceId": device_id,
                "deviceName": "Direct API Mobile",
                "platform": "ios"
            })),
            "",
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("token")
        .to_string()
}

#[tokio::test]
async fn direct_api_accounts_are_owner_only_and_owner_writes_use_the_key_file() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let mobile = pair_mobile_token(&fx, "direct-owner-device").await;
    let secrets_path = fx.root.join("data/secrets.json");
    let db = fx.db();
    let legacy = db
        .create_provider_account(&json!({
            "providerKind": "anthropic-messages",
            "label": "Legacy direct",
            "authMode": "api_key"
        }))
        .expect("seed legacy direct api account");
    let id = legacy["id"].as_str().expect("id").to_string();
    let vault_key = legacy["vaultSecretRef"]
        .as_str()
        .and_then(|r| r.strip_prefix("vault:"))
        .expect("vault ref")
        .to_string();
    fs::write(
        &secrets_path,
        serde_json::to_vec(&json!({ vault_key.clone(): "sk-legacy-direct" })).expect("secrets"),
    )
    .expect("seed secrets");
    let secrets_before = fs::read(&secrets_path).expect("read secrets");

    let create = json!({"providerKind": "openai-responses", "label": "New", "authMode": "api_key", "apiKey": "sk-new"});
    let patch = json!({"label": "Renamed", "apiKey": "sk-rotated"});
    let path = format!("/api/provider-accounts/{id}");
    for (method, uri, body) in [
        (
            Method::POST,
            "/api/provider-accounts".to_string(),
            Some(create.clone()),
        ),
        (Method::PATCH, path.clone(), Some(patch.clone())),
        (Method::DELETE, path.clone(), None),
    ] {
        let (st, denied) = fx.req_with_token(method.clone(), &uri, body, &mobile).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {denied}");
        assert_eq!(denied["error"]["code"], "forbidden", "{denied}");
    }
    assert_eq!(
        fs::read(&secrets_path).expect("read secrets"),
        secrets_before
    );
    assert!(db.get_provider_account(&id).is_ok());

    let (st, created) = fx
        .req(Method::POST, "/api/provider-accounts", Some(create))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let new_id = created["account"]["id"].as_str().expect("id").to_string();
    assert_eq!(created["account"]["providerKind"], "openai-responses");
    assert_eq!(
        created["account"]["vaultSecretRef"],
        format!("vault:provider.{new_id}.apiKey")
    );
    assert_eq!(created["status"]["authState"], "ready", "{created}");
    let key_file = fs::read(fx.root.join("data/direct-api-keys.vault")).expect("key file");
    assert!(!String::from_utf8_lossy(&key_file).contains("sk-new"));
    assert_eq!(
        fs::read(&secrets_path).expect("read secrets"),
        secrets_before
    );

    let (st, renamed) = fx
        .req(Method::PATCH, &path, Some(json!({"label": "Renamed"})))
        .await;
    assert_eq!(st, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["account"]["label"], "Renamed");
    let (st, rejected) = fx.req(Method::PATCH, &path, Some(patch)).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{rejected}");
    assert_eq!(rejected["error"]["code"], "invalid_request", "{rejected}");
    assert_eq!(
        fs::read(&secrets_path).expect("read secrets"),
        secrets_before
    );

    let (st, deleted) = fx.req(Method::DELETE, &path, None).await;
    assert_eq!(st, StatusCode::OK, "{deleted}");
    assert!(db.get_provider_account(&id).is_err());
    let remaining: Value =
        serde_json::from_slice(&fs::read(&secrets_path).expect("read secrets")).expect("json");
    assert!(remaining.get(&vault_key).is_none(), "{remaining}");
    fx.shutdown().await;
}

#[tokio::test]
async fn direct_api_accounts_are_never_probed() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let endpoint = format!("http://{}", listener.local_addr().expect("addr"));
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let legacy = fx
        .db()
        .create_provider_account(&json!({
            "providerKind": "google-generate-content",
            "label": "Legacy direct",
            "authMode": "api_key",
            "endpointUrl": endpoint
        }))
        .expect("seed legacy direct api account");
    let id = legacy["id"].as_str().expect("id").to_string();
    let vault_key = legacy["vaultSecretRef"]
        .as_str()
        .and_then(|r| r.strip_prefix("vault:"))
        .expect("vault ref")
        .to_string();
    fs::write(
        fx.root.join("data/secrets.json"),
        serde_json::to_vec(&json!({ vault_key: "sk-legacy-direct" })).expect("secrets"),
    )
    .expect("seed secrets");

    let (st, closed) = fx
        .req(
            Method::POST,
            &format!("/api/provider-accounts/{id}/probe"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{closed}");
    assert_eq!(
        closed["error"]["code"], "capability_unavailable",
        "{closed}"
    );
    let (st, all) = fx
        .req(
            Method::POST,
            "/api/provider-accounts/probe-all",
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{all}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        matches!(listener.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "direct api account must not trigger an outbound probe"
    );
    fx.shutdown().await;
}

#[tokio::test]
async fn provider_disabled_setting_accepts_direct_api_runtime_ids_only_in_canonical_form() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let (st, saved) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({"providers": {"disabled": ["anthropic-messages", "claude"]}})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    assert_eq!(
        saved["providers"]["disabled"],
        json!(["anthropic-messages", "claude"])
    );
    for bad in [
        "anthropic_messages",
        "Anthropic-Messages",
        "mystery-runtime",
    ] {
        let (st, denied) = fx
            .req(
                Method::PATCH,
                "/api/settings",
                Some(json!({"providers": {"disabled": [bad]}})),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}: {denied}");
        assert_eq!(denied["error"]["code"], "invalid_provider_id", "{denied}");
    }
    fx.shutdown().await;
}

#[tokio::test]
async fn reorder_with_direct_api_account_is_owner_only() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let mobile = pair_mobile_token(&fx, "reorder-device").await;
    let db = fx.db();
    let plain = db
        .create_provider_account(&json!({"providerKind": "claude", "label": "Plain"}))
        .expect("plain");
    let direct = db
        .create_provider_account(
            &json!({"providerKind": "openai-responses", "label": "Legacy", "authMode": "api_key"}),
        )
        .expect("direct");
    let ids = [
        plain["id"].as_str().expect("id").to_string(),
        direct["id"].as_str().expect("id").to_string(),
    ];
    let order_before: Vec<_> = db
        .list_provider_accounts()
        .expect("list")
        .iter()
        .map(|a| (a["id"].clone(), a["priority"].clone()))
        .collect();
    let reversed = json!({"orderedIds": [ids[1], ids[0]]});
    let (st, denied) = fx
        .req_with_token(
            Method::POST,
            "/api/provider-accounts/reorder",
            Some(reversed.clone()),
            &mobile,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "forbidden", "{denied}");
    let order_after: Vec<_> = db
        .list_provider_accounts()
        .expect("list")
        .iter()
        .map(|a| (a["id"].clone(), a["priority"].clone()))
        .collect();
    assert_eq!(order_after, order_before);
    let (st, denied_plain) = fx
        .req_with_token(
            Method::POST,
            "/api/provider-accounts/reorder",
            Some(json!({"orderedIds": [ids[0]]})),
            &mobile,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied_plain}");
    assert_eq!(denied_plain["error"]["code"], "forbidden", "{denied_plain}");
    let (st, owner) = fx
        .req(
            Method::POST,
            "/api/provider-accounts/reorder",
            Some(reversed),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner}");
    fx.shutdown().await;
}

#[tokio::test]
async fn reorder_with_archived_direct_api_account_is_owner_only() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let mobile = pair_mobile_token(&fx, "reorder-archived-device").await;
    let db = fx.db();
    let archived = db
        .create_provider_account(&json!({"providerKind": "google-generate-content", "label": "Archived direct", "authMode": "api_key"}))
        .expect("direct");
    let id = archived["id"].as_str().expect("id").to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE provider_accounts SET archived_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
            [&id],
        )?;
        Ok(())
    })
    .expect("archive");
    let priority_before = db.get_provider_account(&id).expect("account")["priority"].clone();
    let order = json!({"orderedIds": ["other-account", id]});
    let (st, denied) = fx
        .req_with_token(
            Method::POST,
            "/api/provider-accounts/reorder",
            Some(order.clone()),
            &mobile,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "forbidden", "{denied}");
    assert_eq!(
        db.get_provider_account(&id).expect("account")["priority"],
        priority_before
    );
    let (st, owner) = fx
        .req(Method::POST, "/api/provider-accounts/reorder", Some(order))
        .await;
    assert_eq!(st, StatusCode::OK, "{owner}");
    assert_eq!(
        db.get_provider_account(&id).expect("account")["priority"],
        json!(1)
    );
    fx.shutdown().await;
}

#[tokio::test]
async fn login_command_for_direct_api_account_is_closed_without_profile_dir() {
    let fx = ProviderPolicyFx::start(DEFAULT_FAKE_SCRIPT).await;
    let mobile = pair_mobile_token(&fx, "login-cmd-device").await;
    let direct = fx
        .db()
        .create_provider_account(&json!({"providerKind": "anthropic-messages", "label": "Legacy", "authMode": "subscription_cli"}))
        .expect("direct");
    let id = direct["id"].as_str().expect("id").to_string();
    let uri = format!("/api/provider-accounts/{id}/login-command");
    let (st, denied) = fx
        .req_with_token(Method::POST, &uri, Some(json!({})), &mobile)
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "forbidden", "{denied}");
    let (st, closed) = fx.req(Method::POST, &uri, Some(json!({}))).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{closed}");
    fx.shutdown().await;
}

#[tokio::test]
async fn session_patch_refuses_model_outside_allowlist_and_keeps_saved_model() {
    let fx = ProviderPolicyFx::start_with_settings(
        DEFAULT_FAKE_SCRIPT,
        Some(json!({
            "providers": {
                "allowlist": [
                    { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" },
                    { "provider": "claude", "model": "claude-haiku-4-5", "account": "default" },
                    { "provider": "claude", "model": "claude-opus-4-6", "account": "acct-b" },
                    { "provider": "codex", "model": "default", "account": "acct-b" }
                ]
            }
        })),
    )
    .await;

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert!(st.is_success(), "{created}");
    let sid = created["session"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .expect("session id")
        .to_string();

    let (st, denied) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "model": "claude-opus-4-6" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{denied}");
    assert_eq!(denied["error"]["code"], "model_not_allowed");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.model.as_deref(), Some("claude-sonnet-4-6"));

    let (st, switched_provider) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": "codex", "model": "gpt-6-luna" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{switched_provider}");
    assert_eq!(switched_provider["error"]["code"], "model_not_allowed");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.provider, "claude");

    let (st, provider_only) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{provider_only}");
    assert_eq!(provider_only["error"]["code"], "model_not_allowed");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.provider, "claude");
    assert_eq!(saved.model.as_deref(), Some("claude-sonnet-4-6"));

    let (st, allowed) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "model": "claude-haiku-4-5" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{allowed}");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.model.as_deref(), Some("claude-haiku-4-5"));

    let (st, with_account) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "model": "claude-opus-4-6", "accountId": "acct-b" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{with_account}");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(saved.account_id.as_deref(), Some("acct-b"));

    let (st, cleared_account) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "accountId": null })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{cleared_account}");
    assert_eq!(cleared_account["error"]["code"], "model_not_allowed");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.account_id.as_deref(), Some("acct-b"));

    let (st, cleared_snake_account) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "account_id": null })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{cleared_snake_account}");
    assert_eq!(cleared_snake_account["error"]["code"], "model_not_allowed");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.account_id.as_deref(), Some("acct-b"));

    let (st, non_string_model) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": "codex", "model": 123 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{non_string_model}");
    assert_eq!(non_string_model["error"]["code"], "model_not_allowed");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.provider, "claude");
    assert_eq!(saved.model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(saved.account_id.as_deref(), Some("acct-b"));

    let (st, title_only) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "title": "renamed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{title_only}");
    let (st, estop) = fx
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop}");
    let (st, during_estop) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "model": "claude-sonnet-4-6" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{during_estop}");
    assert_eq!(during_estop["error"]["code"], "model_not_allowed");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.model.as_deref(), Some("claude-opus-4-6"));

    assert_eq!(fx.invocation_lines().len(), 0);
    fx.shutdown().await;
}

#[tokio::test]
async fn session_patch_to_disabled_provider_reports_provider_disabled_first() {
    let fx = ProviderPolicyFx::start_with_settings(
        DEFAULT_FAKE_SCRIPT,
        Some(json!({
            "providers": {
                "disabled": ["codex"],
                "allowlist": [
                    { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" }
                ]
            }
        })),
    )
    .await;
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert!(st.is_success(), "{created}");
    let sid = created["session"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .expect("session id")
        .to_string();
    let (st, denied) = fx
        .req(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{denied}");
    assert_eq!(denied["error"]["code"], "provider_disabled");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.provider, "claude");
    fx.shutdown().await;
}

#[tokio::test]
async fn session_patch_target_check_holds_under_concurrency_and_skips_title_only() {
    let fx = ProviderPolicyFx::start_with_settings(
        DEFAULT_FAKE_SCRIPT,
        Some(json!({
            "providers": {
                "allowlist": [
                    { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" },
                    { "provider": "claude", "model": "claude-sonnet-4-6", "account": "acct-b" },
                    { "provider": "claude", "model": "claude-opus-4-6", "account": "default" }
                ]
            }
        })),
    )
    .await;
    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert!(st.is_success(), "{created}");
    let sid = created["session"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .expect("session id")
        .to_string();
    let path = format!("/api/sessions/{sid}");

    for round in 0..20 {
        fx.db()
            .update_session(
                &sid,
                &json!({ "model": "claude-sonnet-4-6", "accountId": null }),
            )
            .expect("reset session");
        let (model_patch, account_patch) = tokio::join!(
            fx.req(
                Method::PATCH,
                &path,
                Some(json!({ "model": "claude-opus-4-6" }))
            ),
            fx.req(Method::PATCH, &path, Some(json!({ "accountId": "acct-b" }))),
        );
        let mut statuses = [model_patch.0, account_patch.0];
        statuses.sort();
        assert_eq!(
            statuses,
            [StatusCode::OK, StatusCode::CONFLICT],
            "round {round}: {} {}",
            model_patch.1,
            account_patch.1
        );
        let saved = fx.db().get_session(&sid).expect("read session");
        let pair = (saved.model.as_deref(), saved.account_id.as_deref());
        assert!(
            matches!(
                pair,
                (Some("claude-opus-4-6"), None) | (Some("claude-sonnet-4-6"), Some("acct-b"))
            ),
            "round {round}: {pair:?}"
        );
    }

    fx.db()
        .update_session(
            &sid,
            &json!({ "model": "claude-opus-4-1", "accountId": null }),
        )
        .expect("seed model outside allowlist");
    let (st, title_only) = fx
        .req(Method::PATCH, &path, Some(json!({ "title": "renamed" })))
        .await;
    assert_eq!(st, StatusCode::OK, "{title_only}");
    let saved = fx.db().get_session(&sid).expect("read session");
    assert_eq!(saved.title.as_deref(), Some("renamed"));
    assert_eq!(saved.model.as_deref(), Some("claude-opus-4-1"));

    assert_eq!(fx.invocation_lines().len(), 0);
    fx.shutdown().await;
}
