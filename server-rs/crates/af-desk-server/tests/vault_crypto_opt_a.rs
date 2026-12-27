#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::agy::build_agy_probe_child_env;
use af_desk_server::publish_credential::{
    PublishCredentialOptions, load_publish_credential, strip_publish_credential_env,
    strip_publish_credential_std_env,
};
use af_desk_server::server::ServerState;
use af_desk_server::vault::{
    AFDESK_VAULT_KEY_ENV, InMemoryKeyStore, KeySource, MapEnvLookup, PersistenceMode,
    SecretStorageState, ServerVault, UnavailableKeyStore, VAULT_FILE_NAME, VAULT_KEYCHAIN_ACCOUNT,
    VAULT_KEYCHAIN_SERVICE, VaultWarningCode, scrub_child_command_env, scrub_std_command_env,
};
use af_redact::{RedactedText, SecretVerdict, inspect_text_clean, inspect_text_for_persistence};

static SEQ: AtomicU64 = AtomicU64::new(1);
const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SYNTHETIC_VAULT_KEY_HEX: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn temp_dir(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-vault-opt-a-{label}-{}-{n}-{ns}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[tokio::test]
async fn server_state_vault_uses_fake_keystore_in_tests_and_enforces_memory_default_and_aead_opt_in()
 {
    let root = temp_dir("server-state");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.14-vault".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-vault-opt-a".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    };
    let state = ServerState::from_config(cfg, 0, None)
        .await
        .expect("ServerState::from_config");

    let mem_out = state
        .vault
        .set_secret(
            "connector.test.token",
            "synthetic-mem-token",
            PersistenceMode::default(),
        )
        .expect("memory-only set");
    assert_eq!(mem_out.storage, SecretStorageState::MemoryOnly);
    assert!(!data_dir.join(VAULT_FILE_NAME).exists());

    let rem_out = state
        .vault
        .set_secret(
            "mcp.test.token",
            "synthetic-remembered-token",
            PersistenceMode::Remember,
        )
        .expect("remember set");
    assert_eq!(
        rem_out.storage,
        SecretStorageState::EncryptedOnDisk {
            backend: KeySource::OsProtectedStorage
        }
    );
    let enc_path = data_dir.join(VAULT_FILE_NAME);
    assert!(enc_path.exists());
    let disk_raw = fs::read_to_string(&enc_path).expect("read encrypted file");
    assert!(!disk_raw.contains("synthetic-remembered-token"));

    let fake_ks = Arc::new(InMemoryKeyStore::new());
    let injected = ServerVault::with_backends(
        Some(root.join("injected")),
        fake_ks.clone(),
        Arc::new(MapEnvLookup::empty()),
    );
    let injected_out = injected
        .set_secret(
            "connector.fixed.id",
            "synthetic-fixed-id-secret",
            PersistenceMode::Remember,
        )
        .expect("injected remember");
    assert_eq!(
        injected_out.storage,
        SecretStorageState::EncryptedOnDisk {
            backend: KeySource::OsProtectedStorage
        }
    );
    assert_eq!(
        fake_ks.last_identifier(),
        (
            Some(VAULT_KEYCHAIN_SERVICE.to_string()),
            Some(VAULT_KEYCHAIN_ACCOUNT.to_string())
        )
    );

    let unavailable_dir = root.join("unavailable");
    fs::create_dir_all(&unavailable_dir).expect("mkdir unavailable");
    let fail_closed = ServerVault::with_backends(
        Some(unavailable_dir.clone()),
        Arc::new(UnavailableKeyStore),
        Arc::new(MapEnvLookup::empty()),
    );
    let fc_out = fail_closed
        .set_secret(
            "connector.offline.token",
            "synthetic-offline-secret",
            PersistenceMode::Remember,
        )
        .expect("fail-closed fallback");
    match fc_out.storage {
        SecretStorageState::MemoryOnlyFallback { warning } => {
            assert_eq!(warning.code, VaultWarningCode::ProtectedStorageUnavailable);
        }
        other => panic!("expected MemoryOnlyFallback, got {other:?}"),
    }
    assert!(!unavailable_dir.join(VAULT_FILE_NAME).exists());
    assert!(!unavailable_dir.join("secrets.json").exists());

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn subprocess_helpers_scrub_afdesk_vault_key_across_cli_af_publish_and_probes() {
    let mut tokio_cmd = tokio::process::Command::new("/usr/bin/env");
    tokio_cmd
        .env(AFDESK_VAULT_KEY_ENV, SYNTHETIC_VAULT_KEY_HEX)
        .env("KEEP_VISIBLE", "ok");
    strip_publish_credential_env(&mut tokio_cmd);
    let out = tokio_cmd.output().await.expect("run env tokio");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("AFDESK_VAULT_KEY="));
    assert!(!stdout.contains(SYNTHETIC_VAULT_KEY_HEX));
    assert!(stdout.contains("KEEP_VISIBLE=ok"));

    let mut tokio_direct = tokio::process::Command::new("/usr/bin/env");
    tokio_direct
        .env(AFDESK_VAULT_KEY_ENV, SYNTHETIC_VAULT_KEY_HEX)
        .env("KEEP_DIRECT", "ok");
    scrub_child_command_env(&mut tokio_direct);
    let out_direct = tokio_direct.output().await.expect("run env direct");
    let stdout_direct = String::from_utf8_lossy(&out_direct.stdout);
    assert!(!stdout_direct.contains("AFDESK_VAULT_KEY="));
    assert!(stdout_direct.contains("KEEP_DIRECT=ok"));

    let mut std_cmd = std::process::Command::new("/usr/bin/env");
    std_cmd
        .env(AFDESK_VAULT_KEY_ENV, SYNTHETIC_VAULT_KEY_HEX)
        .env("KEEP_STD", "ok");
    strip_publish_credential_std_env(&mut std_cmd);
    let out_std = std_cmd.output().expect("run env std");
    let stdout_std = String::from_utf8_lossy(&out_std.stdout);
    assert!(!stdout_std.contains("AFDESK_VAULT_KEY="));
    assert!(stdout_std.contains("KEEP_STD=ok"));

    let mut std_direct = std::process::Command::new("/usr/bin/env");
    std_direct
        .env(AFDESK_VAULT_KEY_ENV, SYNTHETIC_VAULT_KEY_HEX)
        .env("KEEP_STD_DIRECT", "ok");
    scrub_std_command_env(&mut std_direct);
    let out_std_direct = std_direct.output().expect("run env std direct");
    let stdout_std_direct = String::from_utf8_lossy(&out_std_direct.stdout);
    assert!(!stdout_std_direct.contains("AFDESK_VAULT_KEY="));
    assert!(stdout_std_direct.contains("KEEP_STD_DIRECT=ok"));

    let cred_dir = temp_dir("publish-cred");
    let cred_file = cred_dir.join("publish.token");
    fs::write(&cred_file, "synthetic-publish-token-1234567890\n").expect("write cred");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cred_file, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    }
    let handle = load_publish_credential(&PublishCredentialOptions {
        file: Some(cred_file),
        forbidden_roots: vec![PathBuf::from("/data")],
        ..PublishCredentialOptions::default()
    })
    .expect("load publish cred")
    .expect("some publish cred");

    let mut base_map = BTreeMap::new();
    base_map.insert(
        AFDESK_VAULT_KEY_ENV.to_string(),
        SYNTHETIC_VAULT_KEY_HEX.to_string(),
    );
    base_map.insert("KEEP_PUB".to_string(), "1".to_string());
    let applied_map = handle.apply_to_env_map(&base_map);
    assert!(!applied_map.contains_key(AFDESK_VAULT_KEY_ENV));
    assert_eq!(applied_map.get("KEEP_PUB").map(String::as_str), Some("1"));

    let mut pub_cmd = tokio::process::Command::new("/usr/bin/env");
    pub_cmd.env(AFDESK_VAULT_KEY_ENV, SYNTHETIC_VAULT_KEY_HEX);
    handle.apply_to_command(&mut pub_cmd);
    let pub_out = pub_cmd.output().await.expect("run publish env");
    let pub_stdout = String::from_utf8_lossy(&pub_out.stdout);
    assert!(!pub_stdout.contains("AFDESK_VAULT_KEY="));
    assert!(!pub_stdout.contains(SYNTHETIC_VAULT_KEY_HEX));

    let probe_env = build_agy_probe_child_env(
        &[
            (
                AFDESK_VAULT_KEY_ENV.to_string(),
                SYNTHETIC_VAULT_KEY_HEX.to_string(),
            ),
            ("USER".to_string(), "tester".to_string()),
        ],
        "/usr/bin",
        Path::new("/tmp/agy-home"),
        &BTreeMap::from([(
            AFDESK_VAULT_KEY_ENV.to_string(),
            SYNTHETIC_VAULT_KEY_HEX.to_string(),
        )]),
    );
    assert!(!probe_env.contains_key(AFDESK_VAULT_KEY_ENV));
    assert_eq!(probe_env.get("USER").map(String::as_str), Some("tester"));

    let _ = fs::remove_dir_all(&cred_dir);
}

#[test]
fn af_redact_masks_afdesk_vault_key_everywhere() {
    let raw = format!("AFDESK_VAULT_KEY={SYNTHETIC_VAULT_KEY_HEX}");
    assert!(matches!(
        inspect_text_for_persistence(&raw),
        SecretVerdict::Sensitive { .. }
    ));
    let redacted = RedactedText::redact(&raw);
    assert!(!redacted.as_str().contains(SYNTHETIC_VAULT_KEY_HEX));
    assert!(inspect_text_clean(redacted.as_str()).is_ok());
}
