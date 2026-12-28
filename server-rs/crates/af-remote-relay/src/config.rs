use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use zeroize::Zeroize;

pub const DEFAULT_MAX_FRAME_BYTES: usize = 256 * 1024;
pub const DEFAULT_MAX_CONTROL_FRAME_BYTES: usize = 4 * 1024;
pub const DEFAULT_MAX_HOSTS: usize = 1024;
pub const DEFAULT_MAX_CLIENTS_PER_HOST: usize = 32;
pub const DEFAULT_MAX_TOTAL_CLIENTS: usize = 8192;
pub const DEFAULT_MAX_QUEUE_DEPTH: usize = 64;
pub const DEFAULT_MAX_PENDING_AUTH: usize = 256;
pub const DEFAULT_AUTH_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(20);
pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_MAX_CLOCK_SKEW_SECS: u64 = 60;
pub const DEFAULT_IP_RATE_BURST: u32 = 30;
pub const DEFAULT_IP_RATE_PER_SEC: u32 = 10;
pub const DEFAULT_IP_LIMITER_CAPACITY: usize = 16_384;
pub const DEFAULT_HOST_RATE_BURST: u32 = 200;
pub const DEFAULT_HOST_RATE_PER_SEC: u32 = 100;
pub const DEFAULT_HOST_BYTE_BURST: u64 = 16 * 1024 * 1024;
pub const DEFAULT_HOST_BYTES_PER_SEC: u64 = 4 * 1024 * 1024;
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
    HmacSharedSecret {
        secret: SecretBytes,
        allowed_hosts: Option<Vec<String>>,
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
    pub max_pending_auth: usize,
    pub auth_timeout: Duration,
    pub idle_timeout: Duration,
    pub ping_interval: Duration,
    pub drain_timeout: Duration,
    pub max_clock_skew_secs: u64,
    pub ip_rate_burst: u32,
    pub ip_rate_per_sec: u32,
    pub ip_limiter_capacity: usize,
    pub host_rate_burst: u32,
    pub host_rate_per_sec: u32,
    pub host_byte_burst: u64,
    pub host_bytes_per_sec: u64,
    pub replay_cache_capacity: usize,
    pub replay_ttl_secs: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("max_frame_bytes must be between 1 and {DEFAULT_MAX_FRAME_BYTES}")]
    InvalidMaxFrameBytes,
    #[error("max_control_frame_bytes must be between 64 and 65536")]
    InvalidMaxControlFrameBytes,
    #[error("capacity and queue bounds must be greater than zero")]
    InvalidBounds,
    #[error("timeouts and intervals must be greater than zero")]
    InvalidDuration,
    #[error("ed25519 allowlist must not be empty")]
    EmptyHostAllowlist,
    #[error("shared secret must be at least {MIN_SHARED_SECRET_BYTES} bytes")]
    WeakSharedSecret,
    #[error("invalid host identifier in configuration")]
    InvalidHostId,
}

impl RelayConfig {
    pub fn with_ed25519_allowlist(
        bind_addr: SocketAddr,
        host_public_keys: HashMap<String, [u8; ED25519_PUBLIC_KEY_BYTES]>,
    ) -> Self {
        Self {
            bind_addr,
            host_auth: HostAuthMode::Ed25519Allowlist { host_public_keys },
            client_ticket_secret: None,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_control_frame_bytes: DEFAULT_MAX_CONTROL_FRAME_BYTES,
            max_hosts: DEFAULT_MAX_HOSTS,
            max_clients_per_host: DEFAULT_MAX_CLIENTS_PER_HOST,
            max_total_clients: DEFAULT_MAX_TOTAL_CLIENTS,
            max_queue_depth: DEFAULT_MAX_QUEUE_DEPTH,
            max_pending_auth: DEFAULT_MAX_PENDING_AUTH,
            auth_timeout: DEFAULT_AUTH_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            ping_interval: DEFAULT_PING_INTERVAL,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
            max_clock_skew_secs: DEFAULT_MAX_CLOCK_SKEW_SECS,
            ip_rate_burst: DEFAULT_IP_RATE_BURST,
            ip_rate_per_sec: DEFAULT_IP_RATE_PER_SEC,
            ip_limiter_capacity: DEFAULT_IP_LIMITER_CAPACITY,
            host_rate_burst: DEFAULT_HOST_RATE_BURST,
            host_rate_per_sec: DEFAULT_HOST_RATE_PER_SEC,
            host_byte_burst: DEFAULT_HOST_BYTE_BURST,
            host_bytes_per_sec: DEFAULT_HOST_BYTES_PER_SEC,
            replay_cache_capacity: DEFAULT_REPLAY_CACHE_CAPACITY,
            replay_ttl_secs: DEFAULT_CLIENT_TICKET_TTL_SECS * 2,
        }
    }

