use keyring::{Entry, Error as KeyringError};
use zeroize::Zeroizing;

use crate::encoding::encode_hex_lower;
use crate::keystore::{KeyStoreBackendKind, KeyStoreError, MasterKeyStore};
use crate::{VaultMasterKey, parse_master_key_str};

/// OS protected keystore backed by the cross-platform `keyring` crate.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsKeyringMasterKeyStore;

impl OsKeyringMasterKeyStore {
    /// Creates a new OS-backed master keystore handle without touching the host keyring.
    pub const fn new() -> Self {
        Self
    }
}

impl MasterKeyStore for OsKeyringMasterKeyStore {
    fn load_master_key(
        &self,
        service: &str,
        account: &str,
    ) -> Result<Option<VaultMasterKey>, KeyStoreError> {
        let entry = Entry::new(service, account).map_err(map_keyring_error)?;
        match entry.get_password() {
            Ok(raw) => {
                let raw_zero = Zeroizing::new(raw);
                let parsed = parse_master_key_str(raw_zero.as_str())
                    .map_err(|e| KeyStoreError::MalformedStoredKey(e.to_string()))?;
                Ok(Some(parsed))
            }
            Err(KeyringError::NoEntry) => Ok(None),
            Err(err) => Err(map_keyring_error(err)),
        }
    }

    fn store_master_key(
        &self,
        service: &str,
        account: &str,
        key: &VaultMasterKey,
    ) -> Result<(), KeyStoreError> {
        let entry = Entry::new(service, account).map_err(map_keyring_error)?;
        let encoded = encode_hex_lower(key.as_bytes());
        entry
            .set_password(encoded.as_str())
            .map_err(map_keyring_error)
    }

    fn delete_master_key(&self, service: &str, account: &str) -> Result<(), KeyStoreError> {
        let entry = Entry::new(service, account).map_err(map_keyring_error)?;
        match entry.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(err) => Err(map_keyring_error(err)),
        }
    }

    fn backend_kind(&self) -> KeyStoreBackendKind {
        KeyStoreBackendKind::OsKeyring
    }
}

fn map_keyring_error(err: KeyringError) -> KeyStoreError {
    match err {
        KeyringError::NoStorageAccess(inner) => KeyStoreError::Unavailable(inner.to_string()),
        KeyringError::PlatformFailure(inner) => KeyStoreError::AccessFailed(inner.to_string()),
        other => KeyStoreError::AccessFailed(other.to_string()),
    }
}
