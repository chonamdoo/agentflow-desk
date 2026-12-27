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
    AFDESK_VAULT_KEY_ENV, VAULT_FILE_NAME, VaultError, VaultMasterKey, is_scrubbed_vault_env_key,
    parse_master_key_str, scrub_vault_env_map, scrub_vault_env_std,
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
            Some("ai.agentflow.desk.vault".to_string()),
            Some("vault-master-key-v1".to_string())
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
        Err(VaultError::VaultFileUnreadable(_))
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

const SAVED_KEYS: [&str; 4] = [
    "connector.slack-one",
    "connector.telegram-two",
    "mcp.github.token",
    "mcp.linear.token",
];

fn read_value(vault: &SecretVault, key: &str) -> Option<String> {
    vault.get_secret(key).map(|value| value.to_string())
}

fn save_known_secrets(vault: &SecretVault) {
    for key in SAVED_KEYS {
        vault
            .set_secret(key, &format!("saved-{key}"), PersistenceMode::Remember)
            .expect("remember");
    }
}

#[test]
fn a_save_while_locked_is_refused_and_every_earlier_secret_survives_the_next_save() {
    for new_key in ["connector.discord-new", "mcp.new.token"] {
        let dir = temp_dir("locked-save");
        let path = dir.join(VAULT_FILE_NAME);
        let keystore = Arc::new(InMemoryKeyStore::new());
        let open = || {
            SecretVault::new_with_backends(
                Some(dir.clone()),
                keystore.clone(),
                Arc::new(MapEnvLookup::empty()),
            )
        };
        save_known_secrets(&open());
        let on_disk = fs::read(&path).expect("read vault file");

        keystore.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
        let vault = open();
        assert!(vault.load_persisted().is_err());
        assert!(vault.check_vault_file().is_err());
        assert!(open().check_vault_file().is_err());
        let refused = vault
            .set_secret(new_key, "new-value", PersistenceMode::Remember)
            .expect_err("a locked vault file must not be replaced");
        assert_eq!(refused, VaultError::VaultFileLocked);
        assert!(refused.to_string().contains("열쇠 보관함을 풀고"));
        assert_eq!(read_value(&vault, new_key), None);
        assert_eq!(fs::read(&path).expect("read vault file"), on_disk);

        keystore.set_read_failure(None);
        vault
            .set_secret(new_key, "new-value", PersistenceMode::Remember)
            .expect("save after unlocking without a restart");
        let reopened = open();
        assert_eq!(reopened.load_persisted().expect("load").loaded_count, 5);
        for opened in [&vault, &reopened] {
            for key in SAVED_KEYS {
                assert_eq!(read_value(opened, key), Some(format!("saved-{key}")));
            }
            assert_eq!(read_value(opened, new_key).as_deref(), Some("new-value"));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_damaged_or_foreign_vault_file_is_kept_and_a_missing_one_is_created() {
    let dir = temp_dir("damaged-save");
    let path = dir.join(VAULT_FILE_NAME);
    let open = |keystore: &Arc<InMemoryKeyStore>| {
        SecretVault::new_with_backends(
            Some(dir.clone()),
            keystore.clone(),
            Arc::new(MapEnvLookup::empty()),
        )
    };
    let save = |vault: &SecretVault| {
        vault.set_secret("mcp.new.token", "new-value", PersistenceMode::Remember)
    };
    let owner = Arc::new(InMemoryKeyStore::new());
    save_known_secrets(&open(&owner));
    let intact = fs::read(&path).expect("read vault file");
    let other = Arc::new(InMemoryKeyStore::new());
    let elsewhere = temp_dir("damaged-other-key");
    SecretVault::new_with_backends(
        Some(elsewhere.clone()),
        other.clone(),
        Arc::new(MapEnvLookup::empty()),
    )
    .set_secret("mcp.other.token", "other", PersistenceMode::Remember)
    .expect("create the other key");

    for (keystore, content) in [
        (&owner, b"{ not a vault".to_vec()),
        (&owner, Vec::new()),
        (&owner, intact[..intact.len() / 2].to_vec()),
        (&other, intact.clone()),
    ] {
        fs::write(&path, &content).expect("place vault file");
        for load_first in [true, false] {
            let vault = open(keystore);
            if load_first {
                assert!(vault.load_persisted().is_err());
            }
            assert_eq!(save(&vault), Err(VaultError::VaultFileDamaged));
            assert_eq!(fs::read(&path).expect("read vault file"), content);
            assert_eq!(read_value(&vault, "mcp.new.token"), None);
            vault
                .set_secret("mcp.run.token", "this-run", PersistenceMode::MemoryOnly)
                .expect("memory only still works");
            assert_eq!(fs::read(&path).expect("read vault file"), content);

            let aside = dir.join("aside");
            fs::rename(&path, &aside).expect("move the damaged file away");
            save(&vault).expect("a missing file is created");
            let reopened = open(keystore);
            assert_eq!(reopened.load_persisted().expect("load").loaded_count, 1);
            fs::rename(&aside, &path).expect("put the damaged file back");
        }
    }
    let misconfigured = SecretVault::new_with_backends(
        Some(dir.clone()),
        Arc::new(UnavailableKeyStore),
        Arc::new(MapEnvLookup::from_pairs([(AFDESK_VAULT_KEY_ENV, "short")])),
    );
    let refused = save(&misconfigured).expect_err("a wrong key setting is reported as such");
    assert!(refused.to_string().contains(AFDESK_VAULT_KEY_ENV));
    assert_eq!(fs::read(&path).expect("read vault file"), intact);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&elsewhere);
}

#[test]
fn a_secret_deleted_while_locked_stays_deleted_and_a_newer_memory_value_wins() {
    let dir = temp_dir("locked-remove");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let open = || {
        SecretVault::new_with_backends(
            Some(dir.clone()),
            keystore.clone(),
            Arc::new(MapEnvLookup::empty()),
        )
    };
    save_known_secrets(&open());
    keystore.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
    let vault = open();
    assert!(vault.load_persisted().is_err());
    let [deleted, replaced, rejected, kept] = SAVED_KEYS;
    assert!(!vault.delete_secret(deleted).expect("delete"));
    vault
        .set_secret(replaced, "this-run", PersistenceMode::MemoryOnly)
        .expect("memory only");
    let (_, undo) = vault
        .set_secret_with_undo(rejected, "not-saved", PersistenceMode::MemoryOnly)
        .expect("memory only");
    vault.undo_write(undo);
    assert_eq!(read_value(&vault, rejected), None);

    keystore.set_read_failure(None);
    vault.check_vault_file().expect("unlocked");
    assert_eq!(read_value(&vault, deleted), None);
    assert_eq!(read_value(&vault, replaced).as_deref(), Some("this-run"));
    let reopened = open();
    assert_eq!(reopened.load_persisted().expect("load").loaded_count, 3);
    assert_eq!(read_value(&reopened, deleted), None);
    for key in [replaced, rejected, kept] {
        assert_eq!(read_value(&reopened, key), Some(format!("saved-{key}")));
    }
    for key in [rejected, kept] {
        assert_eq!(read_value(&vault, key), Some(format!("saved-{key}")));
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_keystore_locked_after_the_file_was_read_refuses_only_remembered_saves() {
    let dir = temp_dir("locked-after-read");
    let path = dir.join(VAULT_FILE_NAME);
    let keystore = Arc::new(InMemoryKeyStore::new());
    let open = |env: MapEnvLookup| {
        SecretVault::new_with_backends(Some(dir.clone()), keystore.clone(), Arc::new(env))
    };
    save_known_secrets(&open(MapEnvLookup::empty()));
    let on_disk = fs::read(&path).expect("read vault file");
    let [first, ..] = SAVED_KEYS;
    let other_key = MapEnvLookup::from_pairs([(AFDESK_VAULT_KEY_ENV, "0".repeat(64))]);
    for (env, expected) in [
        (MapEnvLookup::empty(), VaultError::VaultFileLocked),
        (other_key, VaultError::VaultFileDamaged),
    ] {
        keystore.set_read_failure(None);
        let vault = open(env);
        vault.check_remember_available().expect("unlocked");
        keystore.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
        for key in [first, "mcp.new.token"] {
            let refused = vault
                .set_secret(key, "refused", PersistenceMode::Remember)
                .expect_err("an existing file that cannot be opened now");
            assert_eq!(refused, expected);
        }
        let checked = vault.check_remember_available().expect_err("still locked");
        assert_eq!(checked, expected);
        vault.check_vault_file().expect("already read");
        assert_eq!(read_value(&vault, first), Some(format!("saved-{first}")));
        assert_eq!(read_value(&vault, "mcp.new.token"), None);
        vault
            .set_secret("mcp.run.token", "this-run", PersistenceMode::MemoryOnly)
            .expect("memory only");
        assert_eq!(fs::read(&path).expect("read vault file"), on_disk);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_key_setting_or_unreadable_file_is_refused_with_the_next_step_and_no_key_value() {
    let dir = temp_dir("refusal-reasons");
    let path = dir.join(VAULT_FILE_NAME);
    let keystore = Arc::new(InMemoryKeyStore::new());
    let open = |env: MapEnvLookup| {
        SecretVault::new_with_backends(Some(dir.clone()), keystore.clone(), Arc::new(env))
    };
    save_known_secrets(&open(MapEnvLookup::empty()));
    let on_disk = fs::read(&path).expect("read vault file");
    let save = |vault: &SecretVault| {
        vault.set_secret("mcp.new.token", "new-value", PersistenceMode::Remember)
    };

    keystore.set_read_failure(Some(KeyStoreError::AccessFailed("locked".to_string())));
    let bad_value = "synthetic-wrong-key-value-7Q";
    let misconfigured = open(MapEnvLookup::from_pairs([(
        AFDESK_VAULT_KEY_ENV,
        bad_value,
    )]));
    let refused = save(&misconfigured).expect_err("an unusable key setting");
    assert_eq!(refused, VaultError::VaultFileKeyInvalid);
    let shown = format!("{refused} {refused:?}");
    assert!(shown.contains(AFDESK_VAULT_KEY_ENV), "{shown}");
    assert!(shown.contains("서버를 다시 켜고 저장해 주세요"), "{shown}");
    for part in ["synthetic-wrong", "key-value", "7Q"] {
        assert!(!shown.contains(part), "{shown}");
    }
    assert_eq!(fs::read(&path).expect("read vault file"), on_disk);

    keystore.set_read_failure(None);
    let vault = open(MapEnvLookup::empty());
    vault.check_remember_available().expect("readable");
    let aside = dir.join("aside");
    fs::rename(&path, &aside).expect("move the file away");
    fs::create_dir(&path).expect("put a folder in its place");
    let refused = save(&vault).expect_err("a file that cannot be read");
    assert!(
        matches!(refused, VaultError::VaultFileUnreadable(_)),
        "{refused:?}"
    );
    let shown = refused.to_string();
    assert!(shown.contains(VAULT_FILE_NAME), "{shown}");
    assert!(shown.contains("다시 저장해 주세요"), "{shown}");
    assert!(!shown.contains("new-value"), "{shown}");
    fs::remove_dir(&path).expect("remove the folder");
    fs::rename(&aside, &path).expect("put the file back");
    save(&vault).expect("saved without a restart");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn undoing_a_rejected_write_restores_memory_and_disk_as_they_were() {
    let dir = temp_dir("undo-write");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let open = || {
        SecretVault::new_with_backends(
            Some(dir.clone()),
            keystore.clone(),
            Arc::new(MapEnvLookup::empty()),
        )
    };
    let on_disk = |key: &str| {
        let reopened = open();
        reopened.load_persisted().expect("load");
        read_value(&reopened, key)
    };
    let lock = |locked: bool| {
        keystore
            .set_read_failure(locked.then(|| KeyStoreError::AccessFailed("locked".to_string())));
    };
    save_known_secrets(&open());
    let [first, second, third, fourth] = SAVED_KEYS;
    let vault = open();
    let write = |key: &str, value: &str, mode: PersistenceMode| {
        vault
            .set_secret_with_undo(key, value, mode)
            .expect("write")
            .1
    };

    for mode in [PersistenceMode::MemoryOnly, PersistenceMode::Remember] {
        let undo = write(first, "rejected", mode);
        vault.undo_write(undo);
        assert_eq!(read_value(&vault, first), Some(format!("saved-{first}")));
        assert_eq!(on_disk(first), Some(format!("saved-{first}")));

        let undo = write("mcp.brand.new", "rejected", mode);
        vault.undo_write(undo);
        assert_eq!(read_value(&vault, "mcp.brand.new"), None);
        assert_eq!(on_disk("mcp.brand.new"), None);
    }

    write("mcp.run.token", "this-run", PersistenceMode::MemoryOnly);
    let undo = write("mcp.run.token", "rejected", PersistenceMode::Remember);
    vault.undo_write(undo);
    assert_eq!(
        read_value(&vault, "mcp.run.token").as_deref(),
        Some("this-run")
    );
    assert_eq!(on_disk("mcp.run.token"), None);

    let earlier = write(second, "rejected", PersistenceMode::MemoryOnly);
    write(second, "accepted", PersistenceMode::Remember);
    vault.undo_write(earlier);
    assert_eq!(read_value(&vault, second).as_deref(), Some("accepted"));
    assert_eq!(on_disk(second).as_deref(), Some("accepted"));

    lock(true);
    let vault = open();
    assert!(vault.load_persisted().is_err());
    let (_, undo) = vault
        .set_secret_with_undo(third, "rejected", PersistenceMode::MemoryOnly)
        .expect("memory only");
    lock(false);
    vault.check_vault_file().expect("unlocked while undoing");
    vault.undo_write(undo);
    assert_eq!(read_value(&vault, third), Some(format!("saved-{third}")));
    assert_eq!(on_disk(third), Some(format!("saved-{third}")));
    assert_eq!(on_disk(fourth), Some(format!("saved-{fourth}")));
    let _ = fs::remove_dir_all(&dir);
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

#[test]
fn compare_and_replace_is_atomic_and_falls_back_to_memory_on_disk_error() {
    let dir = std::env::temp_dir().join(format!(
        "af-vault-cas-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    let ks = Arc::new(InMemoryKeyStore::new());
    let env = Arc::new(MapEnvLookup::default());
    let vault = SecretVault::new_with_backends(Some(dir.clone()), ks, env);

    vault
        .set_secret("k.mem", "mem-v1", PersistenceMode::MemoryOnly)
        .expect("seed mem");
    assert!(matches!(
        vault
            .compare_and_replace_with_memory_fallback("k.mem", "wrong", "mem-v2")
            .expect("cas mismatch"),
        af_vault::vault::CompareReplaceOutcome::ConflictOrMissing
    ));
    assert_eq!(
        vault.get_secret("k.mem").as_deref().map(String::as_str),
        Some("mem-v1")
    );
    assert!(matches!(
        vault
            .compare_and_replace_with_memory_fallback("k.mem", "mem-v1", "mem-v2")
            .expect("cas match"),
        af_vault::vault::CompareReplaceOutcome::UpdatedMemory(_)
    ));
    assert_eq!(
        vault.get_secret("k.mem").as_deref().map(String::as_str),
        Some("mem-v2")
    );
    vault.delete_secret("k.mem").expect("delete mem");
    assert!(matches!(
        vault
            .compare_and_replace_with_memory_fallback("k.mem", "mem-v2", "ghost")
            .expect("cas deleted"),
        af_vault::vault::CompareReplaceOutcome::ConflictOrMissing
    ));
    assert!(vault.get_secret("k.mem").is_none());

    vault
        .set_secret("k.disk", "disk-v1", PersistenceMode::Remember)
        .expect("seed disk");
    assert!(matches!(
        vault
            .compare_and_replace_with_memory_fallback("k.disk", "disk-v1", "disk-v2")
            .expect("cas disk ok"),
        af_vault::vault::CompareReplaceOutcome::UpdatedPersisted(_)
    ));
    let path = vault.vault_path().expect("path").to_path_buf();
    fs::remove_file(&path).expect("rm file");
    fs::create_dir(&path).expect("block with dir");
    assert!(matches!(
        vault
            .compare_and_replace_with_memory_fallback("k.disk", "disk-v2", "disk-v3")
            .expect("cas disk fallback"),
        af_vault::vault::CompareReplaceOutcome::UpdatedMemoryFallback(_)
    ));
    assert_eq!(
        vault.get_secret("k.disk").as_deref().map(String::as_str),
        Some("disk-v3")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn secret_request_vault_encrypts_at_rest_enforces_aad_and_consumes_once() {
    use af_vault::secret_requests::{SECRET_REQUESTS_VAULT_FILE_NAME, SecretRequestSecret};

    let dir = temp_dir("sr-aead");
    let vault = SecretVault::new_with_backends(
        Some(dir.clone()),
        Arc::new(InMemoryKeyStore::new()),
        Arc::new(MapEnvLookup::empty()),
    );
    let key = "sr.0123456789abcdef01234567";
    let secret = "sk-test-secret-value-for-vault-aead";
    let outcome = vault
        .put_secret_request(
            key,
            SecretRequestSecret {
                value: af_vault::Zeroizing::new(secret.to_string()),
                session_id: "sess-1".to_string(),
                project_id: Some("proj-1".to_string()),
                request_id: "req-1".to_string(),
                field_name: "secret".to_string(),
                expires_at_ms: 2_000,
            },
            PersistenceMode::Remember,
            1_000,
        )
        .expect("put");
    assert!(matches!(
        outcome.storage,
        SecretStorageState::EncryptedOnDisk { .. }
    ));
    let path = dir.join(SECRET_REQUESTS_VAULT_FILE_NAME);
    let raw = fs::read_to_string(&path).expect("read encrypted file");
    assert!(!raw.contains(secret));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let wrong_proj = vault
        .consume_secret_request(key, "sess-1", Some("proj-2"), "req-1", 1_500)
        .expect("wrong proj");
    assert!(wrong_proj.is_none());

    let got = vault
        .consume_secret_request(key, "sess-1", Some("proj-1"), "req-1", 1_500)
        .expect("consume")
        .expect("present");
    assert_eq!(got.as_str(), secret);
    assert!(!path.exists());

    let again = vault
        .consume_secret_request(key, "sess-1", Some("proj-1"), "req-1", 1_500)
        .expect("replay");
    assert!(again.is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn secret_request_vault_falls_back_to_memory_when_keystore_unavailable() {
    use af_vault::secret_requests::{SECRET_REQUESTS_VAULT_FILE_NAME, SecretRequestSecret};

    let dir = temp_dir("sr-fallback");
    let vault = SecretVault::new_with_backends(
        Some(dir.clone()),
        Arc::new(UnavailableKeyStore),
        Arc::new(MapEnvLookup::empty()),
    );
    let key = "sr.abcdef0123456789abcdef01";
    let outcome = vault
        .put_secret_request(
            key,
            SecretRequestSecret {
                value: af_vault::Zeroizing::new("mem-only-secret".to_string()),
                session_id: "sess-m".to_string(),
                project_id: None,
                request_id: "req-m".to_string(),
                field_name: "secret".to_string(),
                expires_at_ms: 5_000,
            },
            PersistenceMode::Remember,
            1_000,
        )
        .expect("put fallback");
    assert!(matches!(
        outcome.storage,
        SecretStorageState::MemoryOnlyFallback { .. }
    ));
    assert!(!dir.join(SECRET_REQUESTS_VAULT_FILE_NAME).exists());
    let got = vault
        .consume_secret_request(key, "sess-m", None, "req-m", 2_000)
        .expect("consume")
        .expect("present");
    assert_eq!(got.as_str(), "mem-only-secret");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn secret_request_vault_redacts_debug_and_does_not_keep_value_on_disk_write_failure() {
    use af_vault::secret_requests::{SECRET_REQUESTS_VAULT_FILE_NAME, SecretRequestSecret};

    let dir = temp_dir("sr-write-fail");
    let secret = "sk-never-show-in-debug-or-memory-987654";
    let entry = SecretRequestSecret {
        value: af_vault::Zeroizing::new(secret.to_string()),
        session_id: "sess-f".to_string(),
        project_id: None,
        request_id: "req-f".to_string(),
        field_name: "secret".to_string(),
        expires_at_ms: 5_000,
    };
    let dbg = format!("{entry:?}");
    assert!(!dbg.contains(secret), "{dbg}");
    assert!(dbg.contains("[REDACTED]"), "{dbg}");

    fs::create_dir_all(dir.join(SECRET_REQUESTS_VAULT_FILE_NAME)).expect("block file with dir");
    let vault = SecretVault::new_with_backends(
        Some(dir.clone()),
        Arc::new(InMemoryKeyStore::new()),
        Arc::new(MapEnvLookup::empty()),
    );
    let key = "sr.11223344556677889900aabb";
    assert!(
        vault
            .put_secret_request(key, entry, PersistenceMode::Remember, 1_000)
            .is_err()
    );
    assert_eq!(
        vault
            .consume_secret_request(key, "sess-f", None, "req-f", 2_000)
            .expect("consume"),
        None
    );
    let _ = fs::remove_dir_all(&dir);
}
