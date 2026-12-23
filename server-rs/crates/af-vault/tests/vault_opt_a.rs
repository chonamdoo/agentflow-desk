#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_vault::aead::{EncryptedVaultEnvelope, decrypt_envelope, encrypt_envelope};
use af_vault::keystore::{
    InMemoryKeyStore, KeySource, KeyStoreError, MapEnvLookup, UnavailableKeyStore,
};
use af_vault::vault::{PersistenceMode, SecretStorageState, SecretVault, VaultWarningCode};
use af_vault::{
    AFDESK_VAULT_KEY_ENV, VAULT_FILE_NAME, VAULT_KEYCHAIN_ACCOUNT, VAULT_KEYCHAIN_SERVICE,
    VaultError, VaultMasterKey, is_scrubbed_vault_env_key, parse_master_key_str,
    scrub_vault_env_map, scrub_vault_env_std,
};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-vault-opt-a-{label}-{}-{n}-{ns}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn keychain_constants_are_fixed_and_decoupled_from_channel_or_display_name() {
    assert_eq!(VAULT_KEYCHAIN_SERVICE, "ai.agentflow.desk.vault");
    assert_eq!(VAULT_KEYCHAIN_ACCOUNT, "vault-master-key-v1");
    assert_eq!(AFDESK_VAULT_KEY_ENV, "AFDESK_VAULT_KEY");
}

