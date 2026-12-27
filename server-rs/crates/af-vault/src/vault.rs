use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::aead::{EncryptedVaultEnvelope, decrypt_envelope, encrypt_envelope};
use crate::keystore::{
    EnvLookup, KeySource, KeystoreProbeStatus, MasterKeyResolver, MasterKeyStore, ProcessEnvLookup,
};
use crate::os_keystore::OsKeyringMasterKeyStore;
use crate::secret_requests::{SecretRequestSecret, SecretRequestStore};
use crate::storage::{read_file_no_symlink, refuse_symlink, write_file_atomic_0600};
use crate::{VAULT_FILE_NAME, VaultError, VaultMasterKey, is_valid_secret_key};

const VAULT_FILE_AAD_CONTEXT: &str = "desk.vault.secrets.v1";

/// Controls whether a secret stays in memory for this run or opts into encrypted persistence.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistenceMode {
    #[default]
    MemoryOnly,
    Remember,
}

/// Machine-readable warning code emitted when persistence falls back fail-closed to memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultWarningCode {
    ProtectedStorageUnavailable,
    InvalidVaultKeyEnv,
    NoDataDirConfigured,
}

/// Non-secret warning describing why a secret was kept in memory instead of persisted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultWarning {
    pub code: VaultWarningCode,
    pub message: String,
}

/// Storage state reported after writing a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretStorageState {
    MemoryOnly,
    EncryptedOnDisk { backend: KeySource },
    MemoryOnlyFallback { warning: VaultWarning },
}

/// Result of storing a secret in `SecretVault`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretWriteOutcome {
    pub storage: SecretStorageState,
    pub warning: Option<VaultWarning>,
}

/// Non-secret metadata for a configured vault entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultEntryMeta {
    pub key: String,
    pub persisted: bool,
}

/// Summary returned when loading an existing encrypted vault file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultLoadReport {
    pub loaded_count: usize,
    pub backend: Option<KeySource>,
}

impl VaultLoadReport {
    /// Returns an empty load report when no encrypted vault file exists.
    pub const fn empty() -> Self {
        Self {
            loaded_count: 0,
            backend: None,
        }
    }
}

pub struct ForgottenSecret {
    key: String,
    value: Zeroizing<String>,
    file_before: Option<Vec<u8>>,
    file_after: Option<Vec<u8>>,
}

type StoredSecrets = BTreeMap<String, Zeroizing<String>>;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum VaultFile {
    #[default]
    Unchecked,
    Unread,
    Read,
}

#[derive(Default)]
struct VaultState {
    memory: BTreeMap<String, Zeroizing<String>>,
    persisted: BTreeMap<String, Zeroizing<String>>,
    file: VaultFile,
    deleted_while_unread: BTreeSet<String>,
    revisions: BTreeMap<String, u64>,
    last_revision: u64,
}

pub struct SecretUndo {
    key: String,
    revision: u64,
    previous_revision: Option<u64>,
    previous_memory: Option<Zeroizing<String>>,
    disk: DiskBefore,
}

enum DiskBefore {
    Untouched,
    Held(Option<Zeroizing<String>>),
}

/// Thread-safe secret vault defaulting to memory-only with opt-in AEAD encrypted persistence.
pub struct SecretVault {
    vault_path: Option<PathBuf>,
    resolver: MasterKeyResolver,
    state: Mutex<VaultState>,
    secret_requests: SecretRequestStore,
}

pub enum CompareReplaceOutcome {
    UpdatedPersisted(SecretUndo),
    UpdatedMemory(SecretUndo),
    UpdatedMemoryFallback(SecretUndo),
    ConflictOrMissing,
}

impl std::fmt::Debug for CompareReplaceOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UpdatedPersisted(_) => f.write_str("UpdatedPersisted([REDACTED])"),
            Self::UpdatedMemory(_) => f.write_str("UpdatedMemory([REDACTED])"),
            Self::UpdatedMemoryFallback(_) => f.write_str("UpdatedMemoryFallback([REDACTED])"),
            Self::ConflictOrMissing => f.write_str("ConflictOrMissing"),
        }
    }
}

