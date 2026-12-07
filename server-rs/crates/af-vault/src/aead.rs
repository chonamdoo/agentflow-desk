use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::encoding::{decode_base64_strict, encode_base64_std};
use crate::{
    VAULT_AEAD_NONCE_LEN, VAULT_CIPHER_ID, VAULT_ENVELOPE_MAGIC, VAULT_ENVELOPE_VERSION,
    VaultError, VaultMasterKey,
};

/// Authenticated envelope written to the encrypted vault file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedVaultEnvelope {
    pub magic: String,
    pub version: u32,
    pub cipher: String,
    pub aad_context: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

/// Encrypts `plaintext` with AES-256-GCM using a fresh 96-bit OS CSPRNG nonce and bound AAD.
pub fn encrypt_envelope(
    master_key: &VaultMasterKey,
    aad_context: &str,
    plaintext: &[u8],
) -> Result<EncryptedVaultEnvelope, VaultError> {
    if aad_context.trim().is_empty() {
        return Err(VaultError::InvalidEnvelope("aad_context must not be empty"));
    }
    let mut nonce_bytes = [0u8; VAULT_AEAD_NONCE_LEN];
    getrandom::fill(&mut nonce_bytes).map_err(|e| VaultError::RandomFailure(e.to_string()))?;

    let cipher = Aes256Gcm::new_from_slice(master_key.as_bytes())
        .map_err(|_| VaultError::CryptoFailure("invalid AES-256-GCM key length"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let aad = build_aad_bytes(aad_context);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| VaultError::CryptoFailure("AEAD encryption failed"))?;

    Ok(EncryptedVaultEnvelope {
        magic: VAULT_ENVELOPE_MAGIC.to_string(),
        version: VAULT_ENVELOPE_VERSION,
        cipher: VAULT_CIPHER_ID.to_string(),
        aad_context: aad_context.to_string(),
        nonce_b64: encode_base64_std(&nonce_bytes),
        ciphertext_b64: encode_base64_std(&ciphertext),
    })
}

/// Decrypts and authenticates `envelope` against `master_key` and `expected_aad_context`.
pub fn decrypt_envelope(
    master_key: &VaultMasterKey,
    expected_aad_context: &str,
    envelope: &EncryptedVaultEnvelope,
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    if envelope.magic != VAULT_ENVELOPE_MAGIC {
        return Err(VaultError::InvalidEnvelope("unexpected vault magic"));
    }
    if envelope.version != VAULT_ENVELOPE_VERSION {
        return Err(VaultError::InvalidEnvelope("unsupported vault version"));
    }
    if envelope.cipher != VAULT_CIPHER_ID {
        return Err(VaultError::InvalidEnvelope("unsupported vault cipher"));
    }
    if envelope.aad_context != expected_aad_context {
        return Err(VaultError::InvalidEnvelope("vault AAD context mismatch"));
    }

    let nonce_vec = decode_base64_strict(&envelope.nonce_b64)
        .map_err(|_| VaultError::InvalidEnvelope("malformed nonce encoding"))?;
    if nonce_vec.len() != VAULT_AEAD_NONCE_LEN {
        return Err(VaultError::InvalidEnvelope("invalid AEAD nonce length"));
    }

    let ciphertext = decode_base64_strict(&envelope.ciphertext_b64)
        .map_err(|_| VaultError::InvalidEnvelope("malformed ciphertext encoding"))?;
    if ciphertext.len() < 16 {
        return Err(VaultError::InvalidEnvelope("ciphertext shorter than tag"));
    }

    let cipher = Aes256Gcm::new_from_slice(master_key.as_bytes())
        .map_err(|_| VaultError::CryptoFailure("invalid AES-256-GCM key length"))?;
    let nonce = Nonce::from_slice(&nonce_vec);
    let aad = build_aad_bytes(expected_aad_context);
    let plaintext = cipher
        .decrypt(
            nonce,
            Payload {
                msg: &ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| VaultError::DecryptionFailed)?;

    Ok(Zeroizing::new(plaintext))
}

fn build_aad_bytes(aad_context: &str) -> String {
    format!("{VAULT_ENVELOPE_MAGIC}|v{VAULT_ENVELOPE_VERSION}|{VAULT_CIPHER_ID}|{aad_context}")
}
