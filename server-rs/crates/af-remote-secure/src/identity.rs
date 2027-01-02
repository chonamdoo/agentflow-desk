use std::collections::BTreeMap;
use std::fmt;

use af_protocol::{
    REMOTE_P256_PUBKEY_LEN, REMOTE_P256_SIG_LEN, REMOTE_X25519_KEY_LEN, RemoteAuthPayload,
    RemoteResumePayload, RemoteRole, validate_remote_identifier,
};
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair,
    UnparsedPublicKey,
};
use snow::Builder;
use snow::params::DHChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver, FallbackResolver, RingResolver};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

use crate::error::SecureError;

pub(crate) fn noise_resolver() -> Box<FallbackResolver> {
    Box::new(FallbackResolver::new(
        Box::new(RingResolver),
        Box::new(DefaultResolver),
    ))
}

pub(crate) fn noise_params() -> Result<snow::params::NoiseParams, SecureError> {
    af_protocol::REMOTE_NOISE_PATTERN
        .parse()
        .map_err(|_| SecureError::HandshakeFailed)
}

pub struct NoiseStaticKeypair {
    private: Zeroizing<[u8; REMOTE_X25519_KEY_LEN]>,
    public: [u8; REMOTE_X25519_KEY_LEN],
}

impl NoiseStaticKeypair {
    pub fn generate() -> Result<Self, SecureError> {
        let params = noise_params()?;
        let mut kp = Builder::with_resolver(params, noise_resolver())
            .generate_keypair()
            .map_err(|_| SecureError::HandshakeFailed)?;
        let private_res = <[u8; REMOTE_X25519_KEY_LEN]>::try_from(kp.private.as_slice());
        let public_res = <[u8; REMOTE_X25519_KEY_LEN]>::try_from(kp.public.as_slice());
        kp.private.zeroize();
        let private = private_res.map_err(|_| SecureError::InvalidKey("x25519_private_len"))?;
        let public = public_res.map_err(|_| SecureError::InvalidKey("x25519_public_len"))?;
        Ok(Self {
            private: Zeroizing::new(private),
            public,
        })
    }

    pub fn from_parts(
        private: [u8; REMOTE_X25519_KEY_LEN],
        public: [u8; REMOTE_X25519_KEY_LEN],
    ) -> Result<Self, SecureError> {
        let key = Self::from_private(private)?;
        let pub_is_zero: bool = public.ct_eq(&[0u8; REMOTE_X25519_KEY_LEN]).into();
        if pub_is_zero {
            return Err(SecureError::InvalidKey("x25519_public_zero"));
        }
        let matches: bool = key.public.ct_eq(&public).into();
        if !matches {
            return Err(SecureError::InvalidKey("x25519_keypair_mismatch"));
        }
        Ok(key)
    }

    pub fn from_private(private: [u8; REMOTE_X25519_KEY_LEN]) -> Result<Self, SecureError> {
        let priv_is_zero: bool = private.ct_eq(&[0u8; REMOTE_X25519_KEY_LEN]).into();
        if priv_is_zero {
            return Err(SecureError::InvalidKey("x25519_private_zero"));
        }
        let mut dh = DefaultResolver
            .resolve_dh(&DHChoice::Curve25519)
            .ok_or(SecureError::HandshakeFailed)?;
        dh.set(&private);
        let public: [u8; REMOTE_X25519_KEY_LEN] = dh
            .pubkey()
            .try_into()
            .map_err(|_| SecureError::InvalidKey("x25519_public_len"))?;
        Ok(Self {
            private: Zeroizing::new(private),
            public,
        })
    }

    pub fn public_key(&self) -> &[u8; REMOTE_X25519_KEY_LEN] {
        &self.public
    }

    pub(crate) fn private_bytes(&self) -> &[u8; REMOTE_X25519_KEY_LEN] {
        &self.private
    }
}

impl fmt::Debug for NoiseStaticKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoiseStaticKeypair")
            .field("private", &"[REDACTED]")
            .field("public_len", &self.public.len())
            .finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct IdentityPublicKey([u8; REMOTE_P256_PUBKEY_LEN]);