impl SecretVault {
    /// Creates a production vault backed by OS protected storage and optional `AFDESK_VAULT_KEY`.
    pub fn new_production(data_dir: Option<PathBuf>) -> Self {
        Self::new_with_backends(
            data_dir,
            Arc::new(OsKeyringMasterKeyStore::new()),
            Arc::new(ProcessEnvLookup),
        )
    }

    /// Creates a vault with injectable keystore and environment lookup backends for testing.
    pub fn new_with_backends(
        data_dir: Option<PathBuf>,
        keystore: Arc<dyn MasterKeyStore>,
        env: Arc<dyn EnvLookup>,
    ) -> Self {
        let secret_requests = SecretRequestStore::new(data_dir.as_deref());
        let vault_path = data_dir.map(|dir| dir.join(VAULT_FILE_NAME));
        Self {
            vault_path,
            resolver: MasterKeyResolver::new(keystore, env),
            state: Mutex::new(VaultState::default()),
            secret_requests,
        }
    }

    pub fn secret_requests_vault_path(&self) -> Option<&Path> {
        self.secret_requests.path()
    }

    pub fn load_secret_requests(&self, now_ms: u64) -> Result<usize, VaultError> {
        self.secret_requests.load_persisted(&self.resolver, now_ms)
    }

    pub fn put_secret_request(
        &self,
        key: &str,
        entry: SecretRequestSecret,
        mode: PersistenceMode,
        now_ms: u64,
    ) -> Result<SecretWriteOutcome, VaultError> {
        self.secret_requests
            .put(&self.resolver, key, entry, mode, now_ms)
    }

    pub fn consume_secret_request(
        &self,
        key: &str,
        session_id: &str,
        project_id: Option<&str>,
        request_id: &str,
        now_ms: u64,
    ) -> Result<Option<Zeroizing<String>>, VaultError> {
        self.secret_requests.consume(
            &self.resolver,
            key,
            session_id,
            project_id,
            request_id,
            now_ms,
        )
    }

    pub fn delete_secret_request(&self, key: &str, now_ms: u64) -> Result<bool, VaultError> {
        self.secret_requests.delete(&self.resolver, key, now_ms)
    }

    pub fn sweep_expired_secret_requests(&self, now_ms: u64) -> Result<usize, VaultError> {
        self.secret_requests.sweep_expired(&self.resolver, now_ms)
    }

    /// Returns the encrypted vault file path if a data directory was configured.
    pub fn vault_path(&self) -> Option<&Path> {
        self.vault_path.as_deref()
    }

