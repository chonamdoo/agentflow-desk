use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::aead::{EncryptedVaultEnvelope, decrypt_envelope, encrypt_envelope};
use crate::keystore::{KeyStoreError, MasterKeyStore};
use crate::storage::{read_file_no_symlink, refuse_symlink, write_file_atomic_0600};
use crate::{VAULT_KEYCHAIN_SERVICE, VaultError, VaultMasterKey, is_valid_secret_key};

pub const KEY_FILE_NAME: &str = "direct-api-keys.vault";
pub const KEY_FILE_KEYCHAIN_ACCOUNT: &str = "direct-api-keys-master-key-v1";
const KEY_FILE_AAD_CONTEXT: &str = "desk.direct-api-keys.v1";

type Entries = BTreeMap<String, Zeroizing<String>>;

pub struct KeychainOnlyFile {
    path: PathBuf,
    keystore: Arc<dyn MasterKeyStore>,
}

fn keystore_error(err: KeyStoreError) -> VaultError {
    VaultError::ProtectedStorageUnavailable(err.to_string())
}

impl KeychainOnlyFile {
    pub fn new(data_dir: &Path, keystore: Arc<dyn MasterKeyStore>) -> Self {
        Self {
            path: data_dir.join(KEY_FILE_NAME),
            keystore,
        }
    }

    fn load_key(&self) -> Result<Option<VaultMasterKey>, VaultError> {
        self.keystore
            .load_master_key(VAULT_KEYCHAIN_SERVICE, KEY_FILE_KEYCHAIN_ACCOUNT)
            .map_err(keystore_error)
    }

    fn read_entries(&self) -> Result<(Entries, Option<VaultMasterKey>), VaultError> {
        let raw = read_file_no_symlink(&self.path)?;
        let key = self.load_key()?;
        let Some(raw) = raw else {
            return Ok((Entries::new(), key));
        };
        let key = key.ok_or_else(|| {
            VaultError::ProtectedStorageUnavailable(
                "master key for the existing key file is missing from the OS keychain".to_string(),
            )
        })?;
        let envelope: EncryptedVaultEnvelope = serde_json::from_slice(&raw)
            .map_err(|_| VaultError::InvalidEnvelope("key file is not a valid JSON envelope"))?;
        let plaintext = decrypt_envelope(&key, KEY_FILE_AAD_CONTEXT, &envelope)?;
        let decoded: BTreeMap<String, String> = serde_json::from_slice(&plaintext)
            .map_err(|_| VaultError::InvalidEnvelope("key file payload is invalid JSON"))?;
        if decoded.keys().any(|k| !is_valid_secret_key(k)) {
            return Err(VaultError::InvalidSecretKey);
        }
        let entries = decoded
            .into_iter()
            .map(|(k, v)| (k, Zeroizing::new(v)))
            .collect();
        Ok((entries, Some(key)))
    }

    fn write_entries(
        &self,
        entries: &Entries,
        key: Option<VaultMasterKey>,
    ) -> Result<(), VaultError> {
        if entries.is_empty() {
            refuse_symlink(&self.path)?;
            return match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(VaultError::IoFailure(err.to_string())),
            };
        }
        let key = match key {
            Some(key) => key,
            None => {
                let generated = VaultMasterKey::generate()?;
                self.keystore
                    .store_master_key(
                        VAULT_KEYCHAIN_SERVICE,
                        KEY_FILE_KEYCHAIN_ACCOUNT,
                        &generated,
                    )
                    .map_err(keystore_error)?;
                generated
            }
        };
        let plain: BTreeMap<&str, &str> = entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let payload = Zeroizing::new(
            serde_json::to_vec(&plain).map_err(|e| VaultError::IoFailure(e.to_string()))?,
        );
        let envelope = encrypt_envelope(&key, KEY_FILE_AAD_CONTEXT, &payload)?;
        let encoded = serde_json::to_vec_pretty(&envelope)
            .map_err(|e| VaultError::IoFailure(e.to_string()))?;
        write_file_atomic_0600(&self.path, &encoded)
    }

    pub fn names(&self) -> Result<Vec<String>, VaultError> {
        let (entries, _) = self.read_entries()?;
        Ok(entries.into_keys().collect())
    }

    pub fn contains(&self, name: &str) -> Result<bool, VaultError> {
        let (entries, _) = self.read_entries()?;
        Ok(entries.contains_key(name))
    }

    pub fn get(&self, name: &str) -> Result<Option<Zeroizing<String>>, VaultError> {
        let (mut entries, _) = self.read_entries()?;
        Ok(entries.remove(name))
    }

    pub fn put(&self, name: &str, value: &str) -> Result<Option<Zeroizing<String>>, VaultError> {
        if !is_valid_secret_key(name) {
            return Err(VaultError::InvalidSecretKey);
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(VaultError::EmptySecretValue);
        }
        let (mut entries, key) = self.read_entries()?;
        let previous = entries.insert(name.to_string(), Zeroizing::new(trimmed.to_string()));
        self.write_entries(&entries, key)?;
        Ok(previous)
    }

    pub fn remove(&self, name: &str) -> Result<Option<Zeroizing<String>>, VaultError> {
        if !is_valid_secret_key(name) {
            return Err(VaultError::InvalidSecretKey);
        }
        let (mut entries, key) = self.read_entries()?;
        let Some(previous) = entries.remove(name) else {
            return Ok(None);
        };
        self.write_entries(&entries, key)?;
        Ok(Some(previous))
    }

    pub fn restore(
        &self,
        name: &str,
        previous: Option<Zeroizing<String>>,
    ) -> Result<(), VaultError> {
        match previous {
            Some(value) => self.put(name, &value).map(|_| ()),
            None => self.remove(name).map(|_| ()),
        }
    }
}