impl IdentityPublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SecureError> {
        let arr: [u8; REMOTE_P256_PUBKEY_LEN] = bytes
            .try_into()
            .map_err(|_| SecureError::InvalidKey("p256_public_len"))?;
        if arr[0] != 0x04 {
            return Err(SecureError::InvalidKey("p256_public_prefix"));
        }
        Ok(Self(arr))
    }

    pub const fn as_bytes(&self) -> &[u8; REMOTE_P256_PUBKEY_LEN] {
        &self.0
    }

    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), SecureError> {
        if signature.len() != REMOTE_P256_SIG_LEN {
            return Err(SecureError::SignatureInvalid);
        }
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, self.0)
            .verify(message, signature)
            .map_err(|_| SecureError::SignatureInvalid)
    }

    pub fn ct_eq(&self, other: &Self) -> bool {
        self.0.ct_eq(&other.0).into()
    }
}

impl fmt::Debug for IdentityPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityPublicKey")
            .field("len", &self.0.len())
            .finish()
    }
}

pub struct IdentityKeypair {
    pkcs8: Zeroizing<Vec<u8>>,
    inner: EcdsaKeyPair,
    public: IdentityPublicKey,
}

impl IdentityKeypair {
    pub fn generate() -> Result<Self, SecureError> {
        let rng = SystemRandom::new();
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|_| SecureError::RngFailed)?;
        Self::from_pkcs8(doc.as_ref())
    }

    pub fn from_pkcs8(pkcs8_bytes: &[u8]) -> Result<Self, SecureError> {
        let rng = SystemRandom::new();
        let inner = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8_bytes, &rng)
            .map_err(|_| SecureError::InvalidKey("p256_pkcs8"))?;
        let public = IdentityPublicKey::from_bytes(inner.public_key().as_ref())?;
        Ok(Self {
            pkcs8: Zeroizing::new(pkcs8_bytes.to_vec()),
            inner,
            public,
        })
    }

    pub fn public_key(&self) -> IdentityPublicKey {
        self.public
    }

    pub fn sign(&self, message: &[u8]) -> Result<[u8; REMOTE_P256_SIG_LEN], SecureError> {
        let rng = SystemRandom::new();
        let sig = self
            .inner
            .sign(&rng, message)
            .map_err(|_| SecureError::RngFailed)?;
        sig.as_ref()
            .try_into()
            .map_err(|_| SecureError::SignatureInvalid)
    }

    pub fn pkcs8_bytes(&self) -> Zeroizing<Vec<u8>> {
        self.pkcs8.clone()
    }
}

impl fmt::Debug for IdentityKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityKeypair")
            .field("private", &"[REDACTED]")
            .field("public", &self.public)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct HostPin {
    pub host_id: String,
    pub host_key_epoch: u64,
    pub identity_public_key: IdentityPublicKey,
    pub noise_static_public_key: [u8; REMOTE_X25519_KEY_LEN],
}

impl HostPin {
    pub fn new(
        host_id: String,
        host_key_epoch: u64,
        identity_public_key: IdentityPublicKey,
        noise_static_public_key: [u8; REMOTE_X25519_KEY_LEN],
    ) -> Result<Self, SecureError> {
        validate_remote_identifier(&host_id, "hostId")?;
        Ok(Self {
            host_id,
            host_key_epoch,
            identity_public_key,
            noise_static_public_key,
        })
    }

