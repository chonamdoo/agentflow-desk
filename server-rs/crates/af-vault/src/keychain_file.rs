use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use zeroize::Zeroizing;

use crate::aead::{EncryptedVaultEnvelope, decrypt_envelope, encrypt_envelope};
use crate::keystore::{KeyStoreError, MasterKeyStore};
use crate::storage::{read_file_no_symlink, refuse_symlink, write_file_atomic_0600};
use crate::{VAULT_KEYCHAIN_SERVICE, VaultError, VaultMasterKey, is_valid_secret_key};

pub const KEY_FILE_NAME: &str = "direct-api-keys.vault";
pub const KEY_FILE_KEYCHAIN_ACCOUNT: &str = "direct-api-keys-master-key-v1";
const KEY_FILE_AAD_CONTEXT: &str = "desk.direct-api-keys.v1";

#[derive(Clone, PartialEq, Eq)]
pub struct KeyEntry {
    pub value: Zeroizing<String>,
    pub registration: String,
}

#[derive(Serialize)]
struct StoredEntryRef<'a> {
    value: &'a str,
    registration: &'a str,
}

struct StoredEntry {
    value: Zeroizing<String>,
    registration: String,
}

struct StoredEntryVisitor;

impl<'de> Visitor<'de> for StoredEntryVisitor {
    type Value = StoredEntry;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a key string or a key entry object")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<StoredEntry, E> {
        Ok(StoredEntry {
            value: Zeroizing::new(value.to_string()),
            registration: String::new(),
        })
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StoredEntry, A::Error> {
        let mut value: Option<Zeroizing<String>> = None;
        let mut registration: Option<String> = None;
        while let Some(field) = map.next_key::<String>()? {
            match field.as_str() {
                "value" => value = Some(Zeroizing::new(map.next_value::<String>()?)),
                "registration" => registration = Some(map.next_value::<String>()?),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(StoredEntry {
            value: value.ok_or_else(|| de::Error::missing_field("value"))?,
            registration: registration.unwrap_or_default(),
        })
    }
}

impl<'de> Deserialize<'de> for StoredEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StoredEntryVisitor)
    }
}

type Entries = BTreeMap<String, KeyEntry>;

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
        let Some(raw) = read_file_no_symlink(&self.path)? else {
            return Ok((Entries::new(), None));
        };
        let key = self.load_key()?.ok_or_else(|| {
            VaultError::ProtectedStorageUnavailable(
                "master key for the existing key file is missing from the OS keychain".to_string(),
            )
        })?;
        let envelope: EncryptedVaultEnvelope = serde_json::from_slice(&raw)
            .map_err(|_| VaultError::InvalidEnvelope("key file is not a valid JSON envelope"))?;
        let plaintext = decrypt_envelope(&key, KEY_FILE_AAD_CONTEXT, &envelope)?;
        let decoded: BTreeMap<String, StoredEntry> = serde_json::from_slice(&plaintext)
            .map_err(|_| VaultError::InvalidEnvelope("key file payload is invalid JSON"))?;
        if decoded.keys().any(|k| !is_valid_secret_key(k)) {
            return Err(VaultError::InvalidSecretKey);
        }
        let entries = decoded
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    KeyEntry {
                        value: v.value,
                        registration: v.registration,
                    },
                )
            })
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
            None => match self.load_key()? {
                Some(existing) => existing,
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
            },
        };
        let plain: BTreeMap<&str, StoredEntryRef<'_>> = entries
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str(),
                    StoredEntryRef {
                        value: v.value.as_str(),
                        registration: v.registration.as_str(),
                    },
                )
            })
            .collect();
        let payload = Zeroizing::new(
            serde_json::to_vec(&plain).map_err(|e| VaultError::IoFailure(e.to_string()))?,
        );
        let envelope = encrypt_envelope(&key, KEY_FILE_AAD_CONTEXT, &payload)?;
        let encoded = serde_json::to_vec_pretty(&envelope)
            .map_err(|e| VaultError::IoFailure(e.to_string()))?;
        write_file_atomic_0600(&self.path, &encoded)
    }

    pub fn registrations(&self) -> Result<BTreeMap<String, String>, VaultError> {
        let (entries, _) = self.read_entries()?;
        Ok(entries
            .into_iter()
            .map(|(name, entry)| (name, entry.registration))
            .collect())
    }

    pub fn get(&self, name: &str) -> Result<Option<KeyEntry>, VaultError> {
        let (mut entries, _) = self.read_entries()?;
        Ok(entries.remove(name))
    }

    pub fn put(
        &self,
        name: &str,
        value: &str,
        registration: &str,
    ) -> Result<Option<KeyEntry>, VaultError> {
        if !is_valid_secret_key(name) || registration.trim().is_empty() {
            return Err(VaultError::InvalidSecretKey);
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(VaultError::EmptySecretValue);
        }
        let (mut entries, key) = self.read_entries()?;
        let previous = entries.insert(
            name.to_string(),
            KeyEntry {
                value: Zeroizing::new(trimmed.to_string()),
                registration: registration.to_string(),
            },
        );
        self.write_entries(&entries, key)?;
        Ok(previous)
    }

    pub fn remove(&self, name: &str) -> Result<Option<KeyEntry>, VaultError> {
        if !is_valid_secret_key(name) {
            return Err(VaultError::InvalidSecretKey);
        }
        let (mut entries, key) = self.read_entries()?;
        let Some(previous) = entries.remove(name) else {
            if key.is_none() {
                self.load_key()?;
            }
            return Ok(None);
        };
        self.write_entries(&entries, key)?;
        Ok(Some(previous))
    }

    pub fn restore(&self, name: &str, previous: Option<KeyEntry>) -> Result<(), VaultError> {
        match previous {
            Some(entry) => self
                .put(name, &entry.value, &entry.registration)
                .map(|_| ()),
            None => self.remove(name).map(|_| ()),
        }
    }
}
