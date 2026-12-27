use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::aead::{EncryptedVaultEnvelope, decrypt_envelope, encrypt_envelope};
use crate::keystore::{KeySource, MasterKeyResolver};
use crate::storage::{read_file_no_symlink, refuse_symlink, write_file_atomic_0600};
use crate::vault::{
    PersistenceMode, SecretStorageState, SecretWriteOutcome, VaultWarning, VaultWarningCode,
};
use crate::{VaultError, VaultMasterKey};

pub const SECRET_REQUESTS_VAULT_FILE_NAME: &str = "secret-requests.enc.json";
pub const SECRET_REQUESTS_AAD_PREFIX: &str = "desk.vault.secret_requests.v1";
pub const SECRET_REQUEST_TTL_MS: u64 = 86_400_000;

#[derive(Clone, PartialEq, Eq)]
pub struct SecretRequestSecret {
    pub value: Zeroizing<String>,
    pub session_id: String,
    pub project_id: Option<String>,
    pub request_id: String,
    pub field_name: String,
    pub expires_at_ms: u64,
}

impl fmt::Debug for SecretRequestSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretRequestSecret")
            .field("value", &"[REDACTED]")
            .field("session_id", &self.session_id)
            .field("project_id", &self.project_id)
            .field("request_id", &self.request_id)
            .field("field_name", &self.field_name)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct PersistedSecretRequestPayload {
    value: String,
    #[zeroize(skip)]
    session_id: String,
    #[zeroize(skip)]
    project_id: Option<String>,
    #[zeroize(skip)]
    request_id: String,
    #[zeroize(skip)]
    field_name: String,
    #[zeroize(skip)]
    expires_at_ms: u64,
}

#[derive(Default)]
pub(crate) struct SecretRequestVaultState {
    memory: BTreeMap<String, SecretRequestSecret>,
    persisted: BTreeMap<String, EncryptedVaultEnvelope>,
    loaded: bool,
}

pub fn is_valid_secret_request_vault_key(key: &str) -> bool {
    let Some(hex) = key.strip_prefix("sr.") else {
        return false;
    };
    hex.len() == 24 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn aad_for_key(key: &str) -> String {
    format!("{SECRET_REQUESTS_AAD_PREFIX}|{key}")
}

fn encode_payload(entry: &SecretRequestSecret) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let payload = PersistedSecretRequestPayload {
        value: entry.value.as_str().to_string(),
        session_id: entry.session_id.clone(),
        project_id: entry.project_id.clone(),
        request_id: entry.request_id.clone(),
        field_name: entry.field_name.clone(),
        expires_at_ms: entry.expires_at_ms,
    };
    serde_json::to_vec(&payload)
        .map(Zeroizing::new)
        .map_err(|e| VaultError::IoFailure(e.to_string()))
}

fn decode_payload(bytes: &[u8]) -> Result<SecretRequestSecret, VaultError> {
    let mut payload: PersistedSecretRequestPayload = serde_json::from_slice(bytes)
        .map_err(|_| VaultError::InvalidEnvelope("decrypted secret request payload is invalid"))?;
    Ok(SecretRequestSecret {
        value: Zeroizing::new(std::mem::take(&mut payload.value)),
        session_id: std::mem::take(&mut payload.session_id),
        project_id: std::mem::take(&mut payload.project_id),
        request_id: std::mem::take(&mut payload.request_id),
        field_name: std::mem::take(&mut payload.field_name),
        expires_at_ms: payload.expires_at_ms,
    })
}

fn read_envelopes_file(
    path: &Path,
) -> Result<BTreeMap<String, EncryptedVaultEnvelope>, VaultError> {
    let Some(raw) = read_file_no_symlink(path)? else {
        return Ok(BTreeMap::new());
    };
    let map: BTreeMap<String, EncryptedVaultEnvelope> = serde_json::from_slice(&raw)
        .map_err(|_| VaultError::InvalidEnvelope("secret request vault file is not valid JSON"))?;
    if !map.keys().all(|k| is_valid_secret_request_vault_key(k)) {
        return Err(VaultError::InvalidSecretKey);
    }
    Ok(map)
}

