#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;

use thiserror::Error;
use zeroize::ZeroizeOnDrop;
pub use zeroize::{Zeroize, Zeroizing};

pub mod aead;
mod encoding;
pub mod keychain_file;
pub mod keystore;
pub mod os_keystore;
pub mod secret_requests;
mod storage;
pub mod vault;

use encoding::{decode_base64_strict, decode_hex, encode_hex_lower};

/// Fixed OS keychain service identifier decoupled from app display name and release channel.
pub const VAULT_KEYCHAIN_SERVICE: &str = "ai.agentflow.desk.vault";

/// Fixed OS keychain account identifier decoupled from app display name and release channel.
pub const VAULT_KEYCHAIN_ACCOUNT: &str = "vault-master-key-v1";

/// Environment variable for headless or containerized vault master key opt-in.
pub const AFDESK_VAULT_KEY_ENV: &str = "AFDESK_VAULT_KEY";

/// Encrypted vault file name under the Desk data directory.
pub const VAULT_FILE_NAME: &str = "vault.enc.json";

/// Required master key length in bytes (256-bit AES-GCM key).
pub const VAULT_MASTER_KEY_LEN: usize = 32;

/// Nonce length in bytes for AES-256-GCM.
pub const VAULT_AEAD_NONCE_LEN: usize = 12;

/// Envelope magic tag bound into authenticated additional data.
pub const VAULT_ENVELOPE_MAGIC: &str = "AFDESK_VAULT_V1";

/// Envelope schema version.
pub const VAULT_ENVELOPE_VERSION: u32 = 1;

/// Cipher identifier recorded in the encrypted vault envelope.
pub const VAULT_CIPHER_ID: &str = "aes-256-gcm";

/// Errors produced by vault encryption, key resolution, or persistence operations.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum VaultError {
    #[error("invalid secret key name")]
    InvalidSecretKey,
    #[error("secret value must not be empty")]
    EmptySecretValue,
    #[error("invalid AFDESK_VAULT_KEY value: {0}")]
    InvalidEnvKey(&'static str),
    #[error("protected storage unavailable: {0}")]
    ProtectedStorageUnavailable(String),
    #[error("invalid vault envelope: {0}")]
    InvalidEnvelope(&'static str),
    #[error("vault decryption or authentication failed")]
    DecryptionFailed,
    #[error("vault cryptographic error: {0}")]
    CryptoFailure(&'static str),
    #[error("OS randomness error: {0}")]
    RandomFailure(String),
    #[error("vault I/O failure: {0}")]
    IoFailure(String),
    #[error(
        "전에 저장한 비밀 값 파일을 열 열쇠를 읽지 못해 저장하지 않았어요. 열쇠 보관함을 풀고 다시 저장해 주세요. 열쇠를 지웠다면 데이터 폴더의 {VAULT_FILE_NAME} 파일을 다른 곳으로 옮긴 뒤 저장하고, 그 안의 비밀 값은 다시 입력해 주세요."
    )]
    VaultFileLocked,
    #[error(
        "전에 저장한 비밀 값 파일을 풀지 못해 저장하지 않았어요. 열쇠 보관함이 잠겼으면 풀고, {AFDESK_VAULT_KEY_ENV} 값을 쓴다면 전과 같은 값인지 확인한 뒤 다시 저장해 주세요. 그래도 안 되면 파일이 깨진 것이니 데이터 폴더의 {VAULT_FILE_NAME} 파일을 다른 곳으로 옮긴 뒤 저장하고, 그 안의 비밀 값은 다시 입력해 주세요."
    )]
    VaultFileDamaged,
    #[error(
        "전에 저장한 비밀 값 파일을 읽지 못해 저장하지 않았어요. 데이터 폴더의 {VAULT_FILE_NAME}이 링크나 폴더가 아닌지, 서버 계정이 읽고 쓸 수 있는지 확인한 뒤 다시 저장해 주세요. 안 되면 파일을 옮긴 뒤 저장하고 비밀 값을 다시 입력해 주세요. (원인: {0})"
    )]
    VaultFileUnreadable(String),
    #[error(
        "{AFDESK_VAULT_KEY_ENV} 값의 모양이 틀려 전에 저장한 비밀 값 파일을 열지 못해 저장하지 않았어요. 열쇠 보관함을 풀고 다시 저장하거나, 값을 64자리 16진수나 32바이트 base64로 고친 뒤 서버를 다시 켜고 저장해 주세요."
    )]
    VaultFileKeyInvalid,
}

