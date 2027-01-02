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
        let cli = root.join("fake-provider.sh");
        let invoke_log = root.join("invocations.log");
        fs::create_dir_all(&root).expect("mkdir root");
        write_executable(
            &cli,
            &script_body.replace("__LOG__", &invoke_log.display().to_string()),
        );
        Self::start_in_root(
            &root,
            "policy-provider-model-e2e",
            initial_settings,
            invoke_log,
            &cli,
        )
        .await
    }

    async fn start_in_root(
        root: &Path,
        tag: &str,
        initial_settings: Option<Value>,
        invoke_log: PathBuf,
        cli: &Path,
    ) -> Self {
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
        if !repo.join(".git").exists() {
            fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
            fs::write(repo.join("README.md"), "# PR6 Policy E2E\n").expect("write readme");
        }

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
            version: tag.into(),
            instance_id: tag.into(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv =
            spawn_server_with_isolated_discovery(cfg, home.clone(), discovery_bin.clone(), true)
                .await
                .expect("spawn server");
        srv.set_test_provider_bin(Some(cli.to_path_buf()));

        Self {
            srv: Some(srv),
            root: root.to_path_buf(),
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
    assert_eq!(preflight["effectiveAutonomy"], Value::Null);
    assert_eq!(preflight["requestedAutonomy"], "auto");
    assert_eq!(preflight["requestedAutonomySource"], "global_default");
    assert_eq!(
        preflight["autonomyRestrictions"],
        json!([{"reason": "non_owner_grant", "cap": "supervised"}])
    );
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
    use std::collections::BTreeSet;

    use af_desk_db::KNOWN_PROVIDER_IDS;
    use af_desk_server::providers::{ReadOnlySupport, SupportedProvider};
    use af_policy::{
        AccountCandidate, AllowlistEntry, AutonomyInput, AutonomyLevel, ElevationGrant,
        ModelResolutionInput, PolicyDecision, PolicyInput, PolicyModelTarget, StopInput,
    };
    let providers = SupportedProvider::ALL;
    let active_provider_set: BTreeSet<&str> = providers.iter().map(|p| p.id()).collect();
    assert_eq!(active_provider_set.len(), providers.len());
    let retired_providers: BTreeSet<&str> = KNOWN_PROVIDER_IDS
        .iter()
        .copied()
        .filter(|id| !active_provider_set.contains(id))
        .collect();
    for retired in &retired_providers {
        assert!(
            SupportedProvider::from_id(retired).is_err(),
            "retired provider must not resolve as active: {retired}"
        );
    }
    let model = "matrix-model";
    let account = af_desk_server::policy_shadow::IMPLICIT_DEFAULT_ACCOUNT;
    let allowlist: Vec<_> = providers
        .iter()
        .map(|p| AllowlistEntry {
            provider: p.id().to_string(),
            model: model.into(),
            account: account.into(),
        })
        .collect();
    let default_models: serde_json::Map<String, Value> = providers
        .iter()
        .map(|p| (p.id().to_string(), json!(model)))
        .collect();
    let expected_surfaces = [
        ("session", AutonomyLevel::WorkspaceAuto),
        ("bot", AutonomyLevel::ReadOnly),
        ("room", AutonomyLevel::ReadOnly),
        ("automation", AutonomyLevel::Supervised),
        ("workflow", AutonomyLevel::ReadOnly),
        ("swarm", AutonomyLevel::ReadOnly),
    ];
    let expected_surface_set: BTreeSet<&str> = expected_surfaces
        .iter()
        .map(|(surface, _)| *surface)
        .collect();
    let fx = ProviderPolicyFx::start_with_settings(
        DEFAULT_FAKE_SCRIPT,
        Some(json!({
            "providers": {"allowlist": allowlist, "defaultModels": default_models},
            "autonomy": {"default":"auto","ownerCap":"auto"},
            "automations":{"enabled":true}
        })),
    )
    .await;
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
        let matrix_obj = matrix.as_object().expect("matrix");
        let actual_matrix_providers: BTreeSet<&str> =
            matrix_obj.keys().map(String::as_str).collect();
        assert_eq!(actual_matrix_providers.len(), matrix_obj.len());
        for retired in &retired_providers {
            assert!(
                !actual_matrix_providers.contains(retired),
                "retired provider must not appear in executionMatrix: {retired}"
            );
        }
        assert_eq!(
            actual_matrix_providers, active_provider_set,
            "executionMatrix providers mismatch"
        );
        let seq = fx.db().head_seq().expect("read sequence");
        let settings_path = fx.root.join("data/settings.json");
        let settings_before = fs::read(&settings_path).expect("read settings");
        for supported in providers {
            let provider = supported.id();
            let slots_obj = matrix[provider].as_object().expect("provider slots");
            let actual_surfaces: BTreeSet<&str> = slots_obj.keys().map(String::as_str).collect();
            assert_eq!(
                actual_surfaces, expected_surface_set,
                "executionMatrix slots mismatch for {provider}"
            );
            let read_only_supported = match supported.descriptor().capabilities.read_only {
                ReadOnlySupport::Native => true,
                ReadOnlySupport::Locked(spec) => {
                    snapshot["capabilities"]["items"][spec.capability.id()]["state"] == "available"
                }
            };
            for (surface, requested) in expected_surfaces {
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
                let target = if read_only_supported {
                    PolicyModelTarget::Provider(model_input)
                } else {
                    PolicyModelTarget::ProviderWithoutReadOnly(model_input)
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
                let expected_source = if surface == "session" {
                    "global_default"
                } else {
                    "surface_default"
                };
                let expected = match decision {
                    PolicyDecision::Deny(reason) => {
                        json!({
                            "allowed": false,
                            "code": reason.as_str(),
                            "reason": af_desk_server::policy_shadow::stop_deny_message(reason),
                            "effectiveAutonomy": null,
                            "requestedAutonomy": requested.as_str(),
                            "requestedAutonomySource": expected_source,
                            "autonomyRestrictions": []
                        })
                    }
                    PolicyDecision::Allow { autonomy, .. } => {
                        json!({
                            "allowed": true,
                            "code": null,
                            "reason": null,
                            "effectiveAutonomy": autonomy.as_str(),
                            "requestedAutonomy": requested.as_str(),
                            "requestedAutonomySource": expected_source,
                            "autonomyRestrictions": []
                        })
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
    assert_eq!(st, StatusCode::OK, "{closed}");
    assert_eq!(closed["ok"], false, "{closed}");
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
    assert_eq!(st, StatusCode::BAD_REQUEST, "{closed}");
    assert_eq!(closed["error"]["code"], "unknown_provider", "{closed}");
    assert!(
        !fx.root.join("data").join("profiles").join(&id).exists(),
        "login-command must not create a profileDir for direct api accounts"
    );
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

const ALL_PROVIDERS_FAKE_SCRIPT: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "__LOG__"
acp_mode=
case "$1" in acp) acp_mode=1 ;; esac
case " $* " in *" agent --no-leader stdio "*) acp_mode=1 ;; esac
if [ -n "$acp_mode" ]; then
    while IFS= read -r line; do
      id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9][0-9]*\),.*/\1/p; s/^{"jsonrpc":"2.0","id":\([0-9][0-9]*\),.*/\1/p')
      case "$line" in
        *'"method":"initialize"'*)
          printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id" ;;
        *'"method":"session/new"'*)
          printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"agy-p4-1"}}\n' "$id" ;;
        *'"method":"_x.ai/hooks/list"'*)
          printf '{"jsonrpc":"2.0","id":%s,"result":{"result":{"hooks":[{"name":"plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]","matcher":"^Bash$","disabled":false},{"name":"plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}]}}}\n' "$id" ;;
        *'"method":"session/prompt"'*)
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agy-p4-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"agy ok"}}}}\n'
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
        *'"method":"session/close"'*)
          printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
          exit 0 ;;
        *)
          if [ -n "$id" ]; then
            printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
          fi ;;
      esac
    done
    exit 0
fi
case "$*" in
  *"exec"*)
    printf '%s\n' '{"type":"thread.started","thread_id":"codex-th-1"}'
    printf '%s\n' '{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"codex ok"}}'
    printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
    ;;
  *)
    printf '%s\n' '{"type":"result","result":"ok","session_id":"cli-s-1"}'
    ;;
esac
exit 0
"#;

