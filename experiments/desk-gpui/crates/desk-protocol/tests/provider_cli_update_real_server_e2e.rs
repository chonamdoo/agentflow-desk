use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use desk_protocol::{
    DeskClient, DeskConfig, ProviderCliUpdateOutcome, ProviderCliUpdateState,
    format_provider_cli_update_error,
};
use serde_json::json;

#[path = "support/secret_requests_real_server.rs"]
mod secret_requests_real_server;

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "af-provider-cli-e2e-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create tempdir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pick_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind free port");
    listener.local_addr().expect("local addr").port()
}

fn find_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest_dir.ancestors() {
        if ancestor.join("server-rs/Cargo.toml").is_file() {
            return ancestor.to_path_buf();
        }
    }
    panic!(
        "could not locate repository root from {}",
        manifest_dir.display()
    );
}

fn resolve_server_and_migrations() -> (PathBuf, PathBuf) {
    static SERVER_BIN: OnceLock<PathBuf> = OnceLock::new();
    let repo_root = find_repo_root();
    let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");
    assert!(migrations_dir.is_dir(), "missing migrations dir");

    let server_bin = SERVER_BIN
        .get_or_init(|| {
            for key in ["AF_DESK_SERVER_BIN", "AFDESK_SERVER_BIN"] {
                if let Ok(raw) = std::env::var(key) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() {
                        let p = PathBuf::from(trimmed);
                        let abs = if p.is_absolute() {
                            p
                        } else {
                            repo_root.join(p)
                        };
                        assert!(abs.is_file(), "{key} does not exist: {}", abs.display());
                        return abs;
                    }
                }
            }

            let target_dir = std::env::var("CARGO_TARGET_DIR")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(|v| {
                    let p = PathBuf::from(v);
                    if p.is_absolute() {
                        p
                    } else {
                        repo_root.join(p)
                    }
                })
                .unwrap_or_else(|| repo_root.join("server-rs/target"));

            let manifest = repo_root.join("server-rs/Cargo.toml");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
            let status = Command::new(cargo)
                .current_dir(&repo_root)
                .args([
                    "build",
                    "--locked",
                    "--quiet",
                    "--manifest-path",
                    &manifest.display().to_string(),
                    "--target-dir",
                    &target_dir.display().to_string(),
                    "-p",
                    "af-desk-server",
                    "--bin",
                    "af-desk-server",
                ])
                .status()
                .expect("build af-desk-server binary");
            assert!(status.success(), "cargo build af-desk-server failed");
            let bin = target_dir.join("debug").join("af-desk-server");
            assert!(
                bin.is_file(),
                "built af-desk-server missing at {}",
                bin.display()
            );
            bin
        })
        .clone();

    (server_bin, migrations_dir)
}

fn write_fake_claude(bin_dir: &Path, ver_file: &Path) {
    fs::create_dir_all(bin_dir).expect("create fake bin dir");
    fs::write(ver_file, "1.0.0\n").expect("write initial version");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  read -r ver < \"{}\"\n  printf '%s (Claude Code)\\n' \"$ver\"\n  exit 0\nfi\nif [ \"$1\" = \"update\" ]; then\n  printf '2.0.0\\n' > \"{}\"\n  printf 'Updated to 2.0.0\\n'\n  exit 0\nfi\nexit 0\n",
        ver_file.display(),
        ver_file.display(),
    );
    let claude_path = bin_dir.join("claude");
    fs::write(&claude_path, script).expect("write fake claude");
    let mut perms = fs::metadata(&claude_path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&claude_path, perms).expect("chmod +x");
}

fn write_fake_af_exit_78(bin_dir: &Path, data_dir: &Path) {
    let af_path = bin_dir.join("af");
    let script = r#"#!/bin/sh
state_root="${XDG_STATE_HOME:?}/agent-flow"
case "$1" in
  state-root)
    printf '{"resolved":"%s","source":"xdg"}\n' "$state_root"
    ;;
  install)
    [ "$AGENT_FLOW_STATE_ROOT" = "$state_root" ] || exit 2
    [ "$2" = "--root" ] && [ -d "$3" ] || exit 2
    printf 'kit_upgrade_blocked: active run\n' >&2
    exit 78
    ;;
esac
"#;
    fs::write(&af_path, script).expect("write fake af");
    let mut perms = fs::metadata(&af_path).expect("af meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&af_path, perms).expect("chmod fake af");

    let lock = json!({
        "schema": 1,
        "af": {
            "path": af_path.display().to_string()
        }
    });
    fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_string(&lock).expect("serialize tools.lock.json"),
    )
    .expect("write tools.lock.json");
}

