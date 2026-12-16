use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use af_vault::keychain_file::{KEY_FILE_KEYCHAIN_ACCOUNT, KEY_FILE_NAME, KeychainOnlyFile};
use af_vault::keystore::{InMemoryKeyStore, KeyStoreError, MasterKeyStore, UnavailableKeyStore};
use af_vault::{VAULT_KEYCHAIN_ACCOUNT, VAULT_KEYCHAIN_SERVICE, VaultError, VaultMasterKey};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "af-vault-keychain-file-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

const NAME: &str = "provider.acct-1.apiKey";
const SECRET: &str = "synthetic-direct-key-7781";

#[test]
fn values_round_trip_through_disk_without_plaintext_or_caching() {
    let dir = temp_dir("roundtrip");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let first = KeychainOnlyFile::new(&dir, keystore.clone());
    assert_eq!(
        first.put(NAME, SECRET).expect("put").map(|v| v.to_string()),
        None
    );

    let raw = fs::read_to_string(dir.join(KEY_FILE_NAME)).expect("read file");
    assert!(!raw.contains(SECRET));
    assert!(!raw.contains(NAME));
    assert!(!dir.join("secrets.json").exists());

    let second = KeychainOnlyFile::new(&dir, keystore.clone());
    assert_eq!(
        second.get(NAME).expect("get").expect("value").as_str(),
        SECRET
    );
    assert!(second.contains(NAME).expect("contains"));

    let replaced = second.put(NAME, "synthetic-rotated-key-1").expect("rotate");
    assert_eq!(replaced.expect("previous").as_str(), SECRET);
    assert_eq!(
        first.get(NAME).expect("get").expect("value").as_str(),
        "synthetic-rotated-key-1"
    );

    let removed = first.remove(NAME).expect("remove");
    assert_eq!(
        removed.expect("previous").as_str(),
        "synthetic-rotated-key-1"
    );
    assert!(!second.contains(NAME).expect("contains"));
    assert!(first.remove(NAME).expect("remove absent").is_none());
}

#[cfg(unix)]
#[test]
fn key_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("perm");
    let file = KeychainOnlyFile::new(&dir, Arc::new(InMemoryKeyStore::new()));
    file.put(NAME, SECRET).expect("put");
    let mode = fs::metadata(dir.join(KEY_FILE_NAME))
        .expect("meta")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn master_key_uses_a_dedicated_keychain_account() {
    let dir = temp_dir("account");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let file = KeychainOnlyFile::new(&dir, keystore.clone());
    file.put(NAME, SECRET).expect("put");
    let (service, account) = keystore.last_identifier();
    assert_eq!(service.as_deref(), Some(VAULT_KEYCHAIN_SERVICE));
    assert_eq!(account.as_deref(), Some(KEY_FILE_KEYCHAIN_ACCOUNT));
    assert_ne!(KEY_FILE_KEYCHAIN_ACCOUNT, VAULT_KEYCHAIN_ACCOUNT);
    assert!(
        keystore
            .load_master_key(VAULT_KEYCHAIN_SERVICE, VAULT_KEYCHAIN_ACCOUNT)
            .expect("load shared account")
            .is_none()
    );
}

#[test]
fn without_a_keychain_nothing_is_written_and_no_fallback_exists() {
    let dir = temp_dir("nokeychain");
    let file = KeychainOnlyFile::new(&dir, Arc::new(UnavailableKeyStore));
    assert!(matches!(
        file.put(NAME, SECRET),
        Err(VaultError::ProtectedStorageUnavailable(_))
    ));
    assert!(file.contains(NAME).is_err());
    assert!(file.names().is_err());
    assert!(!dir.join(KEY_FILE_NAME).exists());
}

#[test]
fn keychain_write_failure_leaves_no_file() {
    let dir = temp_dir("keywrite");
    let keystore = Arc::new(InMemoryKeyStore::new());
    keystore.set_write_failure(Some(KeyStoreError::AccessFailed("denied".into())));
    let file = KeychainOnlyFile::new(&dir, keystore);
    assert!(file.put(NAME, SECRET).is_err());
    assert!(!dir.join(KEY_FILE_NAME).exists());
}