    /// Hydrates secrets from an existing encrypted vault file without touching the keystore if absent.
    pub fn load_persisted(&self) -> Result<VaultLoadReport, VaultError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.read_vault_file(&mut guard)
    }

    pub fn check_vault_file(&self) -> Result<(), VaultError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.require_vault_file_read(&mut guard)
    }

    fn require_vault_file_read(&self, state: &mut VaultState) -> Result<(), VaultError> {
        if state.file == VaultFile::Read {
            return Ok(());
        }
        match self.read_vault_file(state) {
            Ok(_) => Ok(()),
            Err(error) => Err(unreadable_file(error)),
        }
    }

    pub fn check_remember_available(&self) -> Result<(), VaultError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.current_file_key(&mut guard).map(|_| ())
    }

    fn current_file_key(
        &self,
        state: &mut VaultState,
    ) -> Result<Option<(VaultMasterKey, KeySource)>, VaultError> {
        self.require_vault_file_read(state)?;
        let Some(ref path) = self.vault_path else {
            return Ok(None);
        };
        let found = self.decrypt_vault_file(path).map_err(unreadable_file)?;
        Ok(found.map(|(_, master_key, backend)| (master_key, backend)))
    }

    fn read_vault_file(&self, state: &mut VaultState) -> Result<VaultLoadReport, VaultError> {
        state.file = VaultFile::Unread;
        let mut report = VaultLoadReport::empty();
        if let Some(ref path) = self.vault_path
            && let Some((mut stored, _, backend)) = self.decrypt_vault_file(path)?
        {
            let stored_count = stored.len();
            stored.retain(|key, _| !state.deleted_while_unread.contains(key));
            if stored.len() != stored_count {
                self.flush_persisted_map(path, &stored)?;
            }
            report = VaultLoadReport {
                loaded_count: stored.len(),
                backend: Some(backend),
            };
            for (key, value) in stored {
                state
                    .memory
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
                state.persisted.insert(key, value);
            }
        }
        state.file = VaultFile::Read;
        state.deleted_while_unread.clear();
        Ok(report)
    }

    fn decrypt_vault_file(
        &self,
        path: &Path,
    ) -> Result<Option<(StoredSecrets, VaultMasterKey, KeySource)>, VaultError> {
        let Some(raw) = read_file_no_symlink(path)? else {
            return Ok(None);
        };
        let envelope: EncryptedVaultEnvelope = serde_json::from_slice(&raw)
            .map_err(|_| VaultError::InvalidEnvelope("vault file is not a valid JSON envelope"))?;
        let (master_key, backend) = self.resolver.load_existing()?;
        let plaintext = decrypt_envelope(&master_key, VAULT_FILE_AAD_CONTEXT, &envelope)?;
        let decoded: BTreeMap<String, String> = serde_json::from_slice(&plaintext)
            .map_err(|_| VaultError::InvalidEnvelope("decrypted vault payload is invalid JSON"))?;
        let stored = decoded
            .into_iter()
            .map(|(key, value)| (key, Zeroizing::new(value)))
            .collect::<BTreeMap<_, _>>();
        if !stored.keys().all(|key| is_valid_secret_key(key)) {
            return Err(VaultError::InvalidSecretKey);
        }
        Ok(Some((stored, master_key, backend)))
    }

    /// Stores a secret in memory and persists it encrypted only when `mode == PersistenceMode::Remember`.
    pub fn set_secret(
        &self,
        key: &str,
        value: &str,
        mode: PersistenceMode,
    ) -> Result<SecretWriteOutcome, VaultError> {
        self.set_secret_with_undo(key, value, mode)
            .map(|(outcome, _)| outcome)
    }

    pub fn set_secret_with_undo(
        &self,
        key: &str,
        value: &str,
        mode: PersistenceMode,
    ) -> Result<(SecretWriteOutcome, SecretUndo), VaultError> {
        if !is_valid_secret_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(VaultError::EmptySecretValue);
        }

        let secret_val = Zeroizing::new(trimmed.to_string());
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let file_key = match mode {
            PersistenceMode::Remember => self.current_file_key(&mut guard)?,
            PersistenceMode::MemoryOnly => {
                let _ = self.require_vault_file_read(&mut guard);
                None
            }
        };
        let previous_memory = guard.memory.get(key).cloned();
        let previous_disk = guard.persisted.get(key).cloned();
        let outcome = self.write_secret(&mut guard, key, secret_val, mode, file_key)?;
        let undo = record_undo(&mut guard, key, previous_memory, previous_disk);
        Ok((outcome, undo))
    }

    pub fn undo_write(&self, undo: SecretUndo) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.revisions.get(&undo.key) != Some(&undo.revision) {
            return;
        }
        if let DiskBefore::Held(previous) = undo.disk {
            match previous {
                Some(value) => guard.persisted.insert(undo.key.clone(), value),
                None => guard.persisted.remove(&undo.key),
            };
            if let Some(ref path) = self.vault_path {
                let _ = self.flush_persisted_map(path, &guard.persisted);
            }
        }
        match undo
            .previous_memory
            .or_else(|| guard.persisted.get(&undo.key).cloned())
        {
            Some(value) => guard.memory.insert(undo.key.clone(), value),
            None => guard.memory.remove(&undo.key),
        };
        match undo.previous_revision {
            Some(revision) => guard.revisions.insert(undo.key, revision),
            None => guard.revisions.remove(&undo.key),
        };
    }

    fn write_secret(
        &self,
        guard: &mut VaultState,
        key: &str,
        secret_val: Zeroizing<String>,
        mode: PersistenceMode,
        file_key: Option<(VaultMasterKey, KeySource)>,
    ) -> Result<SecretWriteOutcome, VaultError> {
        guard.memory.insert(key.to_string(), secret_val.clone());

        match mode {
            PersistenceMode::MemoryOnly => {
                if guard.persisted.remove(key).is_some()
                    && let Some(ref path) = self.vault_path
                {
                    let _ = self.flush_persisted_map(path, &guard.persisted);
                }
                Ok(SecretWriteOutcome {
                    storage: SecretStorageState::MemoryOnly,
                    warning: None,
                })
            }
            PersistenceMode::Remember => {
                let Some(ref path) = self.vault_path else {
                    let warning = VaultWarning {
                        code: VaultWarningCode::NoDataDirConfigured,
                        message: "Vault data directory is not configured; secret kept in memory for this run only.".to_string(),
                    };
                    return Ok(SecretWriteOutcome {
                        storage: SecretStorageState::MemoryOnlyFallback {
                            warning: warning.clone(),
                        },
                        warning: Some(warning),
                    });
                };

                let key_for_write = file_key.map_or_else(|| self.resolver.acquire_or_create(), Ok);
                let (master_key, backend) = match key_for_write {
                    Ok(pair) => pair,
                    Err(VaultError::InvalidEnvKey(reason)) => {
                        let warning = VaultWarning {
                            code: VaultWarningCode::InvalidVaultKeyEnv,
                            message: format!(
                                "AFDESK_VAULT_KEY is invalid ({reason}); secret kept in memory for this run only without writing plaintext to disk."
                            ),
                        };
                        return Ok(SecretWriteOutcome {
                            storage: SecretStorageState::MemoryOnlyFallback {
                                warning: warning.clone(),
                            },
                            warning: Some(warning),
                        });
                    }
                    Err(VaultError::ProtectedStorageUnavailable(reason)) => {
                        let warning = VaultWarning {
                            code: VaultWarningCode::ProtectedStorageUnavailable,
                            message: format!(
                                "Protected OS key storage is unavailable ({reason}) and AFDESK_VAULT_KEY is not set; secret kept in memory for this run only without writing plaintext to disk."
                            ),
                        };
                        return Ok(SecretWriteOutcome {
                            storage: SecretStorageState::MemoryOnlyFallback {
                                warning: warning.clone(),
                            },
                            warning: Some(warning),
                        });
                    }
                    Err(other) => return Err(other),
                };

                let mut next_persisted = guard.persisted.clone();
                next_persisted.insert(key.to_string(), secret_val);
                write_encrypted_map(path, &master_key, &next_persisted)?;
                guard.persisted = next_persisted;
                Ok(SecretWriteOutcome {
                    storage: SecretStorageState::EncryptedOnDisk { backend },
                    warning: None,
                })
            }
        }
    }

    pub fn is_persisted(&self, key: &str) -> bool {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.persisted.contains_key(key)
    }

    pub fn update_persisted(&self, key: &str, value: &str) -> Result<SecretUndo, VaultError> {
        if !is_valid_secret_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(VaultError::EmptySecretValue);
        }
        let path = self
            .vault_path
            .as_ref()
            .ok_or_else(|| VaultError::ProtectedStorageUnavailable("Missing directory".into()))?;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.persisted.contains_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let master_key = match self.current_file_key(&mut guard)? {
            Some((master_key, _)) => master_key,
            None => self.resolver.load_existing()?.0,
        };
        let value = Zeroizing::new(trimmed.to_string());
        let previous_memory = guard.memory.get(key).cloned();
        let previous_disk = guard.persisted.get(key).cloned();
        let mut next = guard.persisted.clone();
        next.insert(key.to_string(), value.clone());
        write_encrypted_map(path, &master_key, &next)?;
        guard.persisted = next;
        guard.memory.insert(key.to_string(), value);
        Ok(record_undo(&mut guard, key, previous_memory, previous_disk))
    }

    pub fn replace_in_memory(&self, key: &str, value: &str) -> Result<SecretUndo, VaultError> {
        if !is_valid_secret_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(VaultError::EmptySecretValue);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let previous_memory = guard.memory.get(key).cloned();
        let previous_disk = guard.persisted.get(key).cloned();
        guard
            .memory
            .insert(key.to_string(), Zeroizing::new(trimmed.to_string()));
        Ok(record_undo(&mut guard, key, previous_memory, previous_disk))
    }

    pub fn compare_and_replace_with_memory_fallback(
        &self,
        key: &str,
        expected: &str,
        value: &str,
    ) -> Result<CompareReplaceOutcome, VaultError> {
        if !is_valid_secret_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(VaultError::EmptySecretValue);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.memory.get(key).map(|v| v.as_str()) != Some(expected) {
            return Ok(CompareReplaceOutcome::ConflictOrMissing);
        }
        let next_value = Zeroizing::new(trimmed.to_string());
        let previous_memory = guard.memory.get(key).cloned();
        let previous_disk = guard.persisted.get(key).cloned();
        if guard.persisted.contains_key(key) {
            let persisted_result = (|| -> Result<(), VaultError> {
                let path = self.vault_path.as_ref().ok_or_else(|| {
                    VaultError::ProtectedStorageUnavailable("Missing directory".into())
                })?;
                let master_key = match self.current_file_key(&mut guard)? {
                    Some((master_key, _)) => master_key,
                    None => self.resolver.load_existing()?.0,
                };
                let mut next = guard.persisted.clone();
                next.insert(key.to_string(), next_value.clone());
                write_encrypted_map(path, &master_key, &next)?;
                guard.persisted = next;
                Ok(())
            })();
            guard.memory.insert(key.to_string(), next_value);
            let undo = record_undo(&mut guard, key, previous_memory, previous_disk);
            return if persisted_result.is_ok() {
                Ok(CompareReplaceOutcome::UpdatedPersisted(undo))
            } else {
                Ok(CompareReplaceOutcome::UpdatedMemoryFallback(undo))
            };
        }
        guard.memory.insert(key.to_string(), next_value);
        let undo = record_undo(&mut guard, key, previous_memory, previous_disk);
        Ok(CompareReplaceOutcome::UpdatedMemory(undo))
    }

    pub fn forget_persisted(&self, key: &str) -> Result<Option<ForgottenSecret>, VaultError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = guard.persisted.clone();
        let Some(value) = next.remove(key) else {
            return Ok(None);
        };
        let mut file_before = None;
        let mut file_after = None;
        if let Some(ref path) = self.vault_path {
            file_before = read_file_no_symlink(path)?;
            self.flush_persisted_map(path, &next)?;
            file_after = read_file_no_symlink(path).ok().flatten();
        }
        guard.persisted = next;
        Ok(Some(ForgottenSecret {
            key: key.to_string(),
            value,
            file_before,
            file_after,
        }))
    }

    pub fn restore_persisted(&self, forgotten: ForgottenSecret) -> Result<(), VaultError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.persisted.contains_key(&forgotten.key) {
            return Ok(());
        }
        guard.persisted.insert(forgotten.key, forgotten.value);
        let Some(ref path) = self.vault_path else {
            return Ok(());
        };
        match forgotten.file_before {
            Some(before) if read_file_no_symlink(path)? == forgotten.file_after => {
                write_file_atomic_0600(path, &before)
            }
            _ => self.flush_persisted_map(path, &guard.persisted),
        }
    }

    pub fn replace_protected(
        &self,
        key: &str,
        value: &str,
        remember: bool,
    ) -> Result<(), VaultError> {
        if !is_valid_secret_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        if value.trim().is_empty() {
            return Err(VaultError::EmptySecretValue);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let value = Zeroizing::new(value.to_owned());
        if remember {
            let path = self.vault_path.as_ref().ok_or_else(|| {
                VaultError::ProtectedStorageUnavailable("Missing directory".into())
            })?;
            let (master, backend) = if path
                .try_exists()
                .map_err(|e| VaultError::IoFailure(e.to_string()))?
            {
                let existing = self.resolver.load_existing()?;
                let raw = read_file_no_symlink(path)?.ok_or(VaultError::DecryptionFailed)?;
                let envelope: EncryptedVaultEnvelope =
                    serde_json::from_slice(&raw).map_err(|_| VaultError::DecryptionFailed)?;
                let decrypted = decrypt_envelope(&existing.0, VAULT_FILE_AAD_CONTEXT, &envelope)?;
                let stored: BTreeMap<String, String> =
                    serde_json::from_slice(&decrypted).map_err(|_| VaultError::DecryptionFailed)?;
                let stored = stored
                    .into_iter()
                    .map(|(key, value)| (key, Zeroizing::new(value)))
                    .collect::<BTreeMap<_, _>>();
                if stored != guard.persisted {
                    return Err(VaultError::DecryptionFailed);
                }
                existing
            } else {
                self.resolver.acquire_or_create()?
            };
            if backend != KeySource::OsProtectedStorage {
                return Err(VaultError::ProtectedStorageUnavailable(
                    "Protected storage required".into(),
                ));
            }
            let mut next = guard.persisted.clone();
            next.insert(key.to_owned(), value.clone());
            write_encrypted_map(path, &master, &next)?;
            guard.persisted = next;
            guard.file = VaultFile::Read;
        } else if guard.persisted.contains_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        guard.memory.insert(key.to_owned(), value);
        Ok(())
    }

    /// Retrieves a secret value by key from the vault.
    pub fn get_secret(&self, key: &str) -> Option<Zeroizing<String>> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.memory.get(key).cloned()
    }

    /// Removes a secret from memory and, if persisted, updates or removes the encrypted vault file.
    pub fn delete_secret(&self, key: &str) -> Result<bool, VaultError> {
        if !is_valid_secret_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.require_vault_file_read(&mut guard).is_err() {
            guard.deleted_while_unread.insert(key.to_string());
        }
        guard.revisions.remove(key);
        let removed_mem = guard.memory.remove(key).is_some();
        let Some(value) = guard.persisted.remove(key) else {
            return Ok(removed_mem);
        };
        if let Some(ref path) = self.vault_path
            && let Err(error) = self.flush_persisted_map(path, &guard.persisted)
        {
            guard.persisted.insert(key.to_owned(), value);
            return Err(error);
        }
        Ok(true)
    }

    /// Lists configured secret keys and whether each is persisted in encrypted storage.
    pub fn list_entries(&self) -> Vec<VaultEntryMeta> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .memory
            .keys()
            .map(|k| VaultEntryMeta {
                key: k.clone(),
                persisted: guard.persisted.contains_key(k),
            })
            .collect()
    }

    pub fn probe_os_keystore(&self) -> KeystoreProbeStatus {
        self.resolver.probe_os_keystore()
    }

    fn flush_persisted_map(
        &self,
        path: &Path,
        persisted: &BTreeMap<String, Zeroizing<String>>,
    ) -> Result<(), VaultError> {
        if persisted.is_empty() {
            refuse_symlink(path)?;
            match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(VaultError::IoFailure(err.to_string())),
            }
        } else {
            let (master_key, _) = self.resolver.load_existing()?;
            write_encrypted_map(path, &master_key, persisted)
        }
    }
}

