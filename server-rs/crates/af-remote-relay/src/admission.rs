use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::config::{ED25519_PUBLIC_KEY_BYTES, HostAuthMode, SecretBytes};
use crate::relay_protocol::{
    ClientHello, ClientTicket, HostHello, client_ticket_message, host_proof_message, is_valid_id,
};

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionError {
    #[error("invalid_identifier")]
    InvalidIdentifier,
    #[error("invalid_signature_encoding")]
    InvalidSignatureEncoding,
    #[error("unknown_host")]
    UnknownHost,
    #[error("invalid_host_proof")]
    InvalidHostProof,
    #[error("expired_assertion")]
    ExpiredAssertion,
    #[error("ticket_required")]
    TicketRequired,
    #[error("invalid_client_ticket")]
    InvalidClientTicket,
    #[error("replayed_client_ticket")]
    ReplayedClientTicket,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyFingerprint {
    Ed25519([u8; ED25519_PUBLIC_KEY_BYTES]),
    Hmac([u8; 32]),
}

struct ReplayCache {
    entries: HashMap<String, u64>,
    order: VecDeque<(String, u64)>,
    capacity: usize,
    ttl_secs: u64,
}

impl ReplayCache {
    fn new(capacity: usize, ttl_secs: u64) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            capacity,
            ttl_secs,
        }
    }

    fn prune(&mut self, now_secs: u64) {
        while let Some((_, front_exp)) = self.order.front() {
            if *front_exp <= now_secs {
                let (key, exp) = self.order.pop_front().expect("checked front");
                if self.entries.get(&key).copied() == Some(exp) {
                    self.entries.remove(&key);
                }
            } else {
                break;
            }
        }
    }

    fn insert_once(&mut self, key: String, expires_at: u64, now_secs: u64) -> bool {
        self.prune(now_secs);
        if self.entries.contains_key(&key) {
            return false;
        }
        while self.entries.len() >= self.capacity {
            if let Some((evicted_key, evicted_exp)) = self.order.pop_front() {
                if self.entries.get(&evicted_key).copied() == Some(evicted_exp) {
                    self.entries.remove(&evicted_key);
                }
            } else {
                break;
            }
        }
        let bounded_exp = expires_at.min(now_secs.saturating_add(self.ttl_secs));
        self.entries.insert(key.clone(), bounded_exp);
        self.order.push_back((key, bounded_exp));
        true
    }
}

pub struct AdmissionVerifier {
    host_auth: HostAuthMode,
    client_ticket_secret: Option<SecretBytes>,
    max_clock_skew_secs: u64,
    replay_cache: Mutex<ReplayCache>,
}

impl AdmissionVerifier {
    pub fn new(
        host_auth: HostAuthMode,
        client_ticket_secret: Option<SecretBytes>,
        max_clock_skew_secs: u64,
        replay_cache_capacity: usize,
        replay_ttl_secs: u64,
    ) -> Self {
        Self {
            host_auth,
            client_ticket_secret,
            max_clock_skew_secs,
            replay_cache: Mutex::new(ReplayCache::new(replay_cache_capacity, replay_ttl_secs)),
        }
    }