#[tokio::test]
async fn real_server_provider_cli_update_polls_to_idle_and_reinstall_surfaces_exit_78() {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let tmp = TempDirGuard::new();
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    let fake_bin = tmp.path().join("fake-bin");
    let ver_file = tmp.path().join("claude-version.txt");
    fs::create_dir_all(&data_dir).expect("create data_dir");
    fs::create_dir_all(&home_dir).expect("create home_dir");
    write_fake_claude(&fake_bin, &ver_file);

    let port = pick_free_port();
    let token = "test-provider-cli-update-token-123456";
    let token_file = tmp.path().join("token");
    fs::write(&token_file, token).expect("write token file");
    let mut tok_perms = fs::metadata(&token_file).expect("tok meta").permissions();
    tok_perms.set_mode(0o600);
    fs::set_permissions(&token_file, tok_perms).expect("chmod 0600");
    let lock_home = tmp.path().join("lock");
    fs::create_dir_all(&lock_home).expect("create lock_home");
    let path_env = format!("{}:/usr/bin:/bin", fake_bin.display());

    let child = Command::new(&server_bin)
        .args(["--host", "127.0.0.1", "--version", "0.1.0-cli-e2e"])
        .arg("--port")
        .arg(port.to_string())
        .arg("--token-file")
        .arg(&token_file)
        .arg("--lock-home")
        .arg(&lock_home)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .arg("--instance-id")
        .arg(format!("cli-update-e2e-{}", std::process::id()))
        .env_clear()
        .env("PATH", &path_env)
        .env("HOME", &home_dir)
        .env("XDG_CONFIG_HOME", tmp.path().join("xdg-config"))
        .env("XDG_STATE_HOME", tmp.path().join("xdg-state"))
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &fake_bin)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let _guard = ChildGuard(child);

    let base_url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(20);
    let client = loop {
        if let Ok(raw_token) = fs::read_to_string(&token_file) {
            let trimmed = raw_token.trim();
            if !trimmed.is_empty() {
                let config = DeskConfig::new(&base_url, trimmed).expect("DeskConfig");
                let candidate = DeskClient::new(config).expect("DeskClient");
                if candidate.get_provider_cli_update("claude").await.is_ok() {
                    break candidate;
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "af-desk-server did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    };

    let initial = client
        .get_provider_cli_update("claude")
        .await
        .expect("initial GET /api/providers/claude/update");
    assert!(initial.installed);
    assert_eq!(initial.current_version.as_deref(), Some("1.0.0"));
    assert_eq!(initial.state, ProviderCliUpdateState::Idle);
    assert!(initial.auto_update.is_none() || !initial.auto_update.as_ref().unwrap().enabled);

    let repeated = client
        .get_provider_cli_update("claude")
        .await
        .expect("repeated GET /api/providers/claude/update");
    assert_eq!(repeated.current_version.as_deref(), Some("1.0.0"));
    assert_eq!(repeated.state, ProviderCliUpdateState::Idle);

    let triggered = client
        .trigger_provider_cli_update("claude")
        .await
        .expect("POST /api/providers/claude/update");
    assert_eq!(triggered.state, ProviderCliUpdateState::Updating);

    let poll_deadline = Instant::now() + Duration::from_secs(20);
    let completed = loop {
        let status = client
            .get_provider_cli_update("claude")
            .await
            .expect("poll GET /api/providers/claude/update");
        if status.state == ProviderCliUpdateState::Idle {
            break status;
        }
        assert!(
            Instant::now() < poll_deadline,
            "update did not finish in time"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    };

    assert_eq!(completed.current_version.as_deref(), Some("2.0.0"));
    let last = completed.last_update.expect("lastUpdate recorded");
    assert_eq!(last.outcome, ProviderCliUpdateOutcome::Updated);
    assert_eq!(last.before_version.as_deref(), Some("1.0.0"));
    assert_eq!(last.after_version.as_deref(), Some("2.0.0"));
    assert!(
        completed.post_update_check.is_some(),
        "real #1988 server must attach postUpdateCheck after manual update"
    );

    let auto_on = client
        .set_provider_cli_auto_update("claude", true)
        .await
        .expect("owner PATCH /api/settings providers.cliAutoUpdate enabled=true");
    assert!(auto_on.enabled);
    assert!(auto_on.refresh_error.is_none());
    let auto_on_state = auto_on
        .status
        .expect("refreshed status")
        .auto_update
        .expect("autoUpdate status present");
    assert!(auto_on_state.enabled);
    assert!(!auto_on_state.effective_enabled);

    let auto_off = client
        .set_provider_cli_auto_update("claude", false)
        .await
        .expect("owner PATCH /api/settings providers.cliAutoUpdate enabled=false");
    assert!(!auto_off.enabled);
    assert!(auto_off.refresh_error.is_none());
    let auto_off_state = auto_off
        .status
        .expect("refreshed status")
        .auto_update
        .expect("autoUpdate status present");
    assert!(!auto_off_state.enabled);

    let http = reqwest::Client::builder().gzip(false).build().unwrap();
    let updates_resp = http
        .get(format!("{base_url}/api/updates"))
        .bearer_auth(token)
        .send()
        .await
        .expect("GET /api/updates");
    assert_eq!(updates_resp.status(), reqwest::StatusCode::OK);
    let updates_json: serde_json::Value = updates_resp.json().await.expect("parse /api/updates");
    let summary_items = updates_json["cliUpdateSummary"]
        .as_array()
        .expect("real #1984/#1996 server must include cliUpdateSummary on GET /api/updates");
    let claude_summary = summary_items
        .iter()
        .find(|item| item["provider"].as_str() == Some("claude"))
        .expect("claude item present in cliUpdateSummary");
    assert_eq!(claude_summary["currentVersion"].as_str(), Some("2.0.0"));
    let summary_obj = claude_summary.as_object().expect("summary object");
    assert_eq!(summary_obj.len(), 5, "only 5 safe fields allowed");
    assert!(!summary_obj.contains_key("executablePath"));
    assert!(!summary_obj.contains_key("afReinstallRoots"));
    assert!(!summary_obj.contains_key("lastUpdate"));

    write_fake_af_exit_78(&fake_bin, &data_dir);
    let repo_dir = tmp.path().join("demo-repo");
    fs::create_dir_all(&repo_dir).expect("create demo-repo");

    let reinstall_err = client
        .reinstall_af_root(&repo_dir.display().to_string())
        .await
        .expect_err("reinstall_af_root must surface exit 78 kit_upgrade_blocked");
    let formatted = format_provider_cli_update_error(&reinstall_err);
    assert!(
        formatted.contains("kit_upgrade_blocked"),
        "expected kit_upgrade_blocked message, got: {formatted}"
    );
    assert!(
        !formatted.contains("protocol error:"),
        "formatted error must not leak protocol error prefix: {formatted}"
    );
}

#[tokio::test]
async fn mobile_allow_account_management_roundtrips_against_real_server() {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let tmp = TempDirGuard::new();
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    let lock_home = tmp.path().join("lock");
    fs::create_dir_all(&data_dir).expect("create data_dir");
    fs::create_dir_all(&home_dir).expect("create home_dir");
    fs::create_dir_all(&lock_home).expect("create lock_home");

    let port = pick_free_port();
    let token = "test-mobile-acct-mgmt-token-1234567890";
    let token_file = tmp.path().join("token");
    fs::write(&token_file, token).expect("write token file");
    let mut tok_perms = fs::metadata(&token_file).expect("tok meta").permissions();
    tok_perms.set_mode(0o600);
    fs::set_permissions(&token_file, tok_perms).expect("chmod 0600");

    let child = Command::new(&server_bin)
        .args(["--host", "127.0.0.1", "--version", "0.1.0-mobile-e2e"])
        .arg("--port")
        .arg(port.to_string())
        .arg("--token-file")
        .arg(&token_file)
        .arg("--lock-home")
        .arg(&lock_home)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .arg("--instance-id")
        .arg(format!("mobile-acct-mgmt-e2e-{}", std::process::id()))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home_dir)
        .env("XDG_CONFIG_HOME", tmp.path().join("xdg-config"))
        .env("XDG_STATE_HOME", tmp.path().join("xdg-state"))
        .env("AFDESK_TEST", "1")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let _guard = ChildGuard(child);

    let base_url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if DeskClient::probe_health(&base_url)
            .await
            .is_ok_and(|health| health.ok)
        {
            break;
        }
        assert!(Instant::now() < deadline, "server did not become healthy");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    let http = reqwest::Client::builder().gzip(false).build().unwrap();

    let initial_settings = client
        .get_settings_document()
        .await
        .expect("initial GET /api/settings");
    assert!(!initial_settings.mobile.allow_account_management);

    let enabled_settings = client
        .patch_settings_document(&json!({ "mobile": { "allowAccountManagement": true } }))
        .await
        .expect("PATCH mobile.allowAccountManagement=true");
    assert!(enabled_settings.mobile.allow_account_management);
    let rechecked_on = client
        .get_settings_document()
        .await
        .expect("recheck GET /api/settings after enable");
    assert!(rechecked_on.mobile.allow_account_management);
    let accts_on: serde_json::Value = http
        .get(format!("{base_url}/api/provider-accounts"))
        .bearer_auth(token)
        .send()
        .await
        .expect("GET /api/provider-accounts after enable")
        .json()
        .await
        .expect("parse /api/provider-accounts after enable");
    assert_eq!(accts_on["mobileAllowAccountManagement"], json!(true));

    let restored_settings = client
        .patch_settings_document(&json!({ "mobile": { "allowAccountManagement": false } }))
        .await
        .expect("PATCH mobile.allowAccountManagement=false");
    assert!(!restored_settings.mobile.allow_account_management);
    let rechecked_off = client
        .get_settings_document()
        .await
        .expect("recheck GET /api/settings after restore");
    assert!(!rechecked_off.mobile.allow_account_management);
}