#[tokio::test]
async fn account_readiness_rejects_unavailable_accounts_and_db_errors() {
    use af_desk_server::policy_shadow::{
        ProviderPolicyParams, WriteTargetsInput, enforce_provider_policy,
        is_requested_account_ready_on_db, provider_contract_input_on_db,
    };
    use af_desk_server::providers::SupportedProvider;
    use af_policy::{
        AccountCandidate, AllowlistEntry, AutonomyInput, AutonomyLevel, ElevationGrant,
        ModelResolutionInput, PolicyDecision, PolicyDenyReason, PolicyInput, PolicyModelTarget,
        StopInput,
    };

    let fx = ProviderPolicyFx::start(ALL_PROVIDERS_FAKE_SCRIPT).await;
    fx.db()
        .ensure_initial_provider_policy_seeded(&fx.root.join("data"))
        .expect("seed allowlist");
    let providers = SupportedProvider::ALL;

    for provider in providers {
        let pid = provider.id();
        for prefix in ["acc-p4-ready", "acc-p4-del", "acc-p4-off", "acc-p4-arch"] {
            let id = format!("{prefix}-{pid}");
            let (st, created) = fx
                .req(
                    Method::POST,
                    "/api/provider-accounts",
                    Some(json!({
                        "id": id,
                        "providerKind": pid,
                        "label": id,
                        "authMode": "subscription_cli"
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{pid}: {created}");
        }
        let (st, deleted) = fx
            .req(
                Method::DELETE,
                &format!("/api/provider-accounts/acc-p4-del-{pid}"),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid}: {deleted}");
        let (st, disabled) = fx
            .req(
                Method::PATCH,
                &format!("/api/provider-accounts/acc-p4-off-{pid}"),
                Some(json!({ "enabled": false })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid}: {disabled}");
        let arch_id = format!("acc-p4-arch-{pid}");
        fx.db()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE provider_accounts SET archived_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                    [arch_id.as_str()],
                )?;
                Ok(())
            })
            .expect("archive account");
    }

    let mut allowlist = Vec::new();
    for (idx, provider) in providers.iter().enumerate() {
        let pid = provider.id();
        let other_pid = providers[(idx + 1) % providers.len()].id();
        for account in [
            "default".to_string(),
            format!("acc-p4-ready-{pid}"),
            format!("acc-p4-del-{pid}"),
            format!("acc-p4-off-{pid}"),
            format!("acc-p4-arch-{pid}"),
            format!("acc-p4-ready-{other_pid}"),
        ] {
            allowlist.push(json!({
                "provider": pid,
                "model": "default",
                "account": account
            }));
        }
    }
    let (st, patched) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "allowlist": allowlist } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    for (idx, provider) in providers.iter().enumerate() {
        let pid = provider.id();
        let other_pid = providers[(idx + 1) % providers.len()].id();
        for acc in [
            format!("acc-p4-del-{pid}"),
            format!("acc-p4-off-{pid}"),
            format!("acc-p4-arch-{pid}"),
            format!("default:{other_pid}"),
            "legacy:deleted-1".to_string(),
        ] {
            let (st, resp) = fx
                .req(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": pid,
                        "accountId": acc,
                        "text": "P4_UNAVAILABLE_BLOCKED",
                        "cwd": fx.repo.display().to_string()
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CONFLICT, "{pid} {acc}: {resp}");
            assert_eq!(
                resp["error"]["code"], "account_unavailable",
                "{pid} {acc}: {resp}"
            );

            let (st, eval) = fx
                .req(
                    Method::POST,
                    "/api/policy/evaluate",
                    Some(json!({
                        "provider": pid,
                        "surface": "session",
                        "accountId": acc
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{pid} {acc}: {eval}");
            assert_eq!(eval["allowed"], false, "{pid} {acc}: {eval}");
            assert_eq!(eval["code"], "account_unavailable", "{pid} {acc}: {eval}");
        }

        let foreign = format!("acc-p4-ready-{other_pid}");
        let (st, resp) = fx
            .req(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": pid,
                    "accountId": foreign,
                    "text": "P4_FOREIGN_BLOCKED",
                    "cwd": fx.repo.display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{pid} {foreign}: {resp}");
        assert_eq!(
            resp["error"]["code"], "credential_forwarding_forbidden",
            "{pid} {foreign}: {resp}"
        );

        let (st, eval) = fx
            .req(
                Method::POST,
                "/api/policy/evaluate",
                Some(json!({
                    "provider": pid,
                    "surface": "session",
                    "accountId": foreign
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid} {foreign}: {eval}");
        assert_eq!(eval["allowed"], false, "{pid} {foreign}: {eval}");
        assert_eq!(
            eval["code"], "credential_forwarding_forbidden",
            "{pid} {foreign}: {eval}"
        );
    }

    assert!(
        fx.invocation_lines().is_empty(),
        "cli must not run on denied accounts: {:?}",
        fx.invocation_lines()
    );

    let first_pid = providers[0].id();
    let stored_default_alias = format!("default:{first_pid}");
    fx.db()
        .create_provider_account(&json!({
            "id": stored_default_alias,
            "providerKind": first_pid,
            "label": "Disabled Default Alias",
            "authMode": "subscription_cli",
            "enabled": false
        }))
        .expect("create disabled stored default alias");
    let (st, resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": first_pid,
                "accountId": stored_default_alias,
                "text": "P4_DISABLED_ALIAS_BLOCKED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "account_unavailable", "{resp}");

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE provider_accounts SET enabled = 1, archived_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                [stored_default_alias.as_str()],
            )?;
            Ok(())
        })
        .expect("archive stored default alias");
    let (st, resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": first_pid,
                "accountId": stored_default_alias,
                "text": "P4_ARCHIVED_ALIAS_BLOCKED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "account_unavailable", "{resp}");
    assert!(
        fx.invocation_lines().is_empty(),
        "cli must not run on disabled or archived stored alias: {:?}",
        fx.invocation_lines()
    );
    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM provider_accounts WHERE id = ?1",
                [stored_default_alias.as_str()],
            )?;
            Ok(())
        })
        .expect("cleanup stored default alias");

    let stored_default_id = "default";
    let other_pid_for_default = providers[1 % providers.len()].id();
    fx.db()
        .create_provider_account(&json!({
            "id": stored_default_id,
            "providerKind": first_pid,
            "label": "Disabled Stored Default",
            "authMode": "subscription_cli",
            "enabled": false
        }))
        .expect("create disabled stored default account");
    let (st, resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": first_pid,
                "accountId": stored_default_id,
                "text": "P4_DISABLED_STORED_DEFAULT_BLOCKED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "account_unavailable", "{resp}");
    let (st, eval) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": first_pid,
                "surface": "session",
                "accountId": stored_default_id
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval}");
    assert_eq!(eval["allowed"], false, "{eval}");
    assert_eq!(eval["code"], "account_unavailable", "{eval}");
    let (st, resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": other_pid_for_default,
                "accountId": stored_default_id,
                "text": "P4_FOREIGN_STORED_DEFAULT_BLOCKED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(
        resp["error"]["code"], "credential_forwarding_forbidden",
        "{resp}"
    );
    let (st, eval) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": other_pid_for_default,
                "surface": "session",
                "accountId": stored_default_id
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval}");
    assert_eq!(eval["allowed"], false, "{eval}");
    assert_eq!(eval["code"], "credential_forwarding_forbidden", "{eval}");
    for alias in [None, Some(format!("default:{first_pid}"))] {
        let mut eval_body = json!({
            "provider": first_pid,
            "surface": "session"
        });
        if let Some(a) = &alias {
            eval_body["accountId"] = json!(a);
        }
        let (st, eval_ok) = fx
            .req(Method::POST, "/api/policy/evaluate", Some(eval_body))
            .await;
        assert_eq!(st, StatusCode::OK, "{alias:?}: {eval_ok}");
        assert_eq!(eval_ok["allowed"], true, "{alias:?}: {eval_ok}");
    }
    let other_alias = format!("default:{other_pid_for_default}");
    let (st, eval_other_ok) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": other_pid_for_default,
                "surface": "session",
                "accountId": other_alias
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval_other_ok}");
    assert_eq!(eval_other_ok["allowed"], true, "{eval_other_ok}");
    let (st, alias_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": other_pid_for_default,
                "accountId": other_alias,
                "text": "P4_UNSTORED_ALIAS_WITH_FOREIGN_DEFAULT_OK",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{alias_sess}");
    let alias_sid = alias_sess["sessionId"].as_str().expect("sid").to_string();
    let alias_settled = fx.wait_session_terminal(&alias_sid).await;
    assert_eq!(
        alias_settled["turns"][0]["status"], "completed",
        "{alias_settled}"
    );
    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM provider_accounts WHERE id = ?1",
                [stored_default_id],
            )?;
            Ok(())
        })
        .expect("cleanup stored default row");

    let sentinel_id = af_desk_server::policy_shadow::IMPLICIT_DEFAULT_ACCOUNT;
    fx.db()
        .create_provider_account(&json!({
            "id": sentinel_id,
            "providerKind": first_pid,
            "label": "Disabled Stored Sentinel",
            "authMode": "subscription_cli",
            "enabled": false
        }))
        .expect("create disabled stored sentinel account");
    let (st, resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": first_pid,
                "accountId": sentinel_id,
                "text": "P4_DISABLED_SENTINEL_BLOCKED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "account_unavailable", "{resp}");
    let (st, eval) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": first_pid,
                "surface": "session",
                "accountId": sentinel_id
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval}");
    assert_eq!(eval["allowed"], false, "{eval}");
    assert_eq!(eval["code"], "account_unavailable", "{eval}");
    let (st, resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": other_pid_for_default,
                "accountId": sentinel_id,
                "text": "P4_FOREIGN_SENTINEL_BLOCKED",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(
        resp["error"]["code"], "credential_forwarding_forbidden",
        "{resp}"
    );
    let (st, eval) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": other_pid_for_default,
                "surface": "session",
                "accountId": sentinel_id
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval}");
    assert_eq!(eval["allowed"], false, "{eval}");
    assert_eq!(eval["code"], "credential_forwarding_forbidden", "{eval}");
    fx.db()
        .with_conn(|conn| {
            conn.execute("DELETE FROM provider_accounts WHERE id = ?1", [sentinel_id])?;
            Ok(())
        })
        .expect("cleanup stored sentinel row");

    let db = fx.db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_accounts \
             (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
              profile_dir, created_at, updated_at, archived_at) \
             VALUES ('acc-acme-off', 'acme-local', 'Off', 'local_none', 0, 'host_default', \
                     NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL)",
            [],
        )?;
        conn.execute(
            "INSERT INTO provider_accounts \
             (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
              profile_dir, created_at, updated_at, archived_at) \
             VALUES ('acc-acme-arch', 'acme-local', 'Arch', 'local_none', 1, 'host_default', \
                     NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed unseen provider accounts");

    let autonomy = AutonomyInput {
        requested: AutonomyLevel::WorkspaceAuto,
        owner_cap: AutonomyLevel::Full,
        unattended_cap: AutonomyLevel::Full,
        shape_cap: AutonomyLevel::Full,
        parent_cap: AutonomyLevel::Full,
        grant: ElevationGrant::Owner,
        attended: true,
        is_blackbox: false,
    };
    let foreign_for_unseen = format!("acc-p4-ready-{}", providers[0].id());
    for acc in [
        "acc-acme-deleted",
        "acc-acme-off",
        "acc-acme-arch",
        foreign_for_unseen.as_str(),
    ] {
        let ready =
            is_requested_account_ready_on_db(&db, "acme-local", Some(acc)).expect("read db");
        assert!(!ready, "acme-local {acc}");
        let decision = af_policy::effective_policy(&PolicyInput {
            stop: StopInput::default(),
            disabled_providers: Vec::new(),
            target: PolicyModelTarget::Provider(ModelResolutionInput {
                provider: "acme-local".into(),
                requested_model: None,
                default_model: Some("default".into()),
                requested_account: AccountCandidate {
                    account: acc.into(),
                    ready,
                },
                allowlist: vec![AllowlistEntry {
                    provider: "acme-local".into(),
                    model: "default".into(),
                    account: acc.into(),
                }],
                backup_accounts: Vec::new(),
                backup_switch_enabled: false,
            }),
            protected_paths: Default::default(),
            autonomy,
            provider_contract: provider_contract_input_on_db(&db, "acme-local", Some(acc)),
        });
        let expected_deny = if acc == foreign_for_unseen.as_str() {
            PolicyDenyReason::CredentialForwardingForbidden
        } else {
            PolicyDenyReason::AccountUnavailable
        };
        assert_eq!(
            decision,
            PolicyDecision::Deny(expected_deny),
            "acme-local {acc}"
        );
    }

    let migrations = af_desk_db::test_support::migrations_dir();
    let err_db =
        DeskDb::open(&fx.root.join("data/db-err.db"), Some(&migrations)).expect("open error db");
    err_db
        .with_conn(|conn| {
            conn.execute_batch("DROP TABLE provider_accounts;")?;
            Ok(())
        })
        .expect("drop provider_accounts");
    let first_pid = providers[0].id();
    let ready_first = format!("acc-p4-ready-{first_pid}");
    let data_dir = fx.root.join("data");
    for pid in [first_pid, "acme-local"] {
        assert!(
            is_requested_account_ready_on_db(&err_db, pid, Some(ready_first.as_str())).is_err(),
            "{pid} must not pass when db fails"
        );
        assert!(
            is_requested_account_ready_on_db(&err_db, pid, Some("default")).is_err(),
            "{pid} stored default check must fail closed when db fails"
        );
        for default_acc in [None, Some("")] {
            assert!(
                is_requested_account_ready_on_db(&err_db, pid, default_acc)
                    .expect("empty account skips db"),
                "{pid} {default_acc:?}"
            );
        }
    }
    assert!(
        enforce_provider_policy(ProviderPolicyParams {
            db: &err_db,
            data_dir: &data_dir,
            host_mode: HostMode::Normal,
            scope_paused: false,
            project_paused: false,
            requested_provider: first_pid,
            requested_model: None,
            requested_account: Some(ready_first.as_str()),
            account_ready: true,
            backup_accounts: Vec::new(),
            write_targets: WriteTargetsInput::empty(),
            autonomy,
        })
        .is_err()
    );
    assert!(
        enforce_provider_policy(ProviderPolicyParams {
            db: &err_db,
            data_dir: &data_dir,
            host_mode: HostMode::Normal,
            scope_paused: false,
            project_paused: false,
            requested_provider: first_pid,
            requested_model: None,
            requested_account: Some("default"),
            account_ready: true,
            backup_accounts: Vec::new(),
            write_targets: WriteTargetsInput::empty(),
            autonomy,
        })
        .is_err(),
        "explicit default must fail closed when db fails"
    );
    for default_acc in [None, Some("")] {
        assert!(
            enforce_provider_policy(ProviderPolicyParams {
                db: &err_db,
                data_dir: &data_dir,
                host_mode: HostMode::Normal,
                scope_paused: false,
                project_paused: false,
                requested_provider: first_pid,
                requested_model: None,
                requested_account: default_acc,
                account_ready: true,
                backup_accounts: Vec::new(),
                write_targets: WriteTargetsInput::empty(),
                autonomy,
            })
            .is_ok(),
            "{default_acc:?}"
        );
    }

    fx.shutdown().await;
}

#[tokio::test]
async fn default_login_and_ready_accounts_start_without_blocking() {
    use af_desk_server::policy_shadow::is_requested_account_ready_on_db;
    use af_desk_server::providers::SupportedProvider;

    let fx = ProviderPolicyFx::start(ALL_PROVIDERS_FAKE_SCRIPT).await;
    fx.db()
        .ensure_initial_provider_policy_seeded(&fx.root.join("data"))
        .expect("seed allowlist");
    let providers = SupportedProvider::ALL;
    let mut expected_invocations = 0usize;

    for (idx, provider) in providers.iter().enumerate() {
        let pid = provider.id();
        let other_pid = providers[(idx + 1) % providers.len()].id();
        for eval_account in [Value::Null, json!(""), json!("default")] {
            let mut body = json!({
                "provider": pid,
                "surface": "session"
            });
            if !eval_account.is_null() {
                body["accountId"] = eval_account.clone();
            }
            let (st, eval) = fx
                .req(Method::POST, "/api/policy/evaluate", Some(body))
                .await;
            assert_eq!(st, StatusCode::OK, "{pid} {eval_account}: {eval}");
            assert_eq!(eval["allowed"], true, "{pid} {eval_account}: {eval}");
        }

        let default_alias = format!("default:{pid}");
        let (st, eval_auto) = fx
            .req(
                Method::POST,
                "/api/policy/evaluate",
                Some(json!({
                    "provider": pid,
                    "surface": "automation",
                    "accountId": default_alias
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid} automation alias: {eval_auto}");
        assert_eq!(
            eval_auto["allowed"], true,
            "{pid} automation alias: {eval_auto}"
        );

        let foreign_alias = format!("default:{other_pid}");
        let (st, eval_auto_foreign) = fx
            .req(
                Method::POST,
                "/api/policy/evaluate",
                Some(json!({
                    "provider": pid,
                    "surface": "automation",
                    "accountId": foreign_alias
                })),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "{pid} automation foreign alias: {eval_auto_foreign}"
        );
        assert_eq!(
            eval_auto_foreign["allowed"], false,
            "{pid} automation foreign alias: {eval_auto_foreign}"
        );
        assert_eq!(
            eval_auto_foreign["code"], "account_unavailable",
            "{pid} automation foreign alias: {eval_auto_foreign}"
        );
        for session_account in [None, Some(""), Some(default_alias.as_str())] {
            let mut body = json!({
                "provider": pid,
                "text": "P4_DEFAULT_START_OK",
                "cwd": fx.repo.display().to_string()
            });
            if let Some(acc) = session_account {
                body["accountId"] = json!(acc);
            }
            let (st, sess) = fx.req(Method::POST, "/api/sessions", Some(body)).await;
            assert_eq!(st, StatusCode::CREATED, "{pid} {session_account:?}: {sess}");
            let sid = sess["sessionId"].as_str().expect("sid").to_string();
            let settled = fx.wait_session_terminal(&sid).await;
            assert_eq!(
                settled["turns"][0]["status"], "completed",
                "{pid} {session_account:?}: {settled}"
            );
            expected_invocations += 1;
        }
    }

    for provider in providers {
        let pid = provider.id();
        let ready_id = format!("acc-p4-ok-{pid}");
        let (st, created) = fx
            .req(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": ready_id,
                    "providerKind": pid,
                    "label": format!("Ready {pid}"),
                    "authMode": "subscription_cli"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{pid}: {created}");

        let (st, eval) = fx
            .req(
                Method::POST,
                "/api/policy/evaluate",
                Some(json!({
                    "provider": pid,
                    "surface": "session",
                    "accountId": ready_id
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid}: {eval}");
        assert_eq!(eval["allowed"], true, "{pid}: {eval}");

        let (st, sess) = fx
            .req(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": pid,
                    "accountId": ready_id,
                    "text": "P4_READY_ACCOUNT_OK",
                    "cwd": fx.repo.display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{pid}: {sess}");
        let sid = sess["sessionId"].as_str().expect("sid").to_string();
        let settled = fx.wait_session_terminal(&sid).await;
        assert_eq!(
            settled["turns"][0]["status"], "completed",
            "{pid}: {settled}"
        );
        assert_eq!(
            settled["session"]["accountId"], ready_id,
            "{pid}: session must keep selected account {ready_id}: {settled}"
        );
        assert_eq!(
            fx.db()
                .session_login_in_use(&sid, pid)
                .expect("read login in use"),
            Some(Some(ready_id.clone())),
            "{pid}: turn must record selected account {ready_id}"
        );
        expected_invocations += 1;
    }

    assert_eq!(fx.invocation_lines().len(), expected_invocations);

    let db = fx.db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_accounts \
             (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
              profile_dir, created_at, updated_at, archived_at) \
             VALUES ('acc-acme-ready', 'acme-local', 'Ready', 'local_none', 1, 'host_default', \
                     NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL)",
            [],
        )?;
        Ok(())
    })
    .expect("seed ready unseen provider account");

    for account in [
        None,
        Some(""),
        Some("default"),
        Some("default:acme-local"),
        Some("acc-acme-ready"),
    ] {
        assert!(
            is_requested_account_ready_on_db(&db, "acme-local", account).expect("ready"),
            "acme-local {account:?}"
        );
    }

    fx.shutdown().await;
}

#[tokio::test]
async fn unavailable_chat_account_keeps_policy_account_for_bot_and_resend() {
    let fx = ProviderPolicyFx::start(ALL_PROVIDERS_FAKE_SCRIPT).await;
    fx.db()
        .ensure_initial_provider_policy_seeded(&fx.root.join("data"))
        .expect("seed allowlist");

    let (st, bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-helper",
                "slug": "helper",
                "displayName": "Helper",
                "role": "assistant",
                "agentHarness": "codex",
                "subagentConfig": { "mode": "off" }
            })),
        )
        .await;
    assert!(st.is_success(), "{bot}");

    for (id, kind) in [("acc-work", "claude"), ("acc-codex-1", "codex")] {
        let (st, created) = fx
            .req(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": id,
                    "providerKind": kind,
                    "label": id,
                    "authMode": "subscription_cli"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st, patched) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "allowlist": [
                        { "provider": "claude", "model": "default", "account": "acc-work" },
                        { "provider": "codex", "model": "default", "account": "default" },
                        { "provider": "codex", "model": "default", "account": "acc-codex-1" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "accountId": "acc-work",
                "cwd": fx.repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();
    let msg_path = format!("/api/sessions/{sid}/messages");

    let first_msg = json!({ "text": "first turn", "clientMessageId": "msg-keep-1" });
    let (st, sent) = fx
        .req(Method::POST, &msg_path, Some(first_msg.clone()))
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let settled = fx.wait_session_terminal(&sid).await;
    assert_eq!(settled["turns"][0]["status"], "completed", "{settled}");
    let first_turn_id = settled["turns"][0]["id"]
        .as_str()
        .expect("turn id")
        .to_string();

    let (st, disabled) = fx
        .req(
            Method::PATCH,
            "/api/provider-accounts/acc-work",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{disabled}");

    let (st, blocked) = fx
        .req(
            Method::POST,
            &msg_path,
            Some(json!({ "text": "next turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["error"]["code"], "account_unavailable", "{blocked}");

    let (st, dup) = fx
        .req(Method::POST, &msg_path, Some(first_msg.clone()))
        .await;
    assert_eq!(st, StatusCode::OK, "{dup}");
    assert_eq!(dup["duplicate"], true, "{dup}");
    assert_eq!(dup["turnId"], first_turn_id, "{dup}");

    let (st, bot_call) = fx
        .req(
            Method::POST,
            &msg_path,
            Some(json!({ "text": "@helper check this" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bot_call}");
    let deadline = Instant::now() + POLL_TIMEOUT;
    let bot_settled = loop {
        let (st, detail) = fx
            .req(Method::GET, &format!("/api/sessions/{sid}"), None)
            .await;
        if st == StatusCode::OK
            && let Some(turns) = detail.get("turns").and_then(Value::as_array)
            && turns.len() >= 2
            && matches!(
                turns[1]["status"].as_str(),
                Some("completed" | "failed" | "interrupted")
            )
        {
            break detail;
        }
        assert!(Instant::now() < deadline, "bot mention turn did not settle");
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    assert_eq!(
        bot_settled["turns"][1]["status"], "completed",
        "{bot_settled}"
    );

    let (st, deleted) = fx
        .req(Method::DELETE, "/api/provider-accounts/acc-work", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{deleted}");
    let (st, dup_after_delete) = fx
        .req(Method::POST, &msg_path, Some(first_msg.clone()))
        .await;
    assert_eq!(st, StatusCode::OK, "{dup_after_delete}");
    assert_eq!(dup_after_delete["duplicate"], true, "{dup_after_delete}");

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET account_id = 'acc-codex-1' WHERE id = ?1",
                [sid.as_str()],
            )?;
            Ok(())
        })
        .expect("set cross-provider account");

    let (st, foreign_dup) = fx
        .req(Method::POST, &msg_path, Some(first_msg.clone()))
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{foreign_dup}");
    assert_eq!(
        foreign_dup["error"]["code"], "credential_forwarding_forbidden",
        "{foreign_dup}"
    );

    let (st, foreign_bot) = fx
        .req(
            Method::POST,
            &msg_path,
            Some(json!({ "text": "@helper check this" })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{foreign_bot}");
    assert_eq!(
        foreign_bot["error"]["code"], "credential_forwarding_forbidden",
        "{foreign_bot}"
    );

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET account_id = NULL WHERE id = ?1",
                [sid.as_str()],
            )?;
            Ok(())
        })
        .expect("clear session account_id");
    fx.db()
        .set_session_login_in_use(&sid, "claude", Some("acc-codex-1"))
        .expect("set foreign session_login_in_use");

    let (st, login_dup) = fx.req(Method::POST, &msg_path, Some(first_msg)).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{login_dup}");
    assert_eq!(
        login_dup["error"]["code"], "credential_forwarding_forbidden",
        "{login_dup}"
    );

    let (st, login_bot) = fx
        .req(
            Method::POST,
            &msg_path,
            Some(json!({ "text": "@helper check this" })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{login_bot}");
    assert_eq!(
        login_bot["error"]["code"], "credential_forwarding_forbidden",
        "{login_bot}"
    );

    fx.shutdown().await;
}

#[tokio::test]
async fn fresh_install_allows_all_visible_models_and_recomputes_stale_context_window() {
    let root = std::env::temp_dir().join(format!(
        "af-fresh-visible-models-e2e-{}",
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
    fs::write(repo.join("README.md"), "# 5047 E2E\n").expect("write readme");

    write_executable(
        &discovery_bin.join("claude"),
        "#!/bin/sh\nread -r _line\necho '{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{\"models\":[{\"value\":\"claude-fresh-live-1\",\"displayName\":\"Claude Fresh 1\",\"supportedEffortLevels\":[\"low\",\"medium\"]},{\"value\":\"claude-opus-4-6\",\"displayName\":\"Claude Opus 4.6\",\"supportedEffortLevels\":[\"high\"]}]}}}'\n",
    );
    write_executable(
        &discovery_bin.join("codex"),
        "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *\"\\\"initialize\\\"\"*) printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"userAgent\":\"codex-test\"}}' ;;\n    *\"\\\"id\\\":2\"*) printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"data\":[{\"model\":\"codex-fresh-live-1\",\"displayName\":\"Codex Fresh 1\",\"supportedReasoningEfforts\":[{\"reasoningEffort\":\"medium\"}],\"defaultReasoningEffort\":\"medium\",\"isDefault\":true}]}}' ; break ;;\n  esac\ndone\n",
    );
    write_executable(
        &discovery_bin.join("agy"),
        "#!/bin/sh\nprintf 'gemini-4-neon\\tGemini 4 Neon\\nagy-fresh-live-1\\tAgy Fresh 1\\n'\n",
    );
    write_executable(
        &discovery_bin.join("grok"),
        "#!/bin/sh\nif [ \"$1\" = \"models\" ]; then printf 'Available models:\\n  - default\\n  * grok-4.7 (default)\\n  - grok-4.6\\n'; fi\n",
    );

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".into(),
        token: TOKEN.into(),
        allowed_origins: vec![],
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock,
        data_dir: Some(data.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "5047-e2e".into(),
        instance_id: "5047-e2e".into(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, home.clone(), discovery_bin.clone(), false)
        .await
        .expect("spawn server with isolated live discovery");
    let mut fx = ProviderPolicyFx {
        srv: Some(srv),
        root: root.clone(),
        repo: repo.clone(),
        invoke_log: root.join("invocations.log"),
    };

    for provider in ["claude", "codex", "agy", "grok"] {
        let (st, refreshed) = fx
            .req(
                Method::POST,
                &format!("/api/providers/{provider}/refresh-models"),
                Some(json!({})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {refreshed}");
        assert_eq!(refreshed["status"], "live", "{provider}: {refreshed}");
        if provider == "grok" {
            assert_eq!(refreshed["omittedModelCount"], 1, "{provider}: {refreshed}");
            assert_eq!(
                refreshed["omittedModelReasons"],
                json!([{ "reason": "unsupported_model", "count": 1, "samples": ["default"] }]),
                "{provider}: {refreshed}"
            );
        } else {
            assert_eq!(refreshed["omittedModelCount"], 0, "{provider}: {refreshed}");
            assert!(
                refreshed.get("omittedModelReasons").is_none(),
                "{provider}: {refreshed}"
            );
        }
        assert!(
            refreshed.get("discoveryFailureKind").is_none(),
            "{provider}: {refreshed}"
        );
    }

    let (st, snap) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    let providers = snap["runner"]["providers"].as_array().expect("providers");
    let mut visible_by_provider: Vec<(String, Vec<String>)> = Vec::new();
    for prov_id in ["claude", "codex", "agy", "grok"] {
        let entry = providers
            .iter()
            .find(|p| p["id"] == prov_id)
            .unwrap_or_else(|| panic!("missing provider {prov_id} in {snap}"));
        let model_ids: Vec<String> = entry["models"]
            .as_array()
            .expect("models array")
            .iter()
            .map(|m| {
                assert!(m["label"].as_str().is_some_and(|s| !s.is_empty()), "{m}");
                m["id"].as_str().expect("model id").to_string()
            })
            .collect();
        assert!(!model_ids.is_empty(), "{prov_id} models empty");
        visible_by_provider.push((prov_id.to_string(), model_ids));
    }

    let grok_models = &visible_by_provider
        .iter()
        .find(|(p, _)| p == "grok")
        .expect("grok")
        .1;
    assert!(
        grok_models.iter().any(|m| m == "grok-4.7"),
        "{grok_models:?}"
    );

    let (st, created_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "grok",
                "model": "grok-4.7",
                "cwd": repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_sess}");
    let patch_sid = created_sess["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    for (prov_id, model_ids) in &visible_by_provider {
        for model_id in model_ids {
            let (est, eval_ok) = fx
                .req(
                    Method::POST,
                    "/api/policy/evaluate",
                    Some(json!({
                        "provider": prov_id,
                        "surface": "session",
                        "model": model_id
                    })),
                )
                .await;
            assert_eq!(est, StatusCode::OK, "{prov_id}/{model_id}: {eval_ok}");
            assert_eq!(eval_ok["allowed"], true, "{prov_id}/{model_id}: {eval_ok}");

            let (cst, created_ok) = fx
                .req(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({
                        "provider": prov_id,
                        "model": model_id,
                        "cwd": repo.display().to_string()
                    })),
                )
                .await;
            assert_eq!(
                cst,
                StatusCode::CREATED,
                "{prov_id}/{model_id}: {created_ok}"
            );

            let (pst, patched) = fx
                .req(
                    Method::PATCH,
                    &format!("/api/sessions/{patch_sid}"),
                    Some(json!({
                        "provider": prov_id,
                        "model": model_id
                    })),
                )
                .await;
            assert_eq!(pst, StatusCode::OK, "{prov_id}/{model_id}: {patched}");
        }

        let (est_bad, eval_bad) = fx
            .req(
                Method::POST,
                "/api/policy/evaluate",
                Some(json!({
                    "provider": prov_id,
                    "surface": "session",
                    "model": "blocked-model-uniform-check"
                })),
            )
            .await;
        assert_eq!(est_bad, StatusCode::OK, "{prov_id}: {eval_bad}");
        assert_eq!(eval_bad["allowed"], false, "{prov_id}: {eval_bad}");
        assert_eq!(
            eval_bad["code"], "model_not_allowed",
            "{prov_id}: {eval_bad}"
        );
        assert_eq!(
            eval_bad["reason"], "Model is not allowed.",
            "{prov_id}: {eval_bad}"
        );

        let (pst_bad, patch_bad) = fx
            .req(
                Method::PATCH,
                &format!("/api/sessions/{patch_sid}"),
                Some(json!({
                    "provider": prov_id,
                    "model": "blocked-model-uniform-check"
                })),
            )
            .await;
        assert_eq!(pst_bad, StatusCode::CONFLICT, "{prov_id}: {patch_bad}");
        assert_eq!(
            patch_bad["error"]["code"], "model_not_allowed",
            "{prov_id}: {patch_bad}"
        );
        assert_eq!(
            patch_bad["error"]["message"], "Model is not allowed.",
            "{prov_id}: {patch_bad}"
        );
    }

    let cache_path = data.join("provider-models-cache.json");
    let mut cache_json: Value =
        serde_json::from_str(&fs::read_to_string(&cache_path).expect("read cache"))
            .expect("parse cache");
    for prov_id in ["claude", "codex", "agy", "grok"] {
        for model in cache_json["providers"][prov_id]["models"]
            .as_array()
            .expect("cached models")
        {
            assert!(model.get("contextWindow").is_none(), "{prov_id}: {model}");
            assert!(model.get("family").is_none(), "{prov_id}: {model}");
            assert!(model.get("visualDecision").is_none(), "{prov_id}: {model}");
            assert!(model.get("orchestration").is_none(), "{prov_id}: {model}");
        }
    }

    cache_json["providers"]["agy"]["models"][0]["contextWindow"] = json!(7);
    fs::write(&cache_path, cache_json.to_string()).expect("write stale agy cache");

    let cur_allowlist = af_desk_db::read_provider_allowlist(&af_desk_db::read_settings_json(&data))
        .expect("allowlist");
    let narrowed: Vec<_> = cur_allowlist
        .into_iter()
        .filter(|e| !(e.provider == "grok" && e.model == "grok-4.7"))
        .collect();
    let (st, patch_allow) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "allowlist": narrowed } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patch_allow}");
    let (st, grok_refresh_after_owner) = fx
        .req(
            Method::POST,
            "/api/providers/grok/refresh-models",
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{grok_refresh_after_owner}");
    let (st, eval_removed) = fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": "grok",
                "surface": "session",
                "model": "grok-4.7"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval_removed}");
    assert_eq!(eval_removed["allowed"], false, "{eval_removed}");
    assert_eq!(eval_removed["code"], "model_not_allowed", "{eval_removed}");
    fx.srv.take().expect("running server").shutdown().await;

    let cfg2 = Config {
        port: 0,
        host: "127.0.0.1".into(),
        token: TOKEN.into(),
        allowed_origins: vec![],
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.join("lock"),
        data_dir: Some(data),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "5047-e2e".into(),
        instance_id: "5047-e2e".into(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv2 = spawn_server_with_isolated_discovery(cfg2, home, discovery_bin, false)
        .await
        .expect("respawn server with stale cache");
    let mut fx2 = ProviderPolicyFx {
        srv: Some(srv2),
        root: root.clone(),
        repo: repo.clone(),
        invoke_log: PathBuf::new(),
    };
    let (st, snap2) = fx2.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap2}");
    let agy2 = snap2["runner"]["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .find(|p| p["id"] == "agy")
        .unwrap_or_else(|| panic!("missing agy in snap2: {snap2}"));
    assert_eq!(agy2["capabilities"]["discoveryStatus"], "live", "{agy2}");
    assert_eq!(agy2["models"][0]["id"], "gemini-4-neon");
    assert_eq!(agy2["models"][0]["contextWindow"], 1_000_000);
    fx2.srv.take().expect("running server 2").shutdown().await;
    drop(fx2);
    drop(fx);
}

#[tokio::test]
async fn boot_re_enrolls_cached_live_models_when_auto_managed() {
    let root =
        std::env::temp_dir().join(format!("af-boot-reenroll-cache-{}", uuid::Uuid::new_v4()));
    let data = root.join("data");
    let lock = root.join("lock");
    let repo = root.join("repo");
    let home = root.join("home");
    let discovery_bin = root.join("discovery-bin");
    for dir in [&data, &lock, &repo, &home, &discovery_bin] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    write_executable(
        &discovery_bin.join("agy"),
        "#!/bin/sh\nprintf 'agy-crash-recover-1\\tAgy Crash Recover 1\\n'\n",
    );

    let cfg1 = Config {
        port: 0,
        host: "127.0.0.1".into(),
        token: TOKEN.into(),
        allowed_origins: vec![],
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock.clone(),
        data_dir: Some(data.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "5047-boot-recover".into(),
        instance_id: "5047-boot-recover".into(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv1 =
        spawn_server_with_isolated_discovery(cfg1, home.clone(), discovery_bin.clone(), false)
            .await
            .expect("spawn server 1");
    let mut fx1 = ProviderPolicyFx {
        srv: Some(srv1),
        root: root.clone(),
        repo: repo.clone(),
        invoke_log: PathBuf::new(),
    };
    let (st, eval_before) = fx1
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": "agy",
                "surface": "session",
                "model": "agy-crash-recover-1"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval_before}");
    assert_eq!(eval_before["allowed"], false, "{eval_before}");
    fx1.srv.take().expect("srv1").shutdown().await;

    let agy_bin = discovery_bin.join("agy");
    let meta = fs::metadata(&agy_bin).expect("stat agy");
    let mtime = meta
        .modified()
        .expect("mtime")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("epoch")
        .as_secs();
    fs::write(
        data.join("provider-models-cache.json"),
        json!({
            "version": 2,
            "providers": {
                "agy": {
                    "provider": "agy",
                    "fingerprint": {
                        "binaryPath": agy_bin.display().to_string(),
                        "fileSizeBytes": meta.len(),
                        "mtimeUnixSecs": mtime
                    },
                    "status": "live",
                    "fetchedAt": chrono::Utc::now().to_rfc3339(),
                    "models": [{ "id": "agy-crash-recover-1", "label": "Agy Crash Recover 1" }]
                }
            }
        })
        .to_string(),
    )
    .expect("write cached live agy model");

    let cfg2 = Config {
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
        version: "5047-boot-recover".into(),
        instance_id: "5047-boot-recover".into(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv2 = spawn_server_with_isolated_discovery(cfg2, home, discovery_bin, false)
        .await
        .expect("spawn server 2");
    let mut fx2 = ProviderPolicyFx {
        srv: Some(srv2),
        root,
        repo,
        invoke_log: PathBuf::new(),
    };
    let (st, eval_after) = fx2
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": "agy",
                "surface": "session",
                "model": "agy-crash-recover-1"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval_after}");
    assert_eq!(eval_after["allowed"], true, "{eval_after}");
    fx2.srv.take().expect("srv2").shutdown().await;
    drop(fx2);
    drop(fx1);
}

fn recovery_cli_script(root: &Path) -> (PathBuf, PathBuf) {
    fs::create_dir_all(root).expect("mkdir root");
    let invoke_log = root.join("invocations.log");
    let cli = root.join("fake-provider.sh");
    let script = r#"#!/bin/sh
printf '%s\n' "$*" >> "__LOG__"
echo '{"type":"thread.started","thread_id":"t-4973"}'
echo '{"type":"item.completed","item":{"id":"m-1","type":"agent_message","text":"recovered-ok"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;
    write_executable(
        &cli,
        &script.replace("__LOG__", &invoke_log.display().to_string()),
    );
    (cli, invoke_log)
}

#[tokio::test]
async fn install_origin_unknown_surfaces_recovery_blocks_auto_exec_and_recovers_atomically() {
    let zero_root = std::env::temp_dir().join(format!("af-4973-zero-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(zero_root.join("data")).expect("mkdir zero data");
    fs::write(zero_root.join("data/agentflow.db"), b"").expect("write 0-byte db");
    let (zero_cli, zero_log) = recovery_cli_script(&zero_root);
    let mut zero_fx =
        ProviderPolicyFx::start_in_root(&zero_root, "4973-zero", None, zero_log, &zero_cli).await;
    assert_eq!(
        zero_fx
            .db()
            .read_limit_resume_install_origin()
            .expect("read zero origin"),
        af_desk_db::settings::LimitResumeInstallOrigin::Unknown
    );
    assert!(
        !zero_root.join("data/settings.json").exists(),
        "0-byte Unknown DB must not create settings.json"
    );
    let (st, zero_eval) = zero_fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({ "provider": "codex", "surface": "session" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{zero_eval}");
    assert_eq!(zero_eval["allowed"], false, "{zero_eval}");
    assert_eq!(zero_eval["code"], "install_origin_unknown", "{zero_eval}");
    assert!(
        zero_eval["reason"]
            .as_str()
            .is_some_and(|r| r.contains("confirm-install-origin")),
        "{zero_eval}"
    );
    let (st, zero_snap) = zero_fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{zero_snap}");
    assert_eq!(
        zero_snap["executionMatrix"]["codex"]["session"]["code"], "install_origin_unknown",
        "{zero_snap}"
    );
    assert!(
        !zero_root.join("data/settings.json").exists(),
        "policy evaluate and snapshot must not create settings.json"
    );
    let (st, zero_create) = zero_fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "cwd": zero_fx.repo.display().to_string(),
                "text": "blocked"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{zero_create}");
    assert_eq!(
        zero_create["error"]["code"], "install_origin_unknown",
        "{zero_create}"
    );
    let (st, zero_inspect) = zero_fx
        .req(Method::GET, "/api/settings/install-origin/recovery", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{zero_inspect}");
    assert_eq!(zero_inspect["markerState"], "missing", "{zero_inspect}");
    assert_eq!(zero_inspect["canConfirm"], true, "{zero_inspect}");
    zero_fx.srv.take().expect("shutdown zero").shutdown().await;
    drop(zero_fx);

    let root = std::env::temp_dir().join(format!("af-4973-main-{}", uuid::Uuid::new_v4()));
    let (cli, invoke_log) = recovery_cli_script(&root);
    let mut fx =
        ProviderPolicyFx::start_in_root(&root, "4973-main", None, invoke_log.clone(), &cli).await;
    let project_path = fx.repo.display().to_string();
    let (st, proj_res) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({ "source": { "type": "local", "path": project_path } })),
        )
        .await;
    assert!(st.is_success(), "{st} {proj_res}");
    let (st, auto_res) = fx
        .req(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "enabled-auto",
                "enabled": true,
                "source": "custom",
                "trigger": { "type": "manual" },
                "action": { "type": "agent", "provider": "codex", "prompt": "hi" },
                "target": { "kind": "project", "projectId": proj_res["project"]["id"] },
                "guards": {}
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_res}");
    let (st, sess_ok) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "cwd": project_path
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_ok}");
    let session_id = sess_ok["session"]["id"].as_str().expect("sid").to_string();
    let (st, sess_notif_ok) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "cwd": project_path
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_notif_ok}");
    let notif_session_id = sess_notif_ok["session"]["id"]
        .as_str()
        .expect("notif sid")
        .to_string();
    let (st, sess_restart_ok) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "cwd": project_path
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_restart_ok}");
    let restart_session_id = sess_restart_ok["session"]["id"]
        .as_str()
        .expect("restart sid")
        .to_string();
    let restart_thread_id = sess_restart_ok["session"]["rootThreadId"]
        .as_str()
        .expect("restart thread")
        .to_string();

    fx.srv.take().expect("shutdown prep").shutdown().await;

    let settings_no_allowlist = json!({
        "version": 1,
        "locale": "en",
        "sessions": {
            "autoRetry": true,
            "limitResumeMode": "auto_resume"
        }
    });
    let settings_path = root.join("data/settings.json");
    let raw_before = serde_json::to_string_pretty(&settings_no_allowlist).expect("encode");
    fs::write(&settings_path, &raw_before).expect("write settings without allowlist");

    let db = DeskDb::open(
        &root.join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let past_iso = (chrono::Utc::now() - chrono::Duration::seconds(10)).to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE desk_flags SET value = 'corrupted_origin_value' WHERE key = ?1",
            [af_desk_db::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
        )?;
        conn.execute(
            "INSERT INTO session_limit_resumes
             (session_id, failed_turn_id, resume_at, reason, estop_epoch, provider, provenance, revision, single_exec_grant)
             VALUES (?1, 't-res', ?2, NULL, 0, 'codex', '', 'rev-res', 1)",
            [&session_id, &past_iso],
        )?;
        conn.execute(
            "INSERT INTO session_limit_notifications
             (session_id, failed_turn_id, notify_at, notified_at, reason, estop_epoch, provider, provenance, revision, single_notify_grant)
             VALUES (?1, 't-notif', ?2, NULL, NULL, 0, 'codex', '', 'rev-notif', 0)",
            [&notif_session_id, &past_iso],
        )?;
        conn.execute(
            "INSERT INTO turns
             (session_id, id, thread_id, status, started_at, completed_at, stop_reason)
             VALUES (?1, 't-cut', ?2, 'interrupted', ?3, ?3, 'server_restart')",
            [&restart_session_id, &restart_thread_id, &past_iso],
        )?;
        conn.execute(
            "INSERT INTO session_restart_continues
             (session_id, cut_turn_id, state, starts, provider, estop_epoch, created_at)
             VALUES (?1, 't-cut', 'pending', 0, 'codex', 0, ?2)",
            [&restart_session_id, &past_iso],
        )?;
        Ok(())
    })
    .expect("corrupt marker and seed pending rows");
    db.close().expect("close db");
    drop(db);

    let mut fx =
        ProviderPolicyFx::start_in_root(&root, "4973-unknown", None, invoke_log.clone(), &cli)
            .await;
    let deadline = Instant::now() + Duration::from_millis(800);
    loop {
        let state: String = fx
            .db()
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT state FROM session_restart_continues WHERE session_id = ?1",
                    [&restart_session_id],
                    |r| r.get(0),
                )?)
            })
            .expect("read restart state");
        if state != "pending" || !fx.invocation_lines().is_empty() || Instant::now() >= deadline {
            assert_eq!(
                state, "pending",
                "Unknown state must keep restart_continue pending"
            );
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        fs::read_to_string(&settings_path).expect("settings unchanged"),
        raw_before,
        "Unknown state must not overwrite settings.json"
    );
    assert!(
        fx.invocation_lines().is_empty(),
        "Unknown state must not auto-execute restart_continue or limit_resume"
    );

    let (st, unauth_get) = fx
        .req_with_token(
            Method::GET,
            "/api/settings/install-origin/recovery",
            None,
            "",
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{unauth_get}");
    let mobile_std = pair_mobile_token(&fx, "4973-mobile-std").await;
    let (st, ro_pair) = fx
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_pair}");
    let (st, ro_ex) = fx
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": ro_pair["code"],
                "env": ro_pair["environmentId"],
                "deviceId": "4973-mobile-ro",
                "deviceName": "RO Mobile",
                "platform": "ios"
            })),
            "",
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_ex}");
    let mobile_ro = ro_ex["sessionToken"]
        .as_str()
        .expect("ro token")
        .to_string();
    for tok in [&mobile_std, &mobile_ro] {
        let (st, g) = fx
            .req_with_token(
                Method::GET,
                "/api/settings/install-origin/recovery",
                None,
                tok,
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{g}");
        let (st, p) = fx
            .req_with_token(
                Method::POST,
                "/api/settings/install-origin/recovery",
                Some(json!({ "confirm": true })),
                tok,
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{p}");
    }

    let (st, turn_err) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            Some(json!({ "text": "try turn while unknown" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{turn_err}");
    assert_eq!(
        turn_err["error"]["code"], "install_origin_unknown",
        "{turn_err}"
    );

    let (st, inspect) = fx
        .req(Method::GET, "/api/settings/install-origin/recovery", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{inspect}");
    assert_eq!(inspect["origin"], "unknown", "{inspect}");
    assert_eq!(inspect["markerState"], "corrupt", "{inspect}");
    assert_eq!(inspect["counts"]["sessions"], 3, "{inspect}");
    assert_eq!(inspect["counts"]["pendingLimitResumes"], 1, "{inspect}");
    assert_eq!(
        inspect["counts"]["pendingLimitNotifications"], 1,
        "{inspect}"
    );
    assert_eq!(inspect["counts"]["pendingRestartContinues"], 1, "{inspect}");
    assert_eq!(inspect["counts"]["enabledAutomations"], 1, "{inspect}");
    let generation = inspect["settingsGeneration"].as_u64().expect("gen");

    let (st, bad_confirm) = fx
        .req(
            Method::POST,
            "/api/settings/install-origin/recovery",
            Some(json!({ "confirm": false })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_confirm}");

    let (st, bad_gen) = fx
        .req(
            Method::POST,
            "/api/settings/install-origin/recovery",
            Some(json!({ "confirm": true, "expectedGeneration": generation + 99 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bad_gen}");
    assert_eq!(
        bad_gen["error"]["code"], "settings_generation_conflict",
        "{bad_gen}"
    );

    let (st, report) = fx
        .req(
            Method::POST,
            "/api/settings/install-origin/recovery",
            Some(json!({ "confirm": true, "expectedGeneration": generation })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{report}");
    assert_eq!(report["origin"], "owner_confirmed", "{report}");
    assert_eq!(report["previousMarkerState"], "corrupt", "{report}");
    assert_eq!(report["savedLimitResumeMode"], "manual", "{report}");
    assert_eq!(report["seededAllowlist"], true, "{report}");
    assert_eq!(report["closedResumes"], 1, "{report}");
    assert_eq!(report["closedNotifications"], 1, "{report}");
    assert_eq!(report["closedRestartContinues"], 1, "{report}");
    assert_eq!(report["closedBotRestartContinues"], 0, "{report}");
    assert_eq!(
        report["settingsGeneration"].as_u64().expect("next gen"),
        generation + 1
    );

    let after_settings: Value =
        serde_json::from_slice(&fs::read(&settings_path).expect("read settings")).expect("parse");
    assert_eq!(after_settings["locale"], "en", "{after_settings}");
    assert_eq!(
        after_settings["sessions"]["limitResumeMode"], "manual",
        "{after_settings}"
    );
    assert!(
        after_settings["providers"]["allowlist"].is_array(),
        "{after_settings}"
    );
    let latest_settings_event: Value = fx
        .db()
        .with_conn(|conn| {
            let raw: String = conn.query_row(
                "SELECT payload FROM events WHERE type = 'settings.updated' ORDER BY seq DESC LIMIT 1",
                [],
                |row| row.get(0),
            )?;
            Ok(serde_json::from_str(&raw)?)
        })
        .expect("read latest settings.updated event");
    assert_eq!(
        latest_settings_event["settings"]["sessions"]["limitResumeMode"], "manual",
        "{latest_settings_event}"
    );
    assert!(
        latest_settings_event["settings"]["autonomy"].is_object()
            && latest_settings_event["settings"]["usage"].is_object()
            && latest_settings_event["settings"]["providers"]["disabled"].is_array(),
        "settings.updated event must project full defaulted settings: {latest_settings_event}"
    );

    let (st, second) = fx
        .req(
            Method::POST,
            "/api/settings/install-origin/recovery",
            Some(json!({ "confirm": true })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{second}");
    assert_eq!(
        second["error"]["code"], "install_origin_already_confirmed",
        "{second}"
    );

    let (res_reason, notif_reason, restart_state_after, restart_reason_after): (
        Option<String>,
        Option<String>,
        String,
        Option<String>,
    ) = fx
        .db()
        .with_conn(|conn| {
            let r = conn.query_row(
                "SELECT reason FROM session_limit_resumes WHERE session_id = ?1",
                [&session_id],
                |row| row.get(0),
            )?;
            let n = conn.query_row(
                "SELECT reason FROM session_limit_notifications WHERE session_id = ?1",
                [&notif_session_id],
                |row| row.get(0),
            )?;
            let (rs, rr) = conn.query_row(
                "SELECT state, reason FROM session_restart_continues WHERE session_id = ?1",
                [&restart_session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            Ok((r, n, rs, rr))
        })
        .expect("read closed reasons");
    assert_eq!(res_reason.as_deref(), Some("setting_off"));
    assert_eq!(notif_reason.as_deref(), Some("setting_off"));
    assert_eq!(restart_state_after, "closed");
    assert_eq!(restart_reason_after.as_deref(), Some("setting_off"));
    assert!(
        fx.invocation_lines().is_empty(),
        "recovery must close pending restart_continue without spawning provider"
    );

    let (st, create_after) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "cwd": project_path,
                "text": "after recovery"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{create_after}");
    fx.srv.take().expect("shutdown recovered").shutdown().await;

    let mut fx_restarted =
        ProviderPolicyFx::start_in_root(&root, "4973-restarted", None, invoke_log, &cli).await;
    assert_eq!(
        fx_restarted
            .db()
            .read_limit_resume_install_origin()
            .expect("origin after restart"),
        af_desk_db::settings::LimitResumeInstallOrigin::OwnerConfirmed
    );
    fx_restarted
        .srv
        .take()
        .expect("shutdown restarted")
        .shutdown()
        .await;
    drop(fx_restarted);

    let empty_root = std::env::temp_dir().join(format!("af-4973-empty-{}", uuid::Uuid::new_v4()));
    let (empty_cli, empty_log) = recovery_cli_script(&empty_root);
    fs::create_dir_all(empty_root.join("data")).expect("mkdir empty data");
    let empty_db = DeskDb::open(
        &empty_root.join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open empty db");
    empty_db
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [af_desk_db::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
            )?;
            Ok(())
        })
        .expect("clear empty marker");
    empty_db.close().expect("close empty db");
    drop(empty_db);
    fs::write(
        empty_root.join("data/settings.json"),
        serde_json::to_string_pretty(&json!({
            "version": 1,
            "providers": { "allowlist": [] },
            "sessions": { "limitResumeMode": "notify" }
        }))
        .expect("encode empty"),
    )
    .expect("write empty allowlist");
    let mut empty_fx =
        ProviderPolicyFx::start_in_root(&empty_root, "4973-empty", None, empty_log, &empty_cli)
            .await;
    assert_eq!(
        empty_fx
            .db()
            .read_limit_resume_install_origin()
            .expect("empty origin"),
        af_desk_db::settings::LimitResumeInstallOrigin::Unknown
    );
    let (st, empty_eval) = empty_fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({ "provider": "codex", "surface": "session" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{empty_eval}");
    assert_eq!(
        empty_eval["code"], "model_not_allowed",
        "explicit empty [] must not be overwritten with install_origin_unknown: {empty_eval}"
    );
    let (st, empty_rep) = empty_fx
        .req(
            Method::POST,
            "/api/settings/install-origin/recovery",
            Some(json!({ "confirm": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{empty_rep}");
    assert_eq!(empty_rep["seededAllowlist"], false, "{empty_rep}");
    assert_eq!(empty_rep["savedLimitResumeMode"], "notify", "{empty_rep}");
    let empty_after: Value = serde_json::from_slice(
        &fs::read(empty_root.join("data/settings.json")).expect("read empty after"),
    )
    .expect("parse empty after");
    assert_eq!(empty_after["providers"]["allowlist"], json!([]));
    assert_eq!(empty_after["sessions"]["limitResumeMode"], "notify");
    empty_fx
        .srv
        .take()
        .expect("shutdown empty")
        .shutdown()
        .await;
    drop(empty_fx);

    let corrupt_root =
        std::env::temp_dir().join(format!("af-4973-corrupt-{}", uuid::Uuid::new_v4()));
    let (corrupt_cli, corrupt_log) = recovery_cli_script(&corrupt_root);
    fs::create_dir_all(corrupt_root.join("data")).expect("mkdir corrupt data");
    let corrupt_db = DeskDb::open(
        &corrupt_root.join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open corrupt db");
    corrupt_db
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [af_desk_db::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
            )?;
            Ok(())
        })
        .expect("clear corrupt marker");
    corrupt_db.close().expect("close corrupt db");
    drop(corrupt_db);
    let bad_settings = "{not-valid-json";
    fs::write(corrupt_root.join("data/settings.json"), bad_settings).expect("write bad json");
    let mut corrupt_fx = ProviderPolicyFx::start_in_root(
        &corrupt_root,
        "4973-corrupt",
        None,
        corrupt_log,
        &corrupt_cli,
    )
    .await;
    assert_eq!(
        corrupt_fx
            .db()
            .read_limit_resume_install_origin()
            .expect("corrupt origin"),
        af_desk_db::settings::LimitResumeInstallOrigin::Unknown
    );
    let (st, bad_eval) = corrupt_fx
        .req(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({ "provider": "codex", "surface": "session" })),
        )
        .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{bad_eval}");
    assert_eq!(bad_eval["error"]["code"], "database_error", "{bad_eval}");
    let (st, bad_rec) = corrupt_fx
        .req(
            Method::POST,
            "/api/settings/install-origin/recovery",
            Some(json!({ "confirm": true })),
        )
        .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{bad_rec}");
    assert_eq!(bad_rec["error"]["code"], "database_error", "{bad_rec}");
    assert_eq!(
        fs::read_to_string(corrupt_root.join("data/settings.json")).expect("read bad"),
        bad_settings
    );
    assert_eq!(
        corrupt_fx
            .db()
            .read_limit_resume_install_origin()
            .expect("origin stays unknown"),
        af_desk_db::settings::LimitResumeInstallOrigin::Unknown
    );
    let schema_bad = r#"{"version":1,"providers":{"allowlist":"corrupt"}}"#;
    fs::write(corrupt_root.join("data/settings.json"), schema_bad).expect("write schema bad");
    let (st, schema_rec) = corrupt_fx
        .req(
            Method::POST,
            "/api/settings/install-origin/recovery",
            Some(json!({ "confirm": true })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{schema_rec}");
    assert_eq!(
        schema_rec["error"]["code"], "invalid_settings_patch",
        "{schema_rec}"
    );
    assert_eq!(
        fs::read_to_string(corrupt_root.join("data/settings.json")).expect("read schema bad"),
        schema_bad
    );
    corrupt_fx
        .srv
        .take()
        .expect("shutdown corrupt")
        .shutdown()
        .await;
    drop(corrupt_fx);
}
