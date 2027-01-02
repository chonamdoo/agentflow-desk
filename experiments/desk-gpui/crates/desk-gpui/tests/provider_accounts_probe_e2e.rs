#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_gpui::remote_login_modal::{
    HostAccounts, LoginAccount, LoginFlow, LoginRun, LoginRunSpec, LoginUpdate, LoginView,
    StartReadiness, login_account_for, login_session_available, start_readiness,
};
use desk_protocol::{
    AccountAuthState, CreateProviderAccountRequest, DeskClient, DeskConfig, DeskError,
    ProviderAccountAuthMode, StartSideChatRequest, UpdateProviderAccountRequest,
};
use serde_json::{Value, json};

const TOKEN: &str = "g30-g61-gpui-e2e-token-0123456789abcdef";

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir bin");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn resolve_server_binary() -> PathBuf {
    if let Some(bin) = std::env::var_os("AFDESK_SERVER_BIN")
        .or_else(|| std::env::var_os("AF_DESK_SERVER_BIN"))
        .filter(|v| !v.is_empty())
    {
        return PathBuf::from(bin);
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(target_dir).join("debug/af-desk-server");
        if candidate.is_file() {
            return candidate;
        }
    }
    let fallback = manifest_dir.join("../../../../server-rs/target/debug/af-desk-server");
    if fallback.is_file() {
        return fallback;
    }
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(manifest_dir.join("../../../../server-rs/Cargo.toml"))
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    target_dir.join("debug/af-desk-server")
}

fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    bin_dir: &Path,
    fake_home: &Path,
) -> (String, ChildGuard) {
    let bin = resolve_server_binary();
    let lock_dir = root.join("lock");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    let child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock utf8"),
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations utf8"),
        ])
        .env("AFDESK_TOKEN", TOKEN)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", bin_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("HOME", fake_home)
        .env("PATH", bin_dir)
        .env_remove("AGY_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let mut guard = ChildGuard(Some(child));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready");
    assert!(n > 0, "server exited before ready");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let url = ready["url"].as_str().expect("url").to_string();
    (url, guard)
}

