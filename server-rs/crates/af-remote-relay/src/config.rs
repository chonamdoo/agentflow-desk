use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::Duration;

use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::relay_protocol::RELAY_ENVELOPE_HEADER_LEN;

pub const DEFAULT_MAX_FRAME_BYTES: usize = 256 * 1024;
pub const DEFAULT_MAX_CONTROL_FRAME_BYTES: usize = 4 * 1024;
pub const DEFAULT_MAX_HOSTS: usize = 1024;
pub const DEFAULT_MAX_CLIENTS_PER_HOST: usize = 32;
pub const DEFAULT_MAX_TOTAL_CLIENTS: usize = 8192;
pub const DEFAULT_MAX_QUEUE_DEPTH: usize = 320;
pub const DEFAULT_MAX_QUEUE_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_HOST_TOTAL_QUEUED_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_MAX_PENDING_AUTH: usize = 256;
pub const DEFAULT_MAX_TCP_CONNECTIONS: usize = 10_000;
pub const DEFAULT_AUTH_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_WS_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_HANDOVER_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(20);
pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_MAX_CLOCK_SKEW_SECS: u64 = 60;
pub const DEFAULT_IP_RATE_BURST: u32 = 30;
pub const DEFAULT_IP_RATE_PER_SEC: u32 = 10;
pub const DEFAULT_IP_LIMITER_CAPACITY: usize = 16_384;
pub const DEFAULT_CLIENT_RATE_BURST: u32 = 256;
pub const DEFAULT_CLIENT_RATE_PER_SEC: u32 = 2_048;
pub const DEFAULT_CLIENT_BYTE_BURST: u64 = 16 * 1024 * 1024;
pub const DEFAULT_CLIENT_BYTES_PER_SEC: u64 = 32 * 1024 * 1024;
pub const DEFAULT_HOST_RATE_BURST: u32 = 2_048;
pub const DEFAULT_HOST_RATE_PER_SEC: u32 = 8_192;
pub const DEFAULT_HOST_BYTE_BURST: u64 = 32 * 1024 * 1024;
pub const DEFAULT_HOST_BYTES_PER_SEC: u64 = 128 * 1024 * 1024;
pub const DEFAULT_CLIENT_TICKET_TTL_SECS: u64 = 60;
pub const DEFAULT_REPLAY_CACHE_CAPACITY: usize = 16_384;
pub const MIN_SHARED_SECRET_BYTES: usize = 32;
pub const ED25519_PUBLIC_KEY_BYTES: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretBytes([redacted])")
    }
}

#[derive(Debug, Clone)]
pub enum HostAuthMode {
    Ed25519Allowlist {
        host_public_keys: HashMap<String, [u8; ED25519_PUBLIC_KEY_BYTES]>,
    },
    HmacAllowlist {
        host_secrets: HashMap<String, SecretBytes>,
    },
}

#[derive(Debug, Clone)]
pub struct RelayConfig {
    pub bind_addr: SocketAddr,
    pub host_auth: HostAuthMode,
    pub client_ticket_secret: Option<SecretBytes>,
    pub max_frame_bytes: usize,
    pub max_control_frame_bytes: usize,
    pub max_hosts: usize,
    pub max_clients_per_host: usize,
    pub max_total_clients: usize,
    pub max_queue_depth: usize,
    pub max_queue_bytes: usize,
    pub max_host_total_queued_bytes: usize,
    pub max_pending_auth: usize,
    pub max_tcp_connections: usize,
    pub auth_timeout: Duration,
    pub header_read_timeout: Duration,
    pub ws_write_timeout: Duration,
    pub handover_timeout: Duration,
    pub idle_timeout: Duration,
    pub ping_interval: Duration,
    pub drain_timeout: Duration,
    pub max_clock_skew_secs: u64,
    pub ip_rate_burst: u32,
    pub ip_rate_per_sec: u32,
    pub ip_limiter_capacity: usize,
    pub client_rate_burst: u32,
    pub client_rate_per_sec: u32,
    pub client_byte_burst: u64,
    pub client_bytes_per_sec: u64,
    pub host_rate_burst: u32,
    pub host_rate_per_sec: u32,
    pub host_byte_burst: u64,
    pub host_bytes_per_sec: u64,
    pub replay_cache_capacity: usize,
    pub replay_ttl_secs: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(
        "max_frame_bytes must be greater than envelope header and at most {DEFAULT_MAX_FRAME_BYTES}"
    )]
    InvalidMaxFrameBytes,
    #[error("max_control_frame_bytes must be between 64 and 65536")]
    InvalidMaxControlFrameBytes,
    #[error("capacity and queue bounds must be greater than zero")]
    InvalidBounds,
    #[error("timeouts and intervals must be greater than zero")]
    InvalidDuration,
    #[error("host allowlist must not be empty")]
    EmptyHostAllowlist,
    #[error("shared secret must be at least {MIN_SHARED_SECRET_BYTES} bytes")]
    WeakSharedSecret,
    #[error("duplicate HMAC secret across distinct hosts is forbidden")]
    DuplicateHostSecret,
    #[error("client_ticket_secret is required")]
    MissingClientTicketSecret,
    #[error("invalid host identifier in configuration")]
    InvalidHostId,
}