#[test]
fn memory_only_default_touches_neither_disk_nor_keystore_and_does_not_survive_restart() {
    let dir = temp_dir("mem-only");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let env = Arc::new(MapEnvLookup::empty());

    assert_eq!(PersistenceMode::default(), PersistenceMode::MemoryOnly);

    let vault = SecretVault::new_with_backends(Some(dir.clone()), keystore.clone(), env.clone());
    let report = vault.load_persisted().expect("load empty");
    assert_eq!(report.loaded_count, 0);
    assert_eq!(keystore.operation_counts(), (0, 0, 0));

    let outcome = vault
        .set_secret(
            "connector.slack.bot_token",
            "synthetic-memory-only-token-999",
            PersistenceMode::default(),
        )
        .expect("set memory-only");
    assert_eq!(outcome.storage, SecretStorageState::MemoryOnly);
    assert!(outcome.warning.is_none());
    assert_eq!(keystore.operation_counts(), (0, 0, 0));
    assert!(!dir.join(VAULT_FILE_NAME).exists());
    assert!(!dir.join("secrets.json").exists());
    assert_eq!(
        vault
            .get_secret("connector.slack.bot_token")
            .as_deref()
            .map(String::as_str),
        Some("synthetic-memory-only-token-999")
    );

    let entries = vault.list_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].key, "connector.slack.bot_token");
    assert!(!entries[0].persisted);

    let restarted = SecretVault::new_with_backends(Some(dir.clone()), keystore.clone(), env);
    let loaded = restarted.load_persisted().expect("reload empty");
    assert_eq!(loaded.loaded_count, 0);
    assert!(restarted.get_secret("connector.slack.bot_token").is_none());
    assert_eq!(keystore.operation_counts(), (0, 0, 0));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opt_in_remember_encrypts_with_aead_0600_uses_fixed_keychain_ids_and_survives_restart() {
    let dir = temp_dir("remember-os");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let env = Arc::new(MapEnvLookup::empty());
    let secret_val = "synthetic-remembered-secret-xyz-12345";

    let vault = SecretVault::new_with_backends(Some(dir.clone()), keystore.clone(), env.clone());
    let outcome = vault
        .set_secret("mcp.github.token", secret_val, PersistenceMode::Remember)
        .expect("remember secret");
    assert_eq!(
        outcome.storage,
        SecretStorageState::EncryptedOnDisk {
            backend: KeySource::OsProtectedStorage
        }
    );
    assert!(outcome.warning.is_none());
    assert_eq!(
        keystore.last_identifier(),
        (
            Some(VAULT_KEYCHAIN_SERVICE.to_string()),
            Some(VAULT_KEYCHAIN_ACCOUNT.to_string())
        )
    );
    assert_eq!(keystore.operation_counts(), (1, 1, 0));

    let enc_path = dir.join(VAULT_FILE_NAME);
    assert!(enc_path.exists());
    assert!(!dir.join("secrets.json").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&enc_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let raw_disk = fs::read_to_string(&enc_path).expect("read encrypted vault");
    assert!(!raw_disk.contains(secret_val));
    assert!(!raw_disk.contains("mcp.github.token"));

    let restarted = SecretVault::new_with_backends(Some(dir.clone()), keystore.clone(), env);
    let report = restarted.load_persisted().expect("load persisted");
    assert_eq!(report.loaded_count, 1);
    assert_eq!(report.backend, Some(KeySource::OsProtectedStorage));
    assert_eq!(
        restarted
            .get_secret("mcp.github.token")
            .as_deref()
            .map(String::as_str),
        Some(secret_val)
    );

    let removed = restarted.delete_secret("mcp.github.token").expect("delete");
    assert!(removed);
    assert!(!enc_path.exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fail_closed_keeps_memory_only_and_never_writes_plaintext_when_no_storage_or_env_key() {
    let dir = temp_dir("fail-closed");
    let unavailable = Arc::new(UnavailableKeyStore);
    let env = Arc::new(MapEnvLookup::empty());
    let secret_val = "synthetic-fail-closed-secret-abc";

    let vault = SecretVault::new_with_backends(Some(dir.clone()), unavailable, env);
    let outcome = vault
        .set_secret(
            "connector.telegram.token",
            secret_val,
            PersistenceMode::Remember,
        )
        .expect("fail-closed write");
    match outcome.storage {
        SecretStorageState::MemoryOnlyFallback { ref warning } => {
            assert_eq!(warning.code, VaultWarningCode::ProtectedStorageUnavailable);
            assert!(warning.message.contains("memory"));
        }
        other => panic!("expected MemoryOnlyFallback, got {other:?}"),
    }
    assert!(outcome.warning.is_some());
    assert_eq!(
        vault
            .get_secret("connector.telegram.token")
            .as_deref()
            .map(String::as_str),
        Some(secret_val)
    );
    assert!(!dir.join(VAULT_FILE_NAME).exists());
    assert!(!dir.join("secrets.json").exists());
    assert_eq!(fs::read_dir(&dir).expect("read_dir").count(), 0);

    let flaky = Arc::new(InMemoryKeyStore::new());
    flaky.set_write_failure(Some(KeyStoreError::AccessFailed("keychain locked".into())));
    let vault2 =
        SecretVault::new_with_backends(Some(dir.clone()), flaky, Arc::new(MapEnvLookup::empty()));
    let outcome2 = vault2
        .set_secret(
            "connector.discord.token",
            secret_val,
            PersistenceMode::Remember,
        )
        .expect("fail-closed on write err");
    assert!(matches!(
        outcome2.storage,
        SecretStorageState::MemoryOnlyFallback { .. }
    ));
    assert_eq!(fs::read_dir(&dir).expect("read_dir").count(), 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn headless_env_key_accepts_32_byte_hex_and_base64_and_rejects_malformed_without_plaintext() {
    let dir = temp_dir("headless-env");
    let hex_key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let env = Arc::new(MapEnvLookup::from_pairs([(AFDESK_VAULT_KEY_ENV, hex_key)]));
    let vault = SecretVault::new_with_backends(
        Some(dir.clone()),
        Arc::new(UnavailableKeyStore),
        env.clone(),
    );

    let outcome = vault
        .set_secret(
            "mcp.linear.api_key",
            "synthetic-headless-secret-1",
            PersistenceMode::Remember,
        )
        .expect("persist with env key");
    assert_eq!(
        outcome.storage,
        SecretStorageState::EncryptedOnDisk {
            backend: KeySource::HeadlessEnvVar
        }
    );
    assert!(outcome.warning.is_none());

    let restarted = SecretVault::new_with_backends(
        Some(dir.clone()),
        Arc::new(UnavailableKeyStore),
        env.clone(),
    );
    let report = restarted.load_persisted().expect("reload with env key");
    assert_eq!(report.loaded_count, 1);
    assert_eq!(report.backend, Some(KeySource::HeadlessEnvVar));
    assert_eq!(
        restarted
            .get_secret("mcp.linear.api_key")
            .as_deref()
            .map(String::as_str),
        Some("synthetic-headless-secret-1")
    );

    let b64_key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let parsed_b64 = parse_master_key_str(b64_key).expect("parse 32-byte std base64");
    assert_eq!(parsed_b64.as_bytes(), &[0u8; 32]);
    let b64_url_non_canonical = "__________________________________________9";
    assert!(parse_master_key_str(b64_url_non_canonical).is_err());
    let b64_url_valid = "__________________________________________8";
    let parsed_url = parse_master_key_str(b64_url_valid).expect("parse 32-byte url-safe base64");
    assert_eq!(parsed_url.as_bytes(), &[0xffu8; 32]);

    let bad_dir = temp_dir("headless-bad-env");
    for bad in [
        "short",
        "zz",
        "deadbeef",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
    ] {
        assert!(parse_master_key_str(bad).is_err(), "must reject {bad}");
        let bad_env = Arc::new(MapEnvLookup::from_pairs([(AFDESK_VAULT_KEY_ENV, bad)]));
        let bad_vault = SecretVault::new_with_backends(
            Some(bad_dir.clone()),
            Arc::new(UnavailableKeyStore),
            bad_env,
        );
        let res = bad_vault
            .set_secret("mcp.test.key", "synthetic-val", PersistenceMode::Remember)
            .expect("fail-closed on bad env key");
        match res.storage {
            SecretStorageState::MemoryOnlyFallback { warning } => {
                assert_eq!(warning.code, VaultWarningCode::InvalidVaultKeyEnv);
            }
            other => panic!("expected InvalidVaultKeyEnv fallback for {bad}, got {other:?}"),
        }
        assert_eq!(fs::read_dir(&bad_dir).expect("read_dir").count(), 0);
    }

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&bad_dir);
}

#[test]
fn aead_round_trip_uses_unique_nonces_and_fails_closed_on_tampering_or_wrong_key() {
    let key_a = VaultMasterKey::generate().expect("key a");
    let key_b = VaultMasterKey::generate().expect("key b");
    assert!(format!("{key_a:?}").contains("[REDACTED]"));
    assert!(!format!("{key_a:?}").contains(key_a.to_hex_zeroizing().as_str()));

    let env1 = encrypt_envelope(&key_a, "scope.one", b"payload-bytes").expect("enc 1");
    let env2 = encrypt_envelope(&key_a, "scope.one", b"payload-bytes").expect("enc 2");
    assert_ne!(env1.nonce_b64, env2.nonce_b64);
    assert_ne!(env1.ciphertext_b64, env2.ciphertext_b64);

    let plain = decrypt_envelope(&key_a, "scope.one", &env1).expect("dec 1");
    assert_eq!(plain.as_slice(), b"payload-bytes");

    assert_eq!(
        decrypt_envelope(&key_b, "scope.one", &env1),
        Err(VaultError::DecryptionFailed)
    );
    assert!(matches!(
        decrypt_envelope(&key_a, "scope.wrong", &env1),
        Err(VaultError::InvalidEnvelope(_))
    ));

    let mut tampered = env1.clone();
    tampered.ciphertext_b64 = {
        let mut chars: Vec<char> = tampered.ciphertext_b64.chars().collect();
        chars[0] = if chars[0] == 'A' { 'B' } else { 'A' };
        chars.into_iter().collect()
    };
    assert!(decrypt_envelope(&key_a, "scope.one", &tampered).is_err());

    let mut bad_magic: EncryptedVaultEnvelope = env1;
    bad_magic.magic = "WRONG".to_string();
    assert!(matches!(
        decrypt_envelope(&key_a, "scope.one", &bad_magic),
        Err(VaultError::InvalidEnvelope(_))
    ));
}

#[test]
fn switching_persisted_secret_back_to_memory_only_removes_it_from_disk() {
    let dir = temp_dir("demote-memory");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let env = Arc::new(MapEnvLookup::empty());
    let vault = SecretVault::new_with_backends(Some(dir.clone()), keystore.clone(), env.clone());

    vault
        .set_secret(
            "mcp.one.key",
            "synthetic-secret-1",
            PersistenceMode::Remember,
        )
        .expect("remember");
    assert!(dir.join(VAULT_FILE_NAME).exists());

    vault
        .set_secret(
            "mcp.one.key",
            "synthetic-secret-2",
            PersistenceMode::MemoryOnly,
        )
        .expect("demote to memory only");
    assert!(!dir.join(VAULT_FILE_NAME).exists());
    assert_eq!(
        vault
            .get_secret("mcp.one.key")
            .as_deref()
            .map(String::as_str),
        Some("synthetic-secret-2")
    );

    let restarted = SecretVault::new_with_backends(Some(dir.clone()), keystore, env);
    let report = restarted.load_persisted().expect("reload");
    assert_eq!(report.loaded_count, 0);
    assert!(restarted.get_secret("mcp.one.key").is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn symlinked_vault_file_is_refused_fail_closed() {
    let dir = temp_dir("symlink-refusal");
    let decoy = dir.join("decoy.txt");
    fs::write(&decoy, "decoy").expect("write decoy");
    std::os::unix::fs::symlink(&decoy, dir.join(VAULT_FILE_NAME)).expect("create symlink");

    let keystore = Arc::new(InMemoryKeyStore::new());
    let env = Arc::new(MapEnvLookup::empty());
    let vault = SecretVault::new_with_backends(Some(dir.clone()), keystore, env);
    assert!(matches!(
        vault.load_persisted(),
        Err(VaultError::IoFailure(_))
    ));
    assert!(matches!(
        vault.set_secret("mcp.sym.key", "synthetic-val", PersistenceMode::Remember),
        Err(VaultError::IoFailure(_))
    ));
    assert_eq!(fs::read_to_string(&decoy).expect("read decoy"), "decoy");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn env_scrub_helpers_strip_afdesk_vault_key_and_preserve_other_vars() {
    assert!(is_scrubbed_vault_env_key("AFDESK_VAULT_KEY"));
    assert!(is_scrubbed_vault_env_key("afdesk_vault_key"));
    assert!(!is_scrubbed_vault_env_key("AFDESK_DATA_DIR"));

    let mut map = BTreeMap::from([
        (
            "AFDESK_VAULT_KEY".to_string(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
        ),
        ("afdesk_vault_key".to_string(), "dup".to_string()),
        ("PATH".to_string(), "/usr/bin".to_string()),
    ]);
    scrub_vault_env_map(&mut map);
    assert!(!map.contains_key("AFDESK_VAULT_KEY"));
    assert!(!map.contains_key("afdesk_vault_key"));
    assert_eq!(map.get("PATH").map(String::as_str), Some("/usr/bin"));

    let mut cmd = std::process::Command::new("/usr/bin/env");
    cmd.env("AFDESK_VAULT_KEY", "should-not-leak")
        .env("KEEP_ME", "visible");
    scrub_vault_env_std(&mut cmd);
    let out = cmd.output().expect("run env");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("AFDESK_VAULT_KEY="));
    assert!(!stdout.contains("should-not-leak"));
    assert!(stdout.contains("KEEP_ME=visible"));
}

#[test]
fn failed_disk_delete_stays_retryable_without_restoring_memory() {
    let dir = temp_dir("retry-delete");
    let vault = SecretVault::new_with_backends(
        Some(dir.clone()),
        Arc::new(InMemoryKeyStore::new()),
        Arc::new(MapEnvLookup::empty()),
    );
    let key = "personal.connection";
    vault
        .set_secret(key, "synthetic-secret", PersistenceMode::Remember)
        .unwrap();
    let path = dir.join(VAULT_FILE_NAME);
    let saved = dir.join("saved");
    fs::rename(&path, &saved).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(vault.delete_secret(key).is_err());
    assert!(vault.get_secret(key).is_none());
    fs::remove_dir(&path).unwrap();
    fs::rename(saved, &path).unwrap();
    assert!(vault.delete_secret(key).unwrap());
    assert!(!path.exists());
    assert!(!vault.delete_secret(key).unwrap());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn protected_replacement_never_overwrites_an_unloaded_envelope() {
    let dir = temp_dir("unloaded");
    let keys = Arc::new(InMemoryKeyStore::new());
    let open = || {
        SecretVault::new_with_backends(
            Some(dir.clone()),
            keys.clone(),
            Arc::new(MapEnvLookup::empty()),
        )
    };
    let first = open();
    first
        .set_secret(
            "connector.first",
            "synthetic-existing",
            PersistenceMode::Remember,
        )
        .unwrap();
    let second = open();
    assert!(
        second
            .replace_protected("personal.second", "synthetic-new", true)
            .is_err()
    );
    assert!(second.get_secret("personal.second").is_none());
    second.load_persisted().unwrap();
    second
        .replace_protected("personal.second", "synthetic-new", true)
        .unwrap();
    let after = open();
    assert_eq!(after.load_persisted().unwrap().loaded_count, 2);
    assert!(after.get_secret("connector.first").is_some());
    assert!(after.get_secret("personal.second").is_some());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_remembered_secret_is_not_changed_when_it_cannot_be_encrypted() {
    let dir = temp_dir("update-refused");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let open = || {
        SecretVault::new_with_backends(
            Some(dir.clone()),
            keystore.clone(),
            Arc::new(MapEnvLookup::empty()),
        )
    };
    let vault = open();
    for key in ["connector.one", "connector.two"] {
        vault
            .set_secret(key, "before", PersistenceMode::Remember)
            .expect("remember");
    }
    keystore.set_read_failure(Some(KeyStoreError::Unavailable("locked".to_string())));
    assert!(vault.update_persisted("connector.one", "after").is_err());
    assert!(vault.forget_persisted("connector.one").is_err());
    assert!(vault.is_persisted("connector.one"));
    let value = |vault: &SecretVault| vault.get_secret("connector.one").map(|v| v.to_string());
    assert_eq!(value(&vault).as_deref(), Some("before"));

    keystore.set_read_failure(None);
    vault
        .update_persisted("connector.one", "after")
        .expect("update");
    let before_loading = open();
    assert!(
        before_loading
            .update_persisted("connector.one", "lost")
            .is_err()
    );
    let reopened = open();
    reopened.load_persisted().expect("load");
    assert_eq!(value(&reopened).as_deref(), Some("after"));
    assert!(reopened.get_secret("connector.two").is_some());

    vault.forget_persisted("connector.one").expect("forget");
    assert!(!vault.is_persisted("connector.one"));
    assert_eq!(value(&vault).as_deref(), Some("after"));
    let reopened = open();
    reopened.load_persisted().expect("load");
    assert_eq!(value(&reopened), None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_forgotten_secret_returns_to_disk_even_when_the_key_cannot_be_read() {
    let dir = temp_dir("restore-forgotten");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let open = || {
        SecretVault::new_with_backends(
            Some(dir.clone()),
            keystore.clone(),
            Arc::new(MapEnvLookup::empty()),
        )
    };
    let path = dir.join(VAULT_FILE_NAME);
    let vault = open();
    vault
        .set_secret("connector.one", "kept", PersistenceMode::Remember)
        .expect("remember");
    let before = fs::read(&path).expect("vault file");
    let locked = Some(KeyStoreError::Unavailable("locked".to_string()));

    keystore.set_read_failure(locked);
    let forgotten = vault
        .forget_persisted("connector.one")
        .expect("forget")
        .expect("was remembered");
    assert!(!path.exists());
    vault.restore_persisted(forgotten).expect("restore");
    assert_eq!(fs::read(&path).expect("vault file"), before);
    assert!(vault.is_persisted("connector.one"));

    keystore.set_read_failure(None);
    let forgotten = vault
        .forget_persisted("connector.one")
        .expect("forget")
        .expect("was remembered");
    vault
        .set_secret("connector.two", "other", PersistenceMode::Remember)
        .expect("remember another");
    vault.restore_persisted(forgotten).expect("restore");
    let reopened = open();
    assert_eq!(reopened.load_persisted().expect("load").loaded_count, 2);
    assert_eq!(
        reopened
            .get_secret("connector.one")
            .map(|v| v.to_string())
            .as_deref(),
        Some("kept")
    );
    fs::remove_dir_all(dir).expect("cleanup");
}