    pub fn verify_host(
        &self,
        host_id: &str,
        host_key_epoch: u64,
        noise_static: &[u8],
    ) -> Result<(), SecureError> {
        if self.host_id != host_id {
            return Err(SecureError::HostKeyMismatch);
        }
        if host_key_epoch < self.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade);
        }
        if host_key_epoch != self.host_key_epoch {
            return Err(SecureError::HostKeyMismatch);
        }
        let matches: bool = self.noise_static_public_key.ct_eq(noise_static).into();
        if !matches {
            return Err(SecureError::HostKeyMismatch);
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct PairedDeviceRecord {
    pub device_id: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub identity_public_key: IdentityPublicKey,
    pub noise_static_public_key: [u8; REMOTE_X25519_KEY_LEN],
    pub role: RemoteRole,
    pub allowed_project_ids: Vec<String>,
    pub revoked: bool,
}

#[derive(Debug, Default, Clone)]
pub struct DeviceAllowlist {
    by_noise_key: BTreeMap<[u8; REMOTE_X25519_KEY_LEN], String>,
    devices: BTreeMap<String, PairedDeviceRecord>,
}

impl DeviceAllowlist {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, record: PairedDeviceRecord) -> Result<(), SecureError> {
        validate_remote_identifier(&record.device_id, "deviceId")?;
        let key_is_zero: bool = record
            .noise_static_public_key
            .ct_eq(&[0u8; REMOTE_X25519_KEY_LEN])
            .into();
        if key_is_zero {
            return Err(SecureError::InvalidKey("x25519_public_zero"));
        }
        if let Some(existing_id) = self.by_noise_key.get(&record.noise_static_public_key)
            && existing_id != &record.device_id
        {
            return Err(SecureError::InvalidKey("duplicate_noise_key"));
        }
        if let Some(prev) = self.devices.get(&record.device_id) {
            if prev.revoked {
                return Err(SecureError::DeviceRevoked);
            }
            if record.device_key_epoch < prev.device_key_epoch {
                return Err(SecureError::DeviceEpochMismatch);
            }
            if record.permission_epoch < prev.permission_epoch {
                return Err(SecureError::PermissionEpochMismatch);
            }
            if prev.noise_static_public_key != record.noise_static_public_key {
                self.by_noise_key.remove(&prev.noise_static_public_key);
            }
        }
        self.by_noise_key
            .insert(record.noise_static_public_key, record.device_id.clone());
        self.devices.insert(record.device_id.clone(), record);
        Ok(())
    }

    pub fn get(&self, device_id: &str) -> Option<&PairedDeviceRecord> {
        self.devices.get(device_id)
    }

    pub fn verify_noise_static(
        &self,
        peer_static: &[u8],
    ) -> Result<&PairedDeviceRecord, SecureError> {
        let candidate: [u8; REMOTE_X25519_KEY_LEN] = peer_static
            .try_into()
            .map_err(|_| SecureError::UnauthorizedPeerKey)?;
        let device_id = self
            .by_noise_key
            .get(&candidate)
            .ok_or(SecureError::UnauthorizedPeerKey)?;
        let record = self
            .devices
            .get(device_id)
            .ok_or(SecureError::UnauthorizedPeerKey)?;
        let eq: bool = record.noise_static_public_key.ct_eq(&candidate).into();
        if !eq {
            return Err(SecureError::UnauthorizedPeerKey);
        }
        if record.revoked {
            return Err(SecureError::DeviceRevoked);
        }
        Ok(record)
    }

    pub fn revoke_device(&mut self, device_id: &str) -> Option<u64> {
        let record = self.devices.get_mut(device_id)?;
        record.revoked = true;
        record.device_key_epoch = record.device_key_epoch.saturating_add(1);
        record.permission_epoch = record.permission_epoch.saturating_add(1);
        Some(record.device_key_epoch)
    }
}

pub fn push_len_prefixed_str(out: &mut Vec<u8>, value: &str) -> Result<(), SecureError> {
    let len = u16::try_from(value.len()).map_err(|_| SecureError::AuthBindingMismatch("len"))?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

pub fn auth_signing_transcript(payload: &RemoteAuthPayload) -> Result<Vec<u8>, SecureError> {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(b"nara-remote-auth-v1\0");
    out.push(payload.protocol_version);
    push_len_prefixed_str(&mut out, &payload.host_id)?;
    out.extend_from_slice(&payload.host_key_epoch.to_be_bytes());
    push_len_prefixed_str(&mut out, &payload.device_id)?;
    out.extend_from_slice(&payload.device_key_epoch.to_be_bytes());
    out.extend_from_slice(payload.noise_handshake_hash.as_bytes());
    push_len_prefixed_str(&mut out, &payload.connection_id)?;
    out.extend_from_slice(&payload.session_generation.to_be_bytes());
    out.extend_from_slice(payload.challenge.as_bytes());
    out.extend_from_slice(&payload.expires_at_ms.to_be_bytes());
    Ok(out)
}

pub fn resume_signing_transcript(payload: &RemoteResumePayload) -> Result<Vec<u8>, SecureError> {
    let mut out = Vec::with_capacity(288);
    out.extend_from_slice(b"nara-remote-resume-v1\0");
    out.push(payload.protocol_version);
    push_len_prefixed_str(&mut out, &payload.host_id)?;
    out.extend_from_slice(&payload.host_key_epoch.to_be_bytes());
    push_len_prefixed_str(&mut out, &payload.device_id)?;
    out.extend_from_slice(&payload.device_key_epoch.to_be_bytes());
    out.extend_from_slice(&payload.permission_epoch.to_be_bytes());
    out.push(payload.role.as_byte());
    out.extend_from_slice(payload.ticket.ticket_id.as_bytes());
    out.extend_from_slice(&payload.ticket.expires_at_ms.to_be_bytes());
    out.extend_from_slice(&payload.last_client_seq.to_be_bytes());
    out.extend_from_slice(&payload.last_server_seq.to_be_bytes());
    out.extend_from_slice(payload.noise_handshake_hash.as_bytes());
    Ok(out)
}