#[tokio::test]
async fn desk_client_probe_round_trips_missing_needs_login_and_ready() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g30-g61-gpui-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let fake_home = root.join("home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    let _guard = TempDirGuard(root.clone());

    let (base_url, mut server) = spawn_isolated_server(&root, &data_dir, &bin_dir, &fake_home);
    let client =
        DeskClient::new(DeskConfig::new(&base_url, TOKEN).expect("config")).expect("client");

    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("bind closed");
    let closed_port = closed.local_addr().expect("addr").port();
    drop(closed);

    let claude = client
        .create_provider_account(&CreateProviderAccountRequest {
            provider_kind: "claude".to_string(),
            label: Some("Claude Probe E2E".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: Some("isolated_dir".to_string()),
            api_key: None,
            endpoint_url: None,
            default_model: None,
            default_effort: None,
        })
        .await
        .expect("create claude");
    let ollama = client
        .create_provider_account(&CreateProviderAccountRequest {
            provider_kind: "ollama".to_string(),
            label: Some("Ollama Closed E2E".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::LocalNone,
            profile_isolation: None,
            api_key: None,
            endpoint_url: Some(format!("http://127.0.0.1:{closed_port}")),
            default_model: None,
            default_effort: None,
        })
        .await
        .expect("create ollama");

    let missing_res = client
        .probe_provider_account_manual(&claude.account.id)
        .await
        .expect("probe missing claude");
    assert_eq!(
        missing_res.status.auth_state,
        AccountAuthState::NotConnected
    );
    assert!(missing_res.status.error_message.is_some());

    let ollama_res = client
        .probe_provider_account_manual(&ollama.account.id)
        .await
        .expect("probe closed ollama");
    assert_eq!(ollama_res.status.auth_state, AccountAuthState::Error);
    assert!(ollama_res.status.error_message.is_some());

    write_executable(
        &bin_dir.join("claude"),
        r#"#!/bin/sh
set -eu
[ "$1" = "auth" ] && [ "$2" = "status" ]
if [ -f "$CLAUDE_CONFIG_DIR/authenticated" ]; then
  echo '{"loggedIn":true,"email":"gpui@example.com"}'
  exit 0
fi
echo '{"loggedIn":false}'
exit 1
"#,
    );

    let needs_res = client
        .probe_provider_account_manual(&claude.account.id)
        .await
        .expect("probe unauth claude");
    assert_eq!(needs_res.status.auth_state, AccountAuthState::NeedsLogin);

    let list_needs = client.list_provider_accounts().await.expect("list needs");
    let listed_needs = list_needs
        .accounts
        .iter()
        .find(|a| a.account.id == claude.account.id)
        .expect("claude listed");
    assert_eq!(listed_needs.status.auth_state, AccountAuthState::NeedsLogin);

    fs::write(
        data_dir
            .join("profiles")
            .join(&claude.account.id)
            .join("authenticated"),
        "1",
    )
    .expect("mark authenticated");
    let ready_res = client
        .probe_provider_account_manual(&claude.account.id)
        .await
        .expect("probe ready claude");
    assert_eq!(ready_res.status.auth_state, AccountAuthState::Ready);
    assert_eq!(
        ready_res.status.account_email.as_deref(),
        Some("gpui@example.com")
    );
    assert!(ready_res.status.error_message.is_none());

    server.shutdown();
}

#[tokio::test]
async fn subscriptions_are_listed_with_provider_mode_and_label_before_account_management() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-862-gpui-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let fake_home = root.join("home");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    let _guard = TempDirGuard(root.clone());

    let (base_url, mut server) = spawn_isolated_server(&root, &data_dir, &bin_dir, &fake_home);
    let client =
        DeskClient::new(DeskConfig::new(&base_url, TOKEN).expect("config")).expect("client");

    let initial = client
        .get_usage_limits()
        .await
        .expect("initial usage")
        .summary
        .expect("initial subscription summary");
    assert!(initial.entries.is_empty());
    let mut ids = Vec::new();
    for provider in ["claude", "codex", "agy"] {
        let created = client
            .create_provider_account(&CreateProviderAccountRequest {
                provider_kind: provider.to_string(),
                label: Some(format!("Studio {provider}")),
                display_alias: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: Some("isolated_dir".to_string()),
                api_key: None,
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            })
            .await
            .expect("create subscription");
        ids.push((created.account.id, provider));
    }
    let snapshot = client
        .list_provider_accounts()
        .await
        .expect("list accounts");
    let usage = client
        .get_usage_limits()
        .await
        .expect("read usage")
        .summary
        .expect("subscription summary");
    for (id, provider) in ids {
        let row = snapshot
            .accounts
            .iter()
            .find(|a| a.account.id == id)
            .expect("subscription visible");
        assert_eq!(row.account.provider_kind, provider);
        assert_eq!(
            row.account.auth_mode,
            ProviderAccountAuthMode::SubscriptionCli
        );
        assert_eq!(row.account.label, format!("Studio {provider}"));
        let reading = usage
            .entries
            .iter()
            .find(|entry| entry.provider == provider && entry.account_id == id)
            .expect("account usage visible");
        assert_eq!(reading.state, "unknown");
        assert_eq!(reading.remaining_percent, None);
    }
    for enabled in [false, true] {
        client
            .set_provider_enabled("claude", enabled)
            .await
            .expect("switch provider");
        let state = client
            .get_snapshot()
            .await
            .expect("read saved provider state");
        let disabled = state.settings["providers"]["disabled"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(disabled.iter().any(|id| id == "claude"), !enabled);
        assert!(!disabled.iter().any(|id| id == "codex" || id == "agy"));
        let refreshed = client
            .get_usage_limits()
            .await
            .expect("refresh after provider switch")
            .summary
            .expect("updated subscription summary");
        assert_eq!(refreshed.entries.len(), if enabled { 3 } else { 2 });
        assert_eq!(
            refreshed.entries.iter().any(|row| row.provider == "claude"),
            enabled
        );
        assert!(
            refreshed
                .entries
                .iter()
                .all(|row| row.remaining_percent.is_none())
        );
    }
    server.shutdown();
}

fn raw_post_json(base_url: &str, path: &str, body: &Value) -> (u16, String) {
    let host_port = base_url
        .strip_prefix("http://")
        .expect("http local base url");
    let mut stream = TcpStream::connect(host_port).expect("connect local server");
    let payload = serde_json::to_string(body).expect("serialize request body");
    let req = format!(
        "POST {path} HTTP/1.1\r\nhost: {host_port}\r\nauthorization: Bearer {TOKEN}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(req.as_bytes()).expect("write request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read response");
    let (head, resp_body) = raw.split_once("\r\n\r\n").expect("http response framing");
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .expect("http status code");
    (status, resp_body.to_string())
}

fn write_skill(base: &Path, rel_dir: &str, name: &str) {
    let dir = base.join(rel_dir).join(name);
    fs::create_dir_all(&dir).expect("mkdir skill");
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Test skill {name}\n---\n\nBody.\n"),
    )
    .expect("write skill");
}

#[tokio::test]
async fn real_server_slash_commands_provider_override_and_multi_account_lifecycle() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-mac-parity-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let fake_home = root.join("home");
    let proj_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    fs::create_dir_all(&proj_dir).expect("mkdir repo");
    let _guard = TempDirGuard(root.clone());

    write_skill(&proj_dir, ".claude/skills", "proj-claude-only");
    write_skill(&proj_dir, ".agents/skills", "proj-agents-only");

    let (base_url, mut server) = spawn_isolated_server(&root, &data_dir, &bin_dir, &fake_home);
    let client =
        DeskClient::new(DeskConfig::new(&base_url, TOKEN).expect("config")).expect("client");

    let (proj_status, proj_body) = raw_post_json(
        &base_url,
        "/api/projects",
        &json!({
            "name": "MacParityProj",
            "path": proj_dir.to_str().expect("proj utf8"),
        }),
    );
    assert!(
        (200..300).contains(&proj_status),
        "create project failed: {proj_status} {proj_body}"
    );
    let proj_json: Value = serde_json::from_str(&proj_body).expect("project json");
    let project_id = proj_json["project"]["id"]
        .as_str()
        .or_else(|| proj_json["id"].as_str())
        .expect("project id")
        .to_string();

    let before = client
        .list_project_slash_commands(&project_id, None)
        .await
        .expect("commands before approval");
    assert!(
        before
            .iter()
            .all(|entry| !matches!(entry.name.as_str(), "proj-claude-only" | "proj-agents-only"))
    );
    let trust = client
        .get_agent_config_skills(Some(&project_id))
        .await
        .expect("skills")
        .project_trust
        .expect("project trust");
    let approvals: Vec<_> = trust
        .candidates
        .iter()
        .map(|candidate| candidate.approval.clone())
        .collect();
    assert_eq!(approvals.len(), 2);
    client
        .patch_project_approved_skills(&project_id, &approvals, trust.version.expect("version"))
        .await
        .expect("approve skills");
    let proj_claude_cmds = client
        .list_project_slash_commands(&project_id, Some("claude"))
        .await
        .expect("project claude commands");
    let proj_claude_names: Vec<&str> = proj_claude_cmds.iter().map(|c| c.name.as_str()).collect();
    assert!(proj_claude_names.contains(&"proj-claude-only"));
    assert!(proj_claude_names.contains(&"proj-agents-only"));

    let proj_codex_cmds = client
        .list_project_slash_commands(&project_id, Some("codex"))
        .await
        .expect("project codex commands");
    let proj_codex_names: Vec<&str> = proj_codex_cmds.iter().map(|c| c.name.as_str()).collect();
    assert!(proj_codex_names.contains(&"proj-agents-only"));
    assert!(proj_codex_names.contains(&"proj-claude-only"));

    let (sess_status, sess_body) = raw_post_json(
        &base_url,
        "/api/sessions",
        &json!({
            "projectId": project_id,
            "provider": "claude",
        }),
    );
    assert!(
        (200..300).contains(&sess_status),
        "create session failed: {sess_status} {sess_body}"
    );
    let sess_json: Value = serde_json::from_str(&sess_body).expect("session json");
    let session_id = sess_json["id"]
        .as_str()
        .or_else(|| sess_json["sessionId"].as_str())
        .or_else(|| sess_json["session"]["id"].as_str())
        .expect("session id")
        .to_string();

    let sess_default_cmds = client
        .list_session_slash_commands(&session_id, None)
        .await
        .expect("session default commands");
    let sess_default_names: Vec<&str> = sess_default_cmds.iter().map(|c| c.name.as_str()).collect();
    assert!(sess_default_names.contains(&"proj-claude-only"));
    assert!(sess_default_names.contains(&"proj-agents-only"));

    let sess_override_cmds = client
        .list_session_slash_commands(&session_id, Some("codex"))
        .await
        .expect("session codex override commands");
    let sess_override_names: Vec<&str> =
        sess_override_cmds.iter().map(|c| c.name.as_str()).collect();
    assert!(sess_override_names.contains(&"proj-agents-only"));
    assert!(sess_override_names.contains(&"proj-claude-only"));

    let bad_provider = client
        .list_session_slash_commands(&session_id, Some("unsupported-provider-x"))
        .await;
    match bad_provider {
        Err(DeskError::HttpStatus {
            status: 400,
            message,
        }) => {
            let err_json: Value =
                serde_json::from_str(&message).expect("400 error body must be valid JSON");
            assert_eq!(
                err_json["error"]["code"].as_str(),
                Some("invalid_request"),
                "expected error.code=invalid_request in 400 body: {message}"
            );
        }
        other => panic!("expected 400 invalid_request, got {other:?}"),
    }

    let bad_turn = client
        .start_side_chat(
            &session_id,
            &StartSideChatRequest {
                question: Some("check turn boundary".to_string()),
                turn_id: Some("turn-does-not-exist".to_string()),
            },
        )
        .await;
    match bad_turn {
        Err(DeskError::HttpStatus {
            status: 404,
            message,
        }) => {
            let err_json: Value =
                serde_json::from_str(&message).expect("404 error body must be valid JSON");
            assert_eq!(
                err_json["error"]["code"].as_str(),
                Some("turn_not_found"),
                "expected error.code=turn_not_found in 404 body: {message}"
            );
        }
        other => panic!("expected 404 turn_not_found, got {other:?}"),
    }

    let work = client
        .create_provider_account(&CreateProviderAccountRequest {
            provider_kind: "claude".to_string(),
            label: Some("Work Claude".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: Some("isolated_dir".to_string()),
            api_key: None,
            endpoint_url: None,
            default_model: None,
            default_effort: None,
        })
        .await
        .expect("create work claude");
    let personal = client
        .create_provider_account(&CreateProviderAccountRequest {
            provider_kind: "claude".to_string(),
            label: Some("Personal Claude".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: Some("isolated_dir".to_string()),
            api_key: None,
            endpoint_url: None,
            default_model: None,
            default_effort: None,
        })
        .await
        .expect("create personal claude");
    let codex = client
        .create_provider_account(&CreateProviderAccountRequest {
            provider_kind: "codex".to_string(),
            label: Some("Work Codex".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: Some("isolated_dir".to_string()),
            api_key: None,
            endpoint_url: None,
            default_model: None,
            default_effort: None,
        })
        .await
        .expect("create work codex");

    let listed = client
        .list_provider_accounts()
        .await
        .expect("list multi accounts");
    let listed_ids: Vec<&str> = listed
        .accounts
        .iter()
        .map(|a| a.account.id.as_str())
        .collect();
    assert!(listed_ids.contains(&work.account.id.as_str()));
    assert!(listed_ids.contains(&personal.account.id.as_str()));
    assert!(listed_ids.contains(&codex.account.id.as_str()));

    let reordered = client
        .reorder_provider_accounts(&[
            personal.account.id.clone(),
            work.account.id.clone(),
            codex.account.id.clone(),
        ])
        .await
        .expect("reorder accounts");
    let reordered_ids: Vec<&str> = reordered.iter().map(|a| a.account.id.as_str()).collect();
    let personal_pos = reordered_ids
        .iter()
        .position(|id| *id == personal.account.id)
        .expect("personal present");
    let work_pos = reordered_ids
        .iter()
        .position(|id| *id == work.account.id)
        .expect("work present");
    assert!(personal_pos < work_pos);

    let after_reorder = client
        .list_provider_accounts()
        .await
        .expect("list after reorder");
    let mut ready_accounts = after_reorder.accounts.clone();
    for entry in &mut ready_accounts {
        entry.status.auth_state = AccountAuthState::Ready;
    }
    let mut view_state = desk_gpui::provider_accounts_view::ProviderAccountsViewState {
        accounts: ready_accounts,
        ..Default::default()
    };
    assert_eq!(
        view_state
            .active_account_ids_by_provider()
            .get("claude")
            .map(String::as_str),
        Some(personal.account.id.as_str())
    );
    view_state.accounts.reverse();
    assert_eq!(
        view_state
            .active_account_ids_by_provider()
            .get("claude")
            .map(String::as_str),
        Some(personal.account.id.as_str())
    );

    let patched_disabled = client
        .update_provider_account(
            &personal.account.id,
            &UpdateProviderAccountRequest {
                label: None,
                display_alias: Some(Some("주계정".to_string())),
                enabled: Some(false),
                api_key: None,
                default_model: None,
                default_effort: None,
                endpoint_url: None,
            },
        )
        .await
        .expect("patch disable personal");
    assert!(!patched_disabled.account.enabled);
    assert_eq!(
        patched_disabled.account.display_alias.as_deref(),
        Some("주계정")
    );

    let patched_enabled = client
        .update_provider_account(
            &personal.account.id,
            &UpdateProviderAccountRequest {
                label: None,
                display_alias: None,
                enabled: Some(true),
                api_key: None,
                default_model: None,
                default_effort: None,
                endpoint_url: None,
            },
        )
        .await
        .expect("patch re-enable personal");
    assert!(patched_enabled.account.enabled);

    let mut default_map = BTreeMap::new();
    default_map.insert("claude".to_string(), Some(personal.account.id.clone()));
    let saved_defaults = client
        .set_project_default_accounts(&project_id, &default_map)
        .await
        .expect("set project default accounts");
    assert_eq!(
        saved_defaults["defaultAccounts"]["claude"].as_str(),
        Some(personal.account.id.as_str())
    );
    let snap = client.get_snapshot().await.expect("snapshot");
    let snap_proj = snap
        .projects
        .iter()
        .find(|p| p.id == project_id)
        .expect("project in snapshot");
    assert_eq!(
        snap_proj.default_accounts.get("claude").map(String::as_str),
        Some(personal.account.id.as_str())
    );

    let (auto_status, auto_body) = raw_post_json(
        &base_url,
        &format!("/api/sessions/{session_id}/switch-account"),
        &json!({
            "accountId": work.account.id,
            "autoSwitchOnLimit": true,
        }),
    );
    assert_eq!(auto_status, 409, "autoSwitchOnLimit must be rejected");
    assert!(
        auto_body.contains("account_auto_switch_forbidden"),
        "unexpected switch-account error body: {auto_body}"
    );

    server.shutdown();
}

fn write_login_cli(bin_dir: &Path, callback_port: u16, received: &Path) {
    write_executable(
        &bin_dir.join("claude"),
        &format!(
            r#"#!/bin/sh
profile="${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}"
case "$*" in
  *"auth login"*)
    echo 'https://claude.ai/oauth/authorize?client_id=test&state=flow-state&redirect_uri=http%3A%2F%2F127.0.0.1%3A{callback_port}%2Fauth%2Fcallback'
    tries=0
    while [ "$tries" -lt 200 ]; do
      if [ -f "{received}" ]; then
        /bin/mkdir -p "$profile"
        echo 1 > "$profile/authenticated"
        exit 0
      fi
      /bin/sleep 0.1
      tries=$((tries + 1))
    done
    exit 1
    ;;
  *"auth status"*)
    if [ -f "$profile/authenticated" ]; then
      echo '{{"loggedIn":true,"email":"flow@example.com"}}'
      exit 0
    fi
    echo '{{"loggedIn":false}}'
    exit 1
    ;;
  *)
    exit 0
    ;;
esac
"#,
            received = received.display()
        ),
    );
}

async fn next_view(
    flow: &mut LoginFlow,
    updates: &async_channel::Receiver<LoginUpdate>,
    wanted: LoginView,
) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while flow.view() != wanted {
            flow.apply(updates.recv().await.expect("login update"));
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {wanted:?}, stayed at {:?}", flow.view()));
}

async fn composer_readiness(client: &DeskClient) -> StartReadiness {
    let list = client.list_provider_accounts().await.expect("accounts");
    let setup = client.get_setup_status(true).await.expect("setup");
    start_readiness(
        &HostAccounts {
            accounts: &list.accounts,
            capabilities: &list.account_capabilities_by_provider,
            checks: Some(&setup.checks),
            live_without_login: false,
        },
        str::to_string,
    )
}

fn serve_one_callback(port: u16, received: PathBuf) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(20);
        let receiver = loop {
            match std::net::TcpListener::bind(("127.0.0.1", port)) {
                Ok(receiver) => break receiver,
                Err(err) => assert!(
                    Instant::now() < deadline,
                    "callback port stayed busy: {err}"
                ),
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let (mut stream, _) = receiver.accept().expect("relayed callback");
        let mut request = [0_u8; 4096];
        let read = stream.read(&mut request).expect("read callback");
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .expect("answer callback");
        fs::write(received, "1").expect("mark callback");
        String::from_utf8_lossy(&request[..read])
            .lines()
            .next()
            .unwrap_or_default()
            .to_string()
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_login_unlocks_a_new_conversation_without_pasting() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-remote-login-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let fake_home = root.join("home");
    for dir in [&data_dir, &bin_dir, &fake_home] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    let _guard = TempDirGuard(root.clone());
    let busy = std::net::TcpListener::bind("127.0.0.1:0").expect("callback port");
    let port = busy.local_addr().expect("addr").port();
    let received = root.join("received");
    write_login_cli(&bin_dir, port, &received);

    let (base_url, mut server) = spawn_isolated_server(&root, &data_dir, &bin_dir, &fake_home);
    let client =
        DeskClient::new(DeskConfig::new(&base_url, TOKEN).expect("config")).expect("client");
    let list = client.list_provider_accounts().await.expect("accounts");
    assert!(login_session_available(list.login_session_supported, true));
    assert_eq!(composer_readiness(&client).await, StartReadiness::Missing);

    let capabilities = list.account_capabilities_by_provider["claude"];
    assert!(capabilities.official_login);
    let mut account = login_account_for("claude", capabilities, &list.accounts, str::to_string);
    if let LoginAccount::Create(request) = &mut account {
        request.label = Some("업무".to_string());
        request.display_alias = request.label.clone();
    }
    let begin = |account: LoginAccount| {
        let (tx, rx) = async_channel::unbounded();
        let spec = LoginRunSpec {
            first_login: Default::default(),
            client: client.clone(),
            account,
            is_remote: true,
            previous: None,
        };
        (
            LoginRun::start(&tokio::runtime::Handle::current(), spec, tx),
            rx,
        )
    };

    let (run, updates) = begin(account);
    let mut flow = LoginFlow::default();
    next_view(&mut flow, &updates, LoginView::Authorize).await;
    assert!(flow.paste_open());
    run.stop().expect("login task").await.expect("stopped");
    drop(busy);

    let accounts = client.list_provider_accounts().await.expect("accounts");
    let account = login_account_for("claude", capabilities, &accounts.accounts, str::to_string);
    let LoginAccount::Existing(account_id) = &account else {
        panic!("the first attempt must leave one account to reuse");
    };
    let (abandoned, updates) = begin(account.clone());
    let attempt_id = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let LoginUpdate::Session(session) = updates.recv().await.expect("login update") {
                break session.attempt_id;
            }
        }
    })
    .await
    .expect("login attempt");
    drop(updates);
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let state = client
                .get_provider_login_session_status(account_id, &attempt_id)
                .await
                .expect("attempt status")
                .state;
            if state == desk_protocol::ProviderLoginAttemptState::Cancelled {
                break;
            }
            assert!(!state.is_terminal(), "attempt ended as {state:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("a login nobody watches must be cancelled on the server");
    drop(abandoned);
    assert_eq!(composer_readiness(&client).await, StartReadiness::Missing);
    let (run, updates) = begin(account);
    let mut flow = LoginFlow::default();
    next_view(&mut flow, &updates, LoginView::Authorize).await;
    assert!(!flow.paste_open());
    let relayed = serve_one_callback(port, received);
    let answer = tokio::task::spawn_blocking(move || {
        let mut browser = TcpStream::connect(("127.0.0.1", port)).expect("browser callback");
        write!(
            browser,
            "GET /auth/callback?code=flow-code&state=flow-state HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )
        .expect("send callback");
        let mut answer = String::new();
        browser.read_to_string(&mut answer).expect("callback page");
        answer
    })
    .await
    .expect("browser");
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    next_view(&mut flow, &updates, LoginView::Connected).await;
    let request = tokio::task::spawn_blocking(|| relayed.join())
        .await
        .expect("join")
        .expect("receiver");
    assert!(request.starts_with("GET /auth/callback?code=flow-code&state=flow-state "));
    assert_eq!(composer_readiness(&client).await, StartReadiness::Ready);
    drop(run);
    std::net::TcpListener::bind(("127.0.0.1", port)).expect("no listener left behind");

    server.shutdown();
}