impl RelayConfig {
    fn from_host_auth(bind_addr: SocketAddr, host_auth: HostAuthMode) -> Self {
        Self {
            bind_addr,
            host_auth,
            client_ticket_secret: None,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_control_frame_bytes: DEFAULT_MAX_CONTROL_FRAME_BYTES,
            max_hosts: DEFAULT_MAX_HOSTS,
            max_clients_per_host: DEFAULT_MAX_CLIENTS_PER_HOST,
            max_total_clients: DEFAULT_MAX_TOTAL_CLIENTS,
            max_queue_depth: DEFAULT_MAX_QUEUE_DEPTH,
            max_queue_bytes: DEFAULT_MAX_QUEUE_BYTES,
            max_host_total_queued_bytes: DEFAULT_MAX_HOST_TOTAL_QUEUED_BYTES,
            max_pending_auth: DEFAULT_MAX_PENDING_AUTH,
            max_tcp_connections: DEFAULT_MAX_TCP_CONNECTIONS,
            auth_timeout: DEFAULT_AUTH_TIMEOUT,
            header_read_timeout: DEFAULT_HEADER_READ_TIMEOUT,
            ws_write_timeout: DEFAULT_WS_WRITE_TIMEOUT,
            handover_timeout: DEFAULT_HANDOVER_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            ping_interval: DEFAULT_PING_INTERVAL,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
            max_clock_skew_secs: DEFAULT_MAX_CLOCK_SKEW_SECS,
            ip_rate_burst: DEFAULT_IP_RATE_BURST,
            ip_rate_per_sec: DEFAULT_IP_RATE_PER_SEC,
            ip_limiter_capacity: DEFAULT_IP_LIMITER_CAPACITY,
            client_rate_burst: DEFAULT_CLIENT_RATE_BURST,
            client_rate_per_sec: DEFAULT_CLIENT_RATE_PER_SEC,
            client_byte_burst: DEFAULT_CLIENT_BYTE_BURST,
            client_bytes_per_sec: DEFAULT_CLIENT_BYTES_PER_SEC,
            host_rate_burst: DEFAULT_HOST_RATE_BURST,
            host_rate_per_sec: DEFAULT_HOST_RATE_PER_SEC,
            host_byte_burst: DEFAULT_HOST_BYTE_BURST,
            host_bytes_per_sec: DEFAULT_HOST_BYTES_PER_SEC,
            replay_cache_capacity: DEFAULT_REPLAY_CACHE_CAPACITY,
            replay_ttl_secs: DEFAULT_CLIENT_TICKET_TTL_SECS * 2,
        }
    }

    pub fn with_ed25519_allowlist(
        bind_addr: SocketAddr,
        host_public_keys: HashMap<String, [u8; ED25519_PUBLIC_KEY_BYTES]>,
    ) -> Self {
        Self::from_host_auth(
            bind_addr,
            HostAuthMode::Ed25519Allowlist { host_public_keys },
        )
    }

    pub fn with_hmac_allowlist(
        bind_addr: SocketAddr,
        host_secrets: HashMap<String, SecretBytes>,
    ) -> Self {
        Self::from_host_auth(bind_addr, HostAuthMode::HmacAllowlist { host_secrets })
    }