/// Zeroizing wrapper around the single 32-byte vault master key.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct VaultMasterKey {
    bytes: [u8; VAULT_MASTER_KEY_LEN],
}

impl fmt::Debug for VaultMasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VaultMasterKey([REDACTED])")
    }
}

impl VaultMasterKey {
    /// Generates a fresh cryptographically random 32-byte master key.
    pub fn generate() -> Result<Self, VaultError> {
        let mut bytes = [0u8; VAULT_MASTER_KEY_LEN];
        getrandom::fill(&mut bytes).map_err(|e| VaultError::RandomFailure(e.to_string()))?;
        Ok(Self { bytes })
    }

    /// Constructs a master key from an exact 32-byte array.
    pub const fn from_bytes(bytes: [u8; VAULT_MASTER_KEY_LEN]) -> Self {
        Self { bytes }
    }

    /// Returns a reference to the raw 32-byte key material.
    pub fn as_bytes(&self) -> &[u8; VAULT_MASTER_KEY_LEN] {
        &self.bytes
    }

    /// Encodes the key as 64 lowercase hex characters inside a zeroizing string.
    pub fn to_hex_zeroizing(&self) -> Zeroizing<String> {
        encode_hex_lower(&self.bytes)
    }
}

/// Validates and decodes a 32-byte vault master key from 64-char hex or base64.
pub fn parse_master_key_str(raw: &str) -> Result<VaultMasterKey, VaultError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VaultError::InvalidEnvKey("key must not be empty"));
    }

    if trimmed.len() == VAULT_MASTER_KEY_LEN * 2 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let decoded = decode_hex(trimmed).map_err(VaultError::InvalidEnvKey)?;
        return bytes_to_master_key(&decoded);
    }

    let decoded = decode_base64_strict(trimmed)
        .map_err(|_| VaultError::InvalidEnvKey("expected 64 hex chars or 32-byte base64 key"))?;
    bytes_to_master_key(&decoded)
}

fn bytes_to_master_key(slice: &[u8]) -> Result<VaultMasterKey, VaultError> {
    let arr: [u8; VAULT_MASTER_KEY_LEN] = slice
        .try_into()
        .map_err(|_| VaultError::InvalidEnvKey("decoded key must be exactly 32 bytes"))?;
    Ok(VaultMasterKey::from_bytes(arr))
}

/// Validates that a vault secret key contains only safe ASCII identifier characters.
pub fn is_valid_secret_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && !key.contains('/')
        && !key.contains("..")
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Returns `true` when `key` matches `AFDESK_VAULT_KEY` (case-insensitively).
pub fn is_scrubbed_vault_env_key(key: &str) -> bool {
    key.eq_ignore_ascii_case(AFDESK_VAULT_KEY_ENV)
}

/// Strips `AFDESK_VAULT_KEY` from a `std::process::Command` child environment.
pub fn scrub_vault_env_std(cmd: &mut std::process::Command) {
    cmd.env_remove(AFDESK_VAULT_KEY_ENV);
}

/// Strips any case-variant of `AFDESK_VAULT_KEY` from a child environment map.
pub fn scrub_vault_env_map(env: &mut BTreeMap<String, String>) {
    env.retain(|k, _| !is_scrubbed_vault_env_key(k));
}