    pub fn verify_host(
        &self,
        hello: &HostHello,
        challenge_nonce_hex: &str,
        now_secs: u64,
    ) -> Result<HostKeyFingerprint, AdmissionError> {
        if !is_valid_id(&hello.host_id) {
            return Err(AdmissionError::InvalidIdentifier);
        }
        if hello.expires_at_unix_secs < now_secs {
            return Err(AdmissionError::ExpiredAssertion);
        }
        if hello.timestamp_unix_secs > now_secs.saturating_add(self.max_clock_skew_secs)
            || now_secs
                > hello
                    .timestamp_unix_secs
                    .saturating_add(self.max_clock_skew_secs)
        {
            return Err(AdmissionError::ExpiredAssertion);
        }
        if hello.expires_at_unix_secs < hello.timestamp_unix_secs
            || hello.expires_at_unix_secs
                > hello
                    .timestamp_unix_secs
                    .saturating_add(self.max_clock_skew_secs.saturating_mul(2))
        {
            return Err(AdmissionError::ExpiredAssertion);
        }

        let sig_bytes =
            hex::decode(&hello.signature).map_err(|_| AdmissionError::InvalidSignatureEncoding)?;
        let message = host_proof_message(
            &hello.host_id,
            challenge_nonce_hex,
            hello.timestamp_unix_secs,
            hello.expires_at_unix_secs,
            hello.replace_existing,
        );

        match &self.host_auth {
            HostAuthMode::Ed25519Allowlist { host_public_keys } => {
                let Some(pubkey) = host_public_keys.get(&hello.host_id) else {
                    return Err(AdmissionError::UnknownHost);
                };
                UnparsedPublicKey::new(&ED25519, pubkey)
                    .verify(&message, &sig_bytes)
                    .map_err(|_| AdmissionError::InvalidHostProof)?;
                Ok(HostKeyFingerprint::Ed25519(*pubkey))
            }
            HostAuthMode::HmacSharedSecret {
                secret,
                allowed_hosts,
            } => {
                if let Some(allow) = allowed_hosts
                    && !allow.iter().any(|h| h == &hello.host_id)
                {
                    return Err(AdmissionError::UnknownHost);
                }
                let expected = compute_hmac_sha256(secret.as_bytes(), &message);
                if sig_bytes.len() != expected.len()
                    || expected.ct_eq(sig_bytes.as_slice()).unwrap_u8() != 1
                {
                    return Err(AdmissionError::InvalidHostProof);
                }
                let key_id = compute_hmac_sha256(secret.as_bytes(), hello.host_id.as_bytes());
                Ok(HostKeyFingerprint::Hmac(key_id))
            }
        }
    }

    pub fn verify_client(&self, hello: &ClientHello, now_secs: u64) -> Result<(), AdmissionError> {
        if !is_valid_id(&hello.host_id)
            || !is_valid_id(&hello.session_slot)
            || !is_valid_id(&hello.client_conn_id)
        {
            return Err(AdmissionError::InvalidIdentifier);
        }

        let Some(secret) = &self.client_ticket_secret else {
            return Ok(());
        };
        let Some(ticket) = &hello.ticket else {
            return Err(AdmissionError::TicketRequired);
        };
        self.verify_client_ticket(secret, hello, ticket, now_secs)
    }

    fn verify_client_ticket(
        &self,
        secret: &SecretBytes,
        hello: &ClientHello,
        ticket: &ClientTicket,
        now_secs: u64,
    ) -> Result<(), AdmissionError> {
        if !is_valid_id(&ticket.jti)
            || ticket.host_id != hello.host_id
            || ticket.session_slot != hello.session_slot
        {
            return Err(AdmissionError::InvalidClientTicket);
        }
        if ticket.expires_at_unix_secs < now_secs {
            return Err(AdmissionError::ExpiredAssertion);
        }
        let mac_bytes =
            hex::decode(&ticket.mac).map_err(|_| AdmissionError::InvalidSignatureEncoding)?;
        let message = client_ticket_message(
            &ticket.host_id,
            &ticket.session_slot,
            &ticket.jti,
            ticket.expires_at_unix_secs,
        );
        let expected = compute_hmac_sha256(secret.as_bytes(), &message);
        if mac_bytes.len() != expected.len()
            || expected.ct_eq(mac_bytes.as_slice()).unwrap_u8() != 1
        {
            return Err(AdmissionError::InvalidClientTicket);
        }
        let mut cache = self.replay_cache.lock().unwrap_or_else(|e| e.into_inner());
        if !cache.insert_once(ticket.jti.clone(), ticket.expires_at_unix_secs, now_secs) {
            return Err(AdmissionError::ReplayedClientTicket);
        }
        Ok(())
    }
}