    pub fn max_payload_bytes(&self) -> usize {
        self.max_frame_bytes
            .saturating_sub(RELAY_ENVELOPE_HEADER_LEN)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.max_frame_bytes <= RELAY_ENVELOPE_HEADER_LEN
            || self.max_frame_bytes > DEFAULT_MAX_FRAME_BYTES
        {
            return Err(ConfigError::InvalidMaxFrameBytes);
        }
        if self.max_control_frame_bytes < 64 || self.max_control_frame_bytes > 65_536 {
            return Err(ConfigError::InvalidMaxControlFrameBytes);
        }
        if self.max_hosts == 0
            || self.max_clients_per_host == 0
            || self.max_total_clients == 0
            || self.max_queue_depth == 0
            || self.max_queue_bytes == 0
            || self.max_host_total_queued_bytes == 0
            || self.max_pending_auth == 0
            || self.max_tcp_connections == 0
            || self.ip_rate_burst == 0
            || self.ip_rate_per_sec == 0
            || self.ip_limiter_capacity == 0
            || self.client_rate_burst == 0
            || self.client_rate_per_sec == 0
            || self.client_byte_burst == 0
            || self.client_bytes_per_sec == 0
            || self.host_rate_burst == 0
            || self.host_rate_per_sec == 0
            || self.host_byte_burst == 0
            || self.host_bytes_per_sec == 0
            || self.replay_cache_capacity == 0
        {
            return Err(ConfigError::InvalidBounds);
        }
        if self.auth_timeout.is_zero()
            || self.header_read_timeout.is_zero()
            || self.ws_write_timeout.is_zero()
            || self.handover_timeout.is_zero()
            || self.idle_timeout.is_zero()
            || self.ping_interval.is_zero()
            || self.drain_timeout.is_zero()
            || self.replay_ttl_secs == 0
        {
            return Err(ConfigError::InvalidDuration);
        }
        match &self.host_auth {
            HostAuthMode::Ed25519Allowlist { host_public_keys } => {
                if host_public_keys.is_empty() {
                    return Err(ConfigError::EmptyHostAllowlist);
                }
                for host_id in host_public_keys.keys() {
                    if !crate::relay_protocol::is_valid_id(host_id) {
                        return Err(ConfigError::InvalidHostId);
                    }
                }
            }
            HostAuthMode::HmacAllowlist { host_secrets } => {
                if host_secrets.is_empty() {
                    return Err(ConfigError::EmptyHostAllowlist);
                }
                let mut seen_digests = HashSet::with_capacity(host_secrets.len());
                for (host_id, secret) in host_secrets {
                    if !crate::relay_protocol::is_valid_id(host_id) {
                        return Err(ConfigError::InvalidHostId);
                    }
                    if secret.len() < MIN_SHARED_SECRET_BYTES {
                        return Err(ConfigError::WeakSharedSecret);
                    }
                    let digest: [u8; 32] = Sha256::digest(secret.as_bytes()).into();
                    if !seen_digests.insert(digest) {
                        return Err(ConfigError::DuplicateHostSecret);
                    }
                }
            }
        }
        match &self.client_ticket_secret {
            Some(secret) => {
                if secret.len() < MIN_SHARED_SECRET_BYTES {
                    return Err(ConfigError::WeakSharedSecret);
                }
            }
            None => return Err(ConfigError::MissingClientTicketSecret),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_allowlist_rejects_duplicate_secrets_across_hosts() {
        let shared = SecretBytes::new(vec![0x42u8; MIN_SHARED_SECRET_BYTES]);
        let mut duplicate_hosts = HashMap::new();
        duplicate_hosts.insert("host-a".to_string(), shared.clone());
        duplicate_hosts.insert("host-b".to_string(), shared.clone());
        let mut dup_cfg =
            RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), duplicate_hosts);
        dup_cfg.client_ticket_secret =
            Some(SecretBytes::new(vec![0x99u8; MIN_SHARED_SECRET_BYTES]));
        assert!(matches!(
            dup_cfg.validate(),
            Err(ConfigError::DuplicateHostSecret)
        ));

        let mut distinct_hosts = HashMap::new();
        distinct_hosts.insert("host-a".to_string(), shared);
        distinct_hosts.insert(
            "host-b".to_string(),
            SecretBytes::new(vec![0x43u8; MIN_SHARED_SECRET_BYTES]),
        );
        let mut ok_cfg =
            RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), distinct_hosts);
        ok_cfg.client_ticket_secret = Some(SecretBytes::new(vec![0x99u8; MIN_SHARED_SECRET_BYTES]));
        assert!(ok_cfg.validate().is_ok());
    }
}
