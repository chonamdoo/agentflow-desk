use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use af_vault::keystore::{
    EnvLookup, InMemoryKeyStore, KeySource, KeyStoreBackendKind, KeyStoreError,
    KeystoreProbeStatus, MapEnvLookup, MasterKeyStore, ProcessEnvLookup, UnavailableKeyStore,
};
pub use af_vault::secret_requests::{
    SECRET_REQUEST_TTL_MS, SECRET_REQUESTS_AAD_PREFIX, SECRET_REQUESTS_VAULT_FILE_NAME,
    SecretRequestSecret, is_valid_secret_request_vault_key,
};
pub use af_vault::vault::{
    CompareReplaceOutcome, ForgottenSecret, PersistenceMode, SecretStorageState, SecretUndo,
    SecretVault, SecretWriteOutcome, VaultEntryMeta, VaultLoadReport, VaultWarning,
    VaultWarningCode,
};
pub use af_vault::{
    AFDESK_VAULT_KEY_ENV, VAULT_FILE_NAME, VAULT_KEYCHAIN_ACCOUNT, VAULT_KEYCHAIN_SERVICE,
    VaultError, Zeroizing, is_scrubbed_vault_env_key, scrub_vault_env_map, scrub_vault_env_std,
};

/// Server-scoped secret vault defaulting to memory-only with opt-in AEAD encrypted persistence.
pub struct ServerVault {
    inner: SecretVault,
}

impl ServerVault {
    /// Creates a server vault using an in-memory fake keystore under test harnesses and OS keyring in production.
    pub fn new_for_runtime(data_dir: Option<PathBuf>) -> Self {
        let use_fake_keystore = cfg!(any(test, feature = "test-support"))
            || std::env::var("AFDESK_TEST").as_deref() == Ok("1");
        let inner = if use_fake_keystore {
            SecretVault::new_with_backends(
                data_dir,
                Arc::new(InMemoryKeyStore::new()),
                Arc::new(ProcessEnvLookup),
            )
        } else {
            SecretVault::new_production(data_dir)
        };
        Self { inner }
    }