pub fn compute_hmac_sha256(secret: &[u8], message: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(secret).expect("hmac accepts any key length");
    mac.update(message);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

pub fn random_hex(bytes_len: usize) -> Result<String, getrandom::Error> {
    let mut buf = vec![0u8; bytes_len];
    getrandom::fill(&mut buf)?;
    Ok(hex::encode(buf))
}

pub fn random_route_id() -> Result<[u8; 16], getrandom::Error> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id)?;
    Ok(id)
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    use super::*;

    fn make_ed25519_keypair() -> (Ed25519KeyPair, [u8; 32]) {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let mut pubkey = [0u8; 32];
        pubkey.copy_from_slice(kp.public_key().as_ref());
        (kp, pubkey)
    }

    #[test]
    fn ed25519_host_verification_enforces_key_nonce_and_expiry() {
        let (good_kp, good_pub) = make_ed25519_keypair();
        let (evil_kp, _) = make_ed25519_keypair();
        let mut allowlist = HashMap::new();
        allowlist.insert("host-a".to_string(), good_pub);

        let verifier = AdmissionVerifier::new(
            HostAuthMode::Ed25519Allowlist {
                host_public_keys: allowlist,
            },
            None,
            60,
            64,
            120,
        );
        let now = 1_700_000_000;
        let nonce = "aabbccddeeff00112233445566778899";
        let msg = host_proof_message("host-a", nonce, now, now + 30, false);
        let good_sig = hex::encode(good_kp.sign(&msg).as_ref());
        let hello = HostHello {
            host_id: "host-a".to_string(),
            timestamp_unix_secs: now,
            expires_at_unix_secs: now + 30,
            signature: good_sig.clone(),
            replace_existing: false,
        };
        assert_eq!(
            verifier.verify_host(&hello, nonce, now),
            Ok(HostKeyFingerprint::Ed25519(good_pub))
        );

        let wrong_nonce = "11111111111111111111111111111111";
        assert_eq!(
            verifier.verify_host(&hello, wrong_nonce, now),
            Err(AdmissionError::InvalidHostProof)
        );

        let evil_sig = hex::encode(evil_kp.sign(&msg).as_ref());
        let evil_hello = HostHello {
            signature: evil_sig,
            ..hello.clone()
        };
        assert_eq!(
            verifier.verify_host(&evil_hello, nonce, now),
            Err(AdmissionError::InvalidHostProof)
        );

        let unknown_hello = HostHello {
            host_id: "host-b".to_string(),
            ..hello.clone()
        };
        assert_eq!(
            verifier.verify_host(&unknown_hello, nonce, now),
            Err(AdmissionError::UnknownHost)
        );

        assert_eq!(
            verifier.verify_host(&hello, nonce, now + 31),
            Err(AdmissionError::ExpiredAssertion)
        );
    }

    #[test]
    fn hmac_host_and_client_ticket_replay_protection() {
        let host_secret = SecretBytes::new(vec![0x11u8; 32]);
        let ticket_secret = SecretBytes::new(vec![0x22u8; 32]);
        let verifier = AdmissionVerifier::new(
            HostAuthMode::HmacSharedSecret {
                secret: host_secret.clone(),
                allowed_hosts: Some(vec!["host-1".to_string()]),
            },
            Some(ticket_secret.clone()),
            60,
            8,
            120,
        );
        let now = 1_700_000_000;
        let nonce = "deadbeef";
        let proof_msg = host_proof_message("host-1", nonce, now, now + 30, true);
        let mac = hex::encode(compute_hmac_sha256(host_secret.as_bytes(), &proof_msg));
        let host_hello = HostHello {
            host_id: "host-1".to_string(),
            timestamp_unix_secs: now,
            expires_at_unix_secs: now + 30,
            signature: mac,
            replace_existing: true,
        };
        assert!(verifier.verify_host(&host_hello, nonce, now).is_ok());

        let tmsg = client_ticket_message("host-1", "slot-1", "jti-1", now + 30);
        let tmac = hex::encode(compute_hmac_sha256(ticket_secret.as_bytes(), &tmsg));
        let client_hello = ClientHello {
            host_id: "host-1".to_string(),
            session_slot: "slot-1".to_string(),
            client_conn_id: "conn-1".to_string(),
            ticket: Some(ClientTicket {
                host_id: "host-1".to_string(),
                session_slot: "slot-1".to_string(),
                jti: "jti-1".to_string(),
                expires_at_unix_secs: now + 30,
                mac: tmac,
            }),
        };
        assert_eq!(verifier.verify_client(&client_hello, now), Ok(()));
        assert_eq!(
            verifier.verify_client(&client_hello, now),
            Err(AdmissionError::ReplayedClientTicket)
        );
    }
}