fn write_envelopes_file(
    path: &Path,
    envelopes: &BTreeMap<String, EncryptedVaultEnvelope>,
) -> Result<(), VaultError> {
    if envelopes.is_empty() {
        refuse_symlink(path)?;
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(VaultError::IoFailure(err.to_string())),
        };
    }
    let encoded =
        serde_json::to_vec_pretty(envelopes).map_err(|e| VaultError::IoFailure(e.to_string()))?;
    write_file_atomic_0600(path, &encoded)
}

pub(crate) struct SecretRequestStore {
    path: Option<PathBuf>,
    state: Mutex<SecretRequestVaultState>,
}

impl SecretRequestStore {
    pub(crate) fn new(data_dir: Option<&Path>) -> Self {
        Self {
            path: data_dir.map(|dir| dir.join(SECRET_REQUESTS_VAULT_FILE_NAME)),
            state: Mutex::new(SecretRequestVaultState::default()),
        }
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn load_persisted(
        &self,
        resolver: &MasterKeyResolver,
        now_ms: u64,
    ) -> Result<usize, VaultError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded(&mut guard, resolver, now_ms)
    }

    fn ensure_loaded(
        &self,
        guard: &mut SecretRequestVaultState,
        resolver: &MasterKeyResolver,
        now_ms: u64,
    ) -> Result<usize, VaultError> {
        if guard.loaded {
            return Ok(guard.memory.len());
        }
        let Some(ref path) = self.path else {
            guard.loaded = true;
            return Ok(0);
        };
        let envelopes = read_envelopes_file(path)?;
        if envelopes.is_empty() {
            guard.loaded = true;
            return Ok(0);
        }
        let (master_key, _) = resolver.load_existing()?;
        let mut kept_envelopes = BTreeMap::new();
        let mut removed_any = false;
        for (key, env) in envelopes {
            let plain = decrypt_envelope(&master_key, &aad_for_key(&key), &env)?;
            let entry = decode_payload(&plain)?;
            if entry.expires_at_ms <= now_ms {
                removed_any = true;
                continue;
            }
            guard.memory.entry(key.clone()).or_insert(entry);
            kept_envelopes.insert(key, env);
        }
        if removed_any {
            write_envelopes_file(path, &kept_envelopes)?;
        }
        guard.persisted = kept_envelopes;
        guard.loaded = true;
        Ok(guard.memory.len())
    }

