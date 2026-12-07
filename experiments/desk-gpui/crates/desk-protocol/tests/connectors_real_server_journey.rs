#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    ChannelAllowlistRule, ConnectorTransportMode, DeskClient, DeskConfig, DeskError,
    ExternalConnectorKind, OAuthCompleteRequest, OAuthStartRequest, UpsertConnectorRequest,
};
use serde_json::{Value, json};

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "missing AF_DESK_SERVER_BIN: {}",
            path.display()
        );
        return path;
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let candidate = target_dir.join("debug/af-desk-server");
    if candidate.is_file() {
        return candidate;
    }
    let status = Command::new("cargo")
        .args(["build", "--offline", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    assert!(candidate.is_file(), "missing {}", candidate.display());
    candidate
}

fn start_real_desk_server(root: &Path, token: &str) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    std::fs::create_dir_all(&lock_dir).expect("mkdir lock");
    std::fs::create_dir_all(&data_dir).expect("mkdir data");
    std::fs::create_dir_all(&fake_home).expect("mkdir home");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(migrations_dir.is_dir(), "missing migrations dir");

    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
            "--migrations-dir",
            migrations_dir.to_str().expect("utf8 migrations"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", &fake_home)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    assert_eq!(ready["ready"], true, "unexpected ready json: {ready}");
    let url = ready["url"].as_str().expect("ready url").to_string();
    (url, ChildGuard(Some(child)))
}

#[tokio::test]
async fn desk_client_connectors_crud_and_oauth_roundtrip_against_real_server() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-desk-proto-conn-journey-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("mkdir root");
    let _temp_guard = TempDirGuard(root.clone());

    let token = "desk-proto-conn-journey-token-0123456789abcdef";
    let (base_url, mut server_guard) = start_real_desk_server(&root, token);

    let health = DeskClient::probe_health(&base_url)
        .await
        .expect("probe_health");
    assert!(health.ok);

    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");

    let initial = client
        .list_unified_connectors()
        .await
        .expect("initial list_unified_connectors");
    assert!(initial.connectors.is_empty());
    assert!(!initial.gate.blocked);
    assert_eq!(initial.gate.host_mode, "normal");
    assert!(!initial.gate.estop);

    let upserted = client
        .upsert_unified_connector(&UpsertConnectorRequest {
            id: "slack-journey".to_string(),
            kind: ExternalConnectorKind::Slack,
            label: "Slack Journey".to_string(),
            transport_mode: ConnectorTransportMode::Socket,
            account_label: Some("JourneyTeam".to_string()),
            allowlist: Some(ChannelAllowlistRule {
                allowlisted_senders: vec!["U_OWNER".to_string()],
                allowlisted_channels: vec!["C_OPS".to_string()],
                owner_only_chat: true,
            }),
            secrets: Some(json!({
                "botToken": "xoxb-journey-synthetic-001",
                "appToken": "xapp-journey-synthetic-002"
            })),
        })
        .await
        .expect("upsert_unified_connector");
    assert_eq!(upserted.id, "slack-journey");
    assert_eq!(upserted.kind, ExternalConnectorKind::Slack);
    assert!(upserted.has_credentials);
    assert!(upserted.credential_fingerprint.is_some());
    assert_eq!(upserted.account_label.as_deref(), Some("JourneyTeam"));
    assert!(upserted.updated_at.contains('T'));

    let listed = client
        .list_unified_connectors()
        .await
        .expect("list_unified_connectors after upsert");
    assert_eq!(listed.connectors.len(), 1);
    assert_eq!(listed.connectors[0].id, "slack-journey");
    assert!(listed.connectors[0].has_credentials);

    let oauth_start = client
        .start_connector_oauth(
            "gmail-journey",
            &OAuthStartRequest {
                kind: ExternalConnectorKind::Gmail,
                label: Some("Gmail Journey".to_string()),
                client_id: Some("journey-client-id-1234".to_string()),
                client_secret: None,
                mode: "paste_code".to_string(),
                include_send_scope: Some(false),
            },
        )
        .await
        .expect("start_connector_oauth");
    assert!(!oauth_start.state.is_empty());
    assert!(
        oauth_start
            .authorize_url
            .contains("code_challenge_method=S256")
    );
    assert_eq!(oauth_start.mode, "paste_code");
    assert_eq!(
        oauth_start.scopes,
        vec!["https://www.googleapis.com/auth/gmail.readonly"]
    );

    let bad_complete = client
        .complete_connector_oauth(
            "gmail-journey",
            &OAuthCompleteRequest {
                state: "nonexistent-state".to_string(),
                code: Some("code-123".to_string()),
                redirect_url: None,
                account_label: None,
            },
        )
        .await
        .expect_err("bogus OAuth state must fail closed");
    assert!(matches!(
        bad_complete,
        DeskError::HttpStatus { status: 400, .. }
    ));

    let missing_test_err = client
        .test_unified_connector("does-not-exist")
        .await
        .expect_err("unknown connector test must return 404 not 501");
    assert!(matches!(
        missing_test_err,
        DeskError::HttpStatus { status: 404, .. }
    ));

    client
        .delete_unified_connector("slack-journey")
        .await
        .expect("delete_unified_connector");
    let after_delete = client
        .list_unified_connectors()
        .await
        .expect("list_unified_connectors after delete");
    assert!(after_delete.connectors.is_empty());

    server_guard.shutdown();
}