    pub fn with_hmac_secret(bind_addr: SocketAddr, secret: SecretBytes) -> Self {
        Self {
            bind_addr,
            host_auth: HostAuthMode::HmacSharedSecret {
                secret,
                allowed_hosts: None,
            },
            client_ticket_secret: None,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_control_frame_bytes: DEFAULT_MAX_CONTROL_FRAME_BYTES,
            max_hosts: DEFAULT_MAX_HOSTS,
            max_clients_per_host: DEFAULT_MAX_CLIENTS_PER_HOST,
            max_total_clients: DEFAULT_MAX_TOTAL_CLIENTS,
            max_queue_depth: DEFAULT_MAX_QUEUE_DEPTH,
            max_pending_auth: DEFAULT_MAX_PENDING_AUTH,
            auth_timeout: DEFAULT_AUTH_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            ping_interval: DEFAULT_PING_INTERVAL,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
            max_clock_skew_secs: DEFAULT_MAX_CLOCK_SKEW_SECS,
            ip_rate_burst: DEFAULT_IP_RATE_BURST,
            ip_rate_per_sec: DEFAULT_IP_RATE_PER_SEC,
            ip_limiter_capacity: DEFAULT_IP_LIMITER_CAPACITY,
            host_rate_burst: DEFAULT_HOST_RATE_BURST,
            host_rate_per_sec: DEFAULT_HOST_RATE_PER_SEC,
            host_byte_burst: DEFAULT_HOST_BYTE_BURST,
            host_bytes_per_sec: DEFAULT_HOST_BYTES_PER_SEC,
            replay_cache_capacity: DEFAULT_REPLAY_CACHE_CAPACITY,
            replay_ttl_secs: DEFAULT_CLIENT_TICKET_TTL_SECS * 2,
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.max_frame_bytes == 0 || self.max_frame_bytes > DEFAULT_MAX_FRAME_BYTES {
            return Err(ConfigError::InvalidMaxFrameBytes);
        }
        if self.max_control_frame_bytes < 64 || self.max_control_frame_bytes > 65_536 {
            return Err(ConfigError::InvalidMaxControlFrameBytes);
        }
        if self.max_hosts == 0
            || self.max_clients_per_host == 0
            || self.max_total_clients == 0
            || self.max_queue_depth == 0
            || self.max_pending_auth == 0
            || self.ip_rate_burst == 0
            || self.ip_rate_per_sec == 0
            || self.ip_limiter_capacity == 0
            || self.host_rate_burst == 0
            || self.host_rate_per_sec == 0
            || self.host_byte_burst == 0
            || self.host_bytes_per_sec == 0
            || self.replay_cache_capacity == 0
        {
            return Err(ConfigError::InvalidBounds);
        }
        if self.auth_timeout.is_zero()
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
            HostAuthMode::HmacSharedSecret {
                secret,
                allowed_hosts,
            } => {
                if secret.len() < MIN_SHARED_SECRET_BYTES {
                    return Err(ConfigError::WeakSharedSecret);
                }
                if let Some(hosts) = allowed_hosts {
                    if hosts.is_empty() {
                        return Err(ConfigError::EmptyHostAllowlist);
                    }
                    for host_id in hosts {
                        if !crate::relay_protocol::is_valid_id(host_id) {
                            return Err(ConfigError::InvalidHostId);
                        }
                    }
                }
            }
        }
        if let Some(secret) = &self.client_ticket_secret
            && secret.len() < MIN_SHARED_SECRET_BYTES
        {
            return Err(ConfigError::WeakSharedSecret);
        }
        Ok(())
    }
}