    pub(crate) fn put(
        &self,
        resolver: &MasterKeyResolver,
        key: &str,
        entry: SecretRequestSecret,
        mode: PersistenceMode,
        now_ms: u64,
    ) -> Result<SecretWriteOutcome, VaultError> {
        if !is_valid_secret_request_vault_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        if entry.value.is_empty() {
            return Err(VaultError::EmptySecretValue);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match mode {
            PersistenceMode::MemoryOnly => {
                guard.memory.retain(|_, v| v.expires_at_ms > now_ms);
                guard.memory.insert(key.to_string(), entry);
                Ok(SecretWriteOutcome {
                    storage: SecretStorageState::MemoryOnly,
                    warning: None,
                })
            }
            PersistenceMode::Remember => {
                let Some(ref path) = self.path else {
                    guard.memory.retain(|_, v| v.expires_at_ms > now_ms);
                    guard.memory.insert(key.to_string(), entry);
                    let warning = VaultWarning {
                        code: VaultWarningCode::NoDataDirConfigured,
                        message: "Vault data directory is not configured; secret request kept in memory only.".to_string(),
                    };
                    return Ok(SecretWriteOutcome {
                        storage: SecretStorageState::MemoryOnlyFallback {
                            warning: warning.clone(),
                        },
                        warning: Some(warning),
                    });
                };

                self.ensure_loaded(&mut guard, resolver, now_ms)?;

                let (master_key, backend): (VaultMasterKey, KeySource) = match resolver
                    .acquire_or_create()
                {
                    Ok(pair) => pair,
                    Err(VaultError::InvalidEnvKey(reason)) => {
                        guard.memory.retain(|_, v| v.expires_at_ms > now_ms);
                        guard.memory.insert(key.to_string(), entry);
                        let warning = VaultWarning {
                            code: VaultWarningCode::InvalidVaultKeyEnv,
                            message: format!(
                                "AFDESK_VAULT_KEY is invalid ({reason}); secret request kept in memory only."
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
                        guard.memory.retain(|_, v| v.expires_at_ms > now_ms);
                        guard.memory.insert(key.to_string(), entry);
                        let warning = VaultWarning {
                            code: VaultWarningCode::ProtectedStorageUnavailable,
                            message: format!(
                                "Protected OS key storage is unavailable ({reason}); secret request kept in memory only."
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

                let payload = encode_payload(&entry)?;
                let envelope = encrypt_envelope(&master_key, &aad_for_key(key), &payload)?;
                guard.memory.retain(|_, v| v.expires_at_ms > now_ms);
                let mut next_persisted = guard.persisted.clone();
                next_persisted.retain(|k, _| guard.memory.contains_key(k));
                next_persisted.insert(key.to_string(), envelope);
                write_envelopes_file(path, &next_persisted)?;
                guard.persisted = next_persisted;
                guard.memory.insert(key.to_string(), entry);
                guard.loaded = true;
                Ok(SecretWriteOutcome {
                    storage: SecretStorageState::EncryptedOnDisk { backend },
                    warning: None,
                })
            }
        }
    }

    pub(crate) fn consume(
        &self,
        resolver: &MasterKeyResolver,
        key: &str,
        session_id: &str,
        project_id: Option<&str>,
        request_id: &str,
        now_ms: u64,
    ) -> Result<Option<Zeroizing<String>>, VaultError> {
        if !is_valid_secret_request_vault_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.ensure_loaded(&mut guard, resolver, now_ms);
        let Some(existing) = guard.memory.get(key) else {
            return Ok(None);
        };
        if existing.expires_at_ms <= now_ms {
            guard.memory.remove(key);
            if guard.persisted.remove(key).is_some()
                && let Some(ref path) = self.path
            {
                let _ = write_envelopes_file(path, &guard.persisted);
            }
            return Ok(None);
        }
        if existing.session_id != session_id
            || existing.request_id != request_id
            || existing.project_id.as_deref() != project_id
        {
            return Ok(None);
        }
        let entry = guard.memory.remove(key);
        if guard.persisted.remove(key).is_some()
            && let Some(ref path) = self.path
        {
            write_envelopes_file(path, &guard.persisted)?;
        }
        Ok(entry.map(|item| item.value))
    }

    pub(crate) fn delete(
        &self,
        resolver: &MasterKeyResolver,
        key: &str,
        now_ms: u64,
    ) -> Result<bool, VaultError> {
        if !is_valid_secret_request_vault_key(key) {
            return Err(VaultError::InvalidSecretKey);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.ensure_loaded(&mut guard, resolver, now_ms);
        let removed_mem = guard.memory.remove(key).is_some();
        let removed_disk = guard.persisted.remove(key).is_some();
        if removed_disk && let Some(ref path) = self.path {
            write_envelopes_file(path, &guard.persisted)?;
        }
        Ok(removed_mem || removed_disk)
    }

    pub(crate) fn sweep_expired(
        &self,
        resolver: &MasterKeyResolver,
        now_ms: u64,
    ) -> Result<usize, VaultError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.ensure_loaded(&mut guard, resolver, now_ms);
        let before = guard.memory.len();
        guard.memory.retain(|_, v| v.expires_at_ms > now_ms);
        let removed = before.saturating_sub(guard.memory.len());
        let disk_before = guard.persisted.len();
        let active = &mut *guard;
        active
            .persisted
            .retain(|k, _| active.memory.contains_key(k));
        if active.persisted.len() != disk_before
            && let Some(ref path) = self.path
        {
            write_envelopes_file(path, &active.persisted)?;
        }
        Ok(removed)
    }
}
