use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use thiserror::Error;

use crate::{
    AFDESK_VAULT_KEY_ENV, VAULT_KEYCHAIN_ACCOUNT, VAULT_KEYCHAIN_SERVICE, VaultError,
    VaultMasterKey, parse_master_key_str,
};

/// Identifies where the active vault master key was sourced from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    OsProtectedStorage,
    HeadlessEnvVar,
}

impl KeySource {
    /// Returns a stable machine-readable source identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OsProtectedStorage => "os_protected_storage",
            Self::HeadlessEnvVar => "headless_env_var",
        }
    }
}

/// Identifies the underlying master key storage backend implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStoreBackendKind {
    OsKeyring,
    InMemoryFake,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeystoreProbeStatus {
    Available,
    Locked,
    Unavailable,
    PlaintextEnvFallbackForbidden,
}

/// Errors returned by a `MasterKeyStore` implementation.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum KeyStoreError {
    #[error("OS protected key storage is unavailable: {0}")]
    Unavailable(String),
    #[error("OS protected key storage rejected the request: {0}")]
    AccessFailed(String),
    #[error("stored master key data is malformed: {0}")]
    MalformedStoredKey(String),
}

/// Abstraction over OS protected storage so tests use an in-memory fake keystore.
pub trait MasterKeyStore: Send + Sync {
    /// Loads the stored 32-byte master key if one exists for `(service, account)`.
    fn load_master_key(
        &self,
        service: &str,
        account: &str,
    ) -> Result<Option<VaultMasterKey>, KeyStoreError>;

    /// Persists the 32-byte master key under `(service, account)`.
    fn store_master_key(
        &self,
        service: &str,
        account: &str,
        key: &VaultMasterKey,
    ) -> Result<(), KeyStoreError>;

    /// Deletes the master key under `(service, account)` if present.
    fn delete_master_key(&self, service: &str, account: &str) -> Result<(), KeyStoreError>;

    /// Returns the backend kind for diagnostics.
    fn backend_kind(&self) -> KeyStoreBackendKind;
}

/// Environment lookup abstraction so headless `AFDESK_VAULT_KEY` tests stay race-free.
pub trait EnvLookup: Send + Sync {
    /// Returns the environment variable value if set.
    fn get_var(&self, name: &str) -> Option<String>;
}

/// Reads environment variables from the live OS process environment.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProcessEnvLookup;

impl EnvLookup for ProcessEnvLookup {
    fn get_var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// Deterministic in-memory environment map for unit and integration tests.
#[derive(Debug, Default)]
pub struct MapEnvLookup {
    vars: Mutex<BTreeMap<String, String>>,
}

impl MapEnvLookup {
    /// Creates an empty environment map.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Creates an environment map pre-populated with key-value pairs.
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut map = BTreeMap::new();
        for (k, v) in pairs {
            map.insert(k.into(), v.into());
        }
        Self {
            vars: Mutex::new(map),
        }
    }

    /// Sets or overrides a variable in the fake environment.
    pub fn set(&self, name: impl Into<String>, value: impl Into<String>) {
        let mut guard = self.vars.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(name.into(), value.into());
    }

    /// Removes a variable from the fake environment.
    pub fn remove(&self, name: &str) {
        let mut guard = self.vars.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(name);
    }
}

impl EnvLookup for MapEnvLookup {
    fn get_var(&self, name: &str) -> Option<String> {
        let guard = self.vars.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(name).cloned()
    }
}

#[derive(Debug, Default)]
struct FakeStoreInner {
    entries: BTreeMap<(String, String), VaultMasterKey>,
    fail_reads: Option<KeyStoreError>,
    fail_writes: Option<KeyStoreError>,
    read_count: u64,
    write_count: u64,
    delete_count: u64,
    last_service: Option<String>,
    last_account: Option<String>,
}

/// Fake in-memory keystore for automated tests; never touches host OS keychains.
#[derive(Debug, Default)]
pub struct InMemoryKeyStore {
    inner: Mutex<FakeStoreInner>,
}

impl InMemoryKeyStore {
    /// Creates an empty fake keystore.
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures read operations to fail with `err`.
    pub fn set_read_failure(&self, err: Option<KeyStoreError>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.fail_reads = err;
    }

    /// Configures write operations to fail with `err`.
    pub fn set_write_failure(&self, err: Option<KeyStoreError>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.fail_writes = err;
    }

    /// Returns total recorded `(reads, writes, deletes)`.
    pub fn operation_counts(&self) -> (u64, u64, u64) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (guard.read_count, guard.write_count, guard.delete_count)
    }

    /// Returns the last `(service, account)` pair passed into the keystore.
    pub fn last_identifier(&self) -> (Option<String>, Option<String>) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (guard.last_service.clone(), guard.last_account.clone())
    }
}