    /// Creates a server vault with explicit injectable keystore and env lookup backends.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_backends(
        data_dir: Option<PathBuf>,
        keystore: Arc<dyn MasterKeyStore>,
        env: Arc<dyn EnvLookup>,
    ) -> Self {
        Self {
            inner: SecretVault::new_with_backends(data_dir, keystore, env),
        }
    }

    /// Returns the encrypted vault file path if configured.
    pub fn vault_path(&self) -> Option<&Path> {
        self.inner.vault_path()
    }

    /// Loads previously persisted encrypted secrets if the vault file exists.
    pub fn load_persisted(&self) -> Result<VaultLoadReport, VaultError> {
        self.inner.load_persisted()
    }

    pub fn personal_cleanup_available(&self) -> bool {
        self.check_vault_file().is_ok()
    }

    pub fn check_vault_file(&self) -> Result<(), VaultError> {
        self.inner.check_vault_file()
    }

    pub fn check_remember_available(&self) -> Result<(), VaultError> {
        self.inner.check_remember_available()
    }

    /// Stores a secret in memory and persists encrypted only when `mode == PersistenceMode::Remember`.
    pub fn set_secret(
        &self,
        key: &str,
        value: &str,
        mode: PersistenceMode,
    ) -> Result<SecretWriteOutcome, VaultError> {
        self.inner.set_secret(key, value, mode)
    }

    pub fn is_persisted(&self, key: &str) -> bool {
        self.inner.is_persisted(key)
    }

    pub fn update_persisted(&self, key: &str, value: &str) -> Result<SecretUndo, VaultError> {
        self.inner.update_persisted(key, value)
    }

    pub fn replace_in_memory(&self, key: &str, value: &str) -> Result<SecretUndo, VaultError> {
        self.inner.replace_in_memory(key, value)
    }

    pub fn compare_and_replace_with_memory_fallback(
        &self,
        key: &str,
        expected: &str,
        value: &str,
    ) -> Result<CompareReplaceOutcome, VaultError> {
        self.inner
            .compare_and_replace_with_memory_fallback(key, expected, value)
    }

    pub fn forget_persisted(&self, key: &str) -> Result<Option<ForgottenSecret>, VaultError> {
        self.inner.forget_persisted(key)
    }

    pub fn restore_persisted(&self, forgotten: ForgottenSecret) -> Result<(), VaultError> {
        self.inner.restore_persisted(forgotten)
    }

    pub fn set_secret_with_undo(
        &self,
        key: &str,
        value: &str,
        mode: PersistenceMode,
    ) -> Result<(SecretWriteOutcome, SecretUndo), VaultError> {
        self.inner.set_secret_with_undo(key, value, mode)
    }

    pub fn undo_write(&self, undo: SecretUndo) {
        self.inner.undo_write(undo);
    }

    pub fn store_personal_grant(
        &self,
        id: &str,
        value: &str,
        remember: bool,
    ) -> Result<(), VaultError> {
        if remember && !self.personal_cleanup_available() {
            return Err(VaultError::DecryptionFailed);
        }
        self.inner
            .replace_protected(&format!("personal.{id}"), value, remember)
    }

    /// Retrieves a secret value by key from memory.
    pub fn get_secret(&self, key: &str) -> Option<Zeroizing<String>> {
        self.inner.get_secret(key)
    }

    /// Deletes a secret from memory and encrypted disk storage if persisted.
    pub fn delete_secret(&self, key: &str) -> Result<bool, VaultError> {
        self.inner.delete_secret(key)
    }

    /// Lists configured secret keys and persistence flags without exposing secret values.
    pub fn list_entries(&self) -> Vec<VaultEntryMeta> {
        self.inner.list_entries()
    }

    pub fn secret_requests_vault_path(&self) -> Option<&Path> {
        self.inner.secret_requests_vault_path()
    }

    pub fn load_secret_requests(&self, now_ms: u64) -> Result<usize, VaultError> {
        self.inner.load_secret_requests(now_ms)
    }

    pub fn put_secret_request(
        &self,
        key: &str,
        entry: SecretRequestSecret,
        mode: PersistenceMode,
        now_ms: u64,
    ) -> Result<SecretWriteOutcome, VaultError> {
        self.inner.put_secret_request(key, entry, mode, now_ms)
    }

    pub fn consume_secret_request(
        &self,
        key: &str,
        session_id: &str,
        project_id: Option<&str>,
        request_id: &str,
        now_ms: u64,
    ) -> Result<Option<Zeroizing<String>>, VaultError> {
        self.inner
            .consume_secret_request(key, session_id, project_id, request_id, now_ms)
    }

    pub fn delete_secret_request(&self, key: &str, now_ms: u64) -> Result<bool, VaultError> {
        self.inner.delete_secret_request(key, now_ms)
    }

    pub fn sweep_expired_secret_requests(&self, now_ms: u64) -> Result<usize, VaultError> {
        self.inner.sweep_expired_secret_requests(now_ms)
    }

    pub fn probe_os_keystore(&self) -> KeystoreProbeStatus {
        self.inner.probe_os_keystore()
    }
}

pub fn secret_request_vault_key(session_id: &str, request_id: &str, field_name: &str) -> String {
    let raw = format!("{session_id}:{request_id}:{field_name}");
    let digest = af_redact::sha256_hex(raw.as_bytes());
    format!("sr.{}", &digest[..24])
}

/// Strips `AFDESK_VAULT_KEY` from a `tokio::process::Command` child environment.
pub fn scrub_child_command_env(cmd: &mut tokio::process::Command) {
    cmd.env_remove(AFDESK_VAULT_KEY_ENV);
}

/// Strips `AFDESK_VAULT_KEY` from a `std::process::Command` child environment.
pub fn scrub_std_command_env(cmd: &mut std::process::Command) {
    af_vault::scrub_vault_env_std(cmd);
}