#[test]
fn existing_file_with_missing_or_failing_keychain_is_an_error_and_is_not_touched() {
    let dir = temp_dir("lostkey");
    let keystore = Arc::new(InMemoryKeyStore::new());
    KeychainOnlyFile::new(&dir, keystore.clone())
        .put(NAME, SECRET)
        .expect("put");
    let before = fs::read(dir.join(KEY_FILE_NAME)).expect("read");

    let fresh = Arc::new(InMemoryKeyStore::new());
    let lost = KeychainOnlyFile::new(&dir, fresh.clone());
    assert!(lost.contains(NAME).is_err());
    assert!(
        lost.put("provider.other.apiKey", "synthetic-other-key-1")
            .is_err()
    );
    assert!(lost.remove(NAME).is_err());
    assert_eq!(fresh.operation_counts().1, 0);
    assert_eq!(fs::read(dir.join(KEY_FILE_NAME)).expect("read"), before);

    keystore.set_read_failure(Some(KeyStoreError::AccessFailed("locked".into())));
    let locked = KeychainOnlyFile::new(&dir, keystore.clone());
    assert!(locked.get(NAME).is_err());
    assert!(locked.put(NAME, "synthetic-other-key-2").is_err());
    assert_eq!(fs::read(dir.join(KEY_FILE_NAME)).expect("read"), before);
}

#[test]
fn wrong_master_key_fails_to_decrypt_and_does_not_overwrite() {
    let dir = temp_dir("wrongkey");
    let keystore = Arc::new(InMemoryKeyStore::new());
    KeychainOnlyFile::new(&dir, keystore.clone())
        .put(NAME, SECRET)
        .expect("put");
    let before = fs::read(dir.join(KEY_FILE_NAME)).expect("read");

    keystore
        .store_master_key(
            VAULT_KEYCHAIN_SERVICE,
            KEY_FILE_KEYCHAIN_ACCOUNT,
            &VaultMasterKey::generate().expect("key"),
        )
        .expect("replace key");
    let file = KeychainOnlyFile::new(&dir, keystore);
    assert!(matches!(file.get(NAME), Err(VaultError::DecryptionFailed)));
    assert!(file.put(NAME, "synthetic-other-key-3").is_err());
    assert_eq!(fs::read(dir.join(KEY_FILE_NAME)).expect("read"), before);
}

#[test]
fn tampered_file_is_an_error_not_an_empty_store() {
    let dir = temp_dir("tamper");
    let keystore = Arc::new(InMemoryKeyStore::new());
    let file = KeychainOnlyFile::new(&dir, keystore);
    file.put(NAME, SECRET).expect("put");
    fs::write(dir.join(KEY_FILE_NAME), b"not json").expect("tamper");
    assert!(file.contains(NAME).is_err());
    assert!(file.put(NAME, SECRET).is_err());
}

#[cfg(unix)]
#[test]
fn symlinked_key_file_is_refused_for_reads_and_writes() {
    let dir = temp_dir("symlink");
    let decoy = dir.join("decoy");
    fs::write(&decoy, b"decoy-bytes").expect("decoy");
    std::os::unix::fs::symlink(&decoy, dir.join(KEY_FILE_NAME)).expect("symlink");
    let file = KeychainOnlyFile::new(&dir, Arc::new(InMemoryKeyStore::new()));
    assert!(file.get(NAME).is_err());
    assert!(file.put(NAME, SECRET).is_err());
    assert_eq!(fs::read(&decoy).expect("read"), b"decoy-bytes");
}

#[test]
fn restore_puts_back_or_removes_and_removing_the_last_entry_deletes_the_file() {
    let dir = temp_dir("restore");
    let file = KeychainOnlyFile::new(&dir, Arc::new(InMemoryKeyStore::new()));
    file.put(NAME, SECRET).expect("put");
    let previous = file.put(NAME, "synthetic-rotated-key-2").expect("rotate");
    file.restore(NAME, previous).expect("restore");
    assert_eq!(file.get(NAME).expect("get").expect("v").as_str(), SECRET);
    file.restore(NAME, None).expect("restore absent");
    assert!(!file.contains(NAME).expect("contains"));
    assert!(!dir.join(KEY_FILE_NAME).exists());
    file.put(NAME, SECRET)
        .expect("put again with the retained key");
    assert!(file.contains(NAME).expect("contains"));
}

#[test]
fn invalid_names_and_blank_values_are_rejected() {
    let dir = temp_dir("invalid");
    let file = KeychainOnlyFile::new(&dir, Arc::new(InMemoryKeyStore::new()));
    assert!(matches!(
        file.put("", SECRET),
        Err(VaultError::InvalidSecretKey)
    ));
    assert!(matches!(
        file.put(NAME, "   "),
        Err(VaultError::EmptySecretValue)
    ));
    assert!(!dir.join(KEY_FILE_NAME).exists());
}