impl MasterKeyStore for InMemoryKeyStore {
    fn load_master_key(
        &self,
        service: &str,
        account: &str,
    ) -> Result<Option<VaultMasterKey>, KeyStoreError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.read_count += 1;
        guard.last_service = Some(service.to_string());
        guard.last_account = Some(account.to_string());
        if let Some(ref err) = guard.fail_reads {
            return Err(err.clone());
        }
        Ok(guard
            .entries
            .get(&(service.to_string(), account.to_string()))
            .cloned())
    }

    fn store_master_key(
        &self,
        service: &str,
        account: &str,
        key: &VaultMasterKey,
    ) -> Result<(), KeyStoreError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.write_count += 1;
        guard.last_service = Some(service.to_string());
        guard.last_account = Some(account.to_string());
        if let Some(ref err) = guard.fail_writes {
            return Err(err.clone());
        }
        guard
            .entries
            .insert((service.to_string(), account.to_string()), key.clone());
        Ok(())
    }

    fn delete_master_key(&self, service: &str, account: &str) -> Result<(), KeyStoreError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.delete_count += 1;
        guard.last_service = Some(service.to_string());
        guard.last_account = Some(account.to_string());
        guard
            .entries
            .remove(&(service.to_string(), account.to_string()));
        Ok(())
    }

    fn backend_kind(&self) -> KeyStoreBackendKind {
        KeyStoreBackendKind::InMemoryFake
    }
}

/// Keystore stub that always reports OS protected storage as unavailable.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableKeyStore;

impl MasterKeyStore for UnavailableKeyStore {
    fn load_master_key(
        &self,
        _service: &str,
        _account: &str,
    ) -> Result<Option<VaultMasterKey>, KeyStoreError> {
        Err(KeyStoreError::Unavailable(
            "no OS protected keyring available in this environment".to_string(),
        ))
    }

    fn store_master_key(
        &self,
        _service: &str,
        _account: &str,
        _key: &VaultMasterKey,
    ) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::Unavailable(
            "no OS protected keyring available in this environment".to_string(),
        ))
    }

    fn delete_master_key(&self, _service: &str, _account: &str) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::Unavailable(
            "no OS protected keyring available in this environment".to_string(),
        ))
    }

    fn backend_kind(&self) -> KeyStoreBackendKind {
        KeyStoreBackendKind::Unavailable
    }
}

/// Resolves the vault master key from OS protected storage first, then `AFDESK_VAULT_KEY`.
pub struct MasterKeyResolver {
    keystore: Arc<dyn MasterKeyStore>,
    env: Arc<dyn EnvLookup>,
}

impl MasterKeyResolver {
    /// Creates a resolver bound to `keystore` and `env`.
    pub fn new(keystore: Arc<dyn MasterKeyStore>, env: Arc<dyn EnvLookup>) -> Self {
        Self { keystore, env }
    }

    /// Loads an existing master key without generating a new one.
    pub fn load_existing(&self) -> Result<(VaultMasterKey, KeySource), VaultError> {
        match self
            .keystore
            .load_master_key(VAULT_KEYCHAIN_SERVICE, VAULT_KEYCHAIN_ACCOUNT)
        {
            Ok(Some(key)) => Ok((key, KeySource::OsProtectedStorage)),
            Ok(None) => self.load_from_env_or_err(
                "no master key stored in OS protected storage and AFDESK_VAULT_KEY is not set"
                    .to_string(),
            ),
            Err(os_err) => self.load_from_env_or_err(os_err.to_string()),
        }
    }

    /// Acquires an existing master key or generates and stores one in OS protected storage.
    pub fn acquire_or_create(&self) -> Result<(VaultMasterKey, KeySource), VaultError> {
        match self
            .keystore
            .load_master_key(VAULT_KEYCHAIN_SERVICE, VAULT_KEYCHAIN_ACCOUNT)
        {
            Ok(Some(existing)) => Ok((existing, KeySource::OsProtectedStorage)),
            Ok(None) => {
                let generated = VaultMasterKey::generate()?;
                match self.keystore.store_master_key(
                    VAULT_KEYCHAIN_SERVICE,
                    VAULT_KEYCHAIN_ACCOUNT,
                    &generated,
                ) {
                    Ok(()) => Ok((generated, KeySource::OsProtectedStorage)),
                    Err(store_err) => self.load_from_env_or_err(store_err.to_string()),
                }
            }
            Err(load_err) => self.load_from_env_or_err(load_err.to_string()),
        }
    }

    fn load_from_env_or_err(
        &self,
        os_reason: String,
    ) -> Result<(VaultMasterKey, KeySource), VaultError> {
        if let Some(raw) = self.env.get_var(AFDESK_VAULT_KEY_ENV) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let parsed = parse_master_key_str(trimmed)?;
                return Ok((parsed, KeySource::HeadlessEnvVar));
            }
        }
        Err(VaultError::ProtectedStorageUnavailable(os_reason))
    }

    pub fn probe_os_keystore(&self) -> KeystoreProbeStatus {
        let has_plaintext_env = self
            .env
            .get_var(AFDESK_VAULT_KEY_ENV)
            .is_some_and(|raw| !raw.trim().is_empty());
        match self
            .keystore
            .load_master_key(VAULT_KEYCHAIN_SERVICE, VAULT_KEYCHAIN_ACCOUNT)
        {
            Ok(_) => {
                if has_plaintext_env {
                    KeystoreProbeStatus::PlaintextEnvFallbackForbidden
                } else {
                    KeystoreProbeStatus::Available
                }
            }
            Err(_) if has_plaintext_env => KeystoreProbeStatus::PlaintextEnvFallbackForbidden,
            Err(KeyStoreError::AccessFailed(_)) => KeystoreProbeStatus::Locked,
            Err(KeyStoreError::Unavailable(_) | KeyStoreError::MalformedStoredKey(_)) => {
                KeystoreProbeStatus::Unavailable
            }
        }
    }
}
