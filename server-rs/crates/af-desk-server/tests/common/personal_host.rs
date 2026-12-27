use std::fs;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, ServerVault};

pub const TOKEN: &str = "channels-connectors-p3-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

pub fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-conn-p3-{label}-{}-{}-{nanos}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("mkdir temp root");
    root
}

pub async fn spawn_test_server(
    root: &Path,
    keystore: Arc<InMemoryKeyStore>,
) -> (RunningServer, Arc<ServerVault>, PathBuf) {
    spawn_test_app(root, keystore, None, TOKEN.to_string()).await
}

pub async fn spawn_test_app(
    root: &Path,
    keystore: Arc<InMemoryKeyStore>,
    web_dir: Option<PathBuf>,
    token: String,
) -> (RunningServer, Arc<ServerVault>, PathBuf) {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    let discovery_home = root.join("discovery-home");
    let discovery_bin = root.join("discovery-bin");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&discovery_home).expect("discovery home");
    fs::create_dir_all(&discovery_bin).expect("discovery bin");

    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token,
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: Some(root.join("shadow.jsonl")),
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.7.14-conn-p3".to_string(),
        instance_id: "conn-p3-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let server = spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
        .await
        .expect("spawn server");
    let vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        keystore,
        Arc::new(MapEnvLookup::empty()),
    ));
    let _ = vault.load_persisted();
    server.replace_test_vault(Arc::clone(&vault));
    (server, vault, data_dir)
}
