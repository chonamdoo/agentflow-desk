use std::fmt;

use ring::hmac;
use ring::signature::{Ed25519KeyPair, KeyPair};
use zeroize::Zeroizing;

use crate::error::SecureError;

pub const RELAY_HOST_PROOF_DOMAIN: &[u8] = b"nara-remote-relay-host-auth-v1";
pub const RELAY_MIN_SHARED_SECRET_BYTES: usize = 32;
pub const RELAY_ED25519_SEED_LEN: usize = 32;
pub const RELAY_ED25519_PUBLIC_KEY_LEN: usize = 32;

pub enum HostRelaySigningKey {
    Ed25519Pkcs8(Zeroizing<Vec<u8>>),
    Ed25519Seed(Zeroizing<[u8; RELAY_ED25519_SEED_LEN]>),
    Hmac(Zeroizing<Vec<u8>>),
}

impl fmt::Debug for HostRelaySigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ed25519Pkcs8(_) => f.write_str("HostRelaySigningKey::Ed25519Pkcs8([REDACTED])"),
            Self::Ed25519Seed(_) => f.write_str("HostRelaySigningKey::Ed25519Seed([REDACTED])"),
            Self::Hmac(_) => f.write_str("HostRelaySigningKey::Hmac([REDACTED])"),
        }
    }
}

impl HostRelaySigningKey {
    pub fn ed25519_pkcs8(bytes: Vec<u8>) -> Result<Self, SecureError> {
        let key = Zeroizing::new(bytes);
        let _ = Ed25519KeyPair::from_pkcs8(key.as_slice())
            .map_err(|_| SecureError::InvalidKey("ed25519_pkcs8"))?;
        Ok(Self::Ed25519Pkcs8(key))
    }

    pub fn ed25519_seed(seed: [u8; RELAY_ED25519_SEED_LEN]) -> Self {
        Self::Ed25519Seed(Zeroizing::new(seed))
    }

    pub fn ed25519_public_key_bytes(
        &self,
    ) -> Result<[u8; RELAY_ED25519_PUBLIC_KEY_LEN], SecureError> {
        let kp = self.ed25519_keypair()?;
        let mut out = [0u8; RELAY_ED25519_PUBLIC_KEY_LEN];
        out.copy_from_slice(kp.public_key().as_ref());
        Ok(out)
    }

    pub fn hmac(secret: Vec<u8>) -> Result<Self, SecureError> {
        if secret.len() < RELAY_MIN_SHARED_SECRET_BYTES {
            return Err(SecureError::InvalidKey("hmac_secret_too_short"));
        }
        Ok(Self::Hmac(Zeroizing::new(secret)))
    }

    fn ed25519_keypair(&self) -> Result<Ed25519KeyPair, SecureError> {
        match self {
            Self::Ed25519Pkcs8(pkcs8) => Ed25519KeyPair::from_pkcs8(pkcs8.as_slice())
                .map_err(|_| SecureError::InvalidKey("ed25519_pkcs8")),
            Self::Ed25519Seed(seed) => {
                let pkcs8 = Ed25519KeyPair::from_seed_unchecked(seed.as_slice())
                    .map_err(|_| SecureError::InvalidKey("ed25519_seed"))?;
                Ok(pkcs8)
            }
            Self::Hmac(_) => Err(SecureError::InvalidKey("not_ed25519_key")),
        }
    }

    pub fn sign_host_proof(&self, message: &[u8]) -> Result<Vec<u8>, SecureError> {
        match self {
            Self::Ed25519Pkcs8(_) | Self::Ed25519Seed(_) => {
                let kp = self.ed25519_keypair()?;
                Ok(kp.sign(message).as_ref().to_vec())
            }
            Self::Hmac(secret) => {
                let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_slice());
                let tag = hmac::sign(&key, message);
                Ok(tag.as_ref().to_vec())
            }
        }
    }
}

pub fn build_relay_host_proof_message(
    host_id: &str,
    challenge_nonce_hex: &str,
    timestamp_unix_secs: u64,
    expires_at_unix_secs: u64,
    replace_existing: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        RELAY_HOST_PROOF_DOMAIN.len() + host_id.len() + challenge_nonce_hex.len() + 32,
    );
    out.extend_from_slice(RELAY_HOST_PROOF_DOMAIN);
    out.push(0);
    out.extend_from_slice(host_id.as_bytes());
    out.push(0);
    out.extend_from_slice(challenge_nonce_hex.as_bytes());
    out.push(0);
    out.extend_from_slice(&timestamp_unix_secs.to_be_bytes());
    out.extend_from_slice(&expires_at_unix_secs.to_be_bytes());
    out.push(u8::from(replace_existing));
    out
}

#[cfg(test)]
mod tests {
    use ring::rand::SystemRandom;
    use ring::signature::{ED25519, UnparsedPublicKey};

    use super::*;

    #[test]
    fn ed25519_and_hmac_host_proof_signing_matches_contract() {
        let msg = build_relay_host_proof_message("host-seoul-1", "deadbeef", 100, 130, true);
        assert!(msg.starts_with(RELAY_HOST_PROOF_DOMAIN));
        assert_eq!(*msg.last().unwrap(), 1);

        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = HostRelaySigningKey::ed25519_pkcs8(pkcs8.as_ref().to_vec()).unwrap();
        assert!(!format!("{key:?}").contains("0x"));
        let pubkey = key.ed25519_public_key_bytes().unwrap();
        let sig = key.sign_host_proof(&msg).unwrap();
        UnparsedPublicKey::new(&ED25519, &pubkey)
            .verify(&msg, &sig)
            .unwrap();

        let seed_key = HostRelaySigningKey::ed25519_seed([0x42u8; 32]);
        let seed_pub = seed_key.ed25519_public_key_bytes().unwrap();
        let seed_sig = seed_key.sign_host_proof(&msg).unwrap();
        UnparsedPublicKey::new(&ED25519, &seed_pub)
            .verify(&msg, &seed_sig)
            .unwrap();

        assert!(HostRelaySigningKey::hmac(vec![0x11u8; 16]).is_err());
        let hmac_key = HostRelaySigningKey::hmac(vec![0x11u8; 32]).unwrap();
        let tag = hmac_key.sign_host_proof(&msg).unwrap();
        assert_eq!(tag.len(), 32);
        let verifier = hmac::Key::new(hmac::HMAC_SHA256, &[0x11u8; 32]);
        hmac::verify(&verifier, &msg, &tag).unwrap();
    }
}