fn record_undo(
    state: &mut VaultState,
    key: &str,
    previous_memory: Option<Zeroizing<String>>,
    previous_disk: Option<Zeroizing<String>>,
) -> SecretUndo {
    let disk = if state.persisted.get(key) == previous_disk.as_ref() {
        DiskBefore::Untouched
    } else {
        DiskBefore::Held(previous_disk)
    };
    state.last_revision += 1;
    let revision = state.last_revision;
    SecretUndo {
        key: key.to_string(),
        revision,
        previous_revision: state.revisions.insert(key.to_string(), revision),
        previous_memory,
        disk,
    }
}

fn unreadable_file(error: VaultError) -> VaultError {
    match error {
        VaultError::IoFailure(detail) => VaultError::VaultFileUnreadable(detail),
        VaultError::InvalidEnvKey(_) => VaultError::VaultFileKeyInvalid,
        VaultError::ProtectedStorageUnavailable(_) => VaultError::VaultFileLocked,
        _ => VaultError::VaultFileDamaged,
    }
}

fn write_encrypted_map(
    path: &Path,
    master_key: &crate::VaultMasterKey,
    persisted: &BTreeMap<String, Zeroizing<String>>,
) -> Result<(), VaultError> {
    let plain_map: BTreeMap<&str, &str> = persisted
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let payload = Zeroizing::new(
        serde_json::to_vec(&plain_map).map_err(|e| VaultError::IoFailure(e.to_string()))?,
    );
    let envelope = encrypt_envelope(master_key, VAULT_FILE_AAD_CONTEXT, &payload)?;
    let encoded =
        serde_json::to_vec_pretty(&envelope).map_err(|e| VaultError::IoFailure(e.to_string()))?;
    write_file_atomic_0600(path, &encoded)
}
