#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    AccountAuthState, CreateProviderAccountRequest, DeskClient, DeskConfig, ProviderAccountAuthMode,
};
use serde_json::Value;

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
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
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
