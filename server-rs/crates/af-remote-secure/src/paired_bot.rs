use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use af_protocol::{
    PAIRED_BOT_CODE_RANDOM_BYTES, PAIRED_BOT_DEFAULT_ACCESS_TTL_MS, PAIRED_BOT_DEFAULT_ENABLED,
    PAIRED_BOT_DEFAULT_REFRESH_TTL_MS, PAIRED_BOT_MAX_CODE_LEN, PAIRED_BOT_MAX_PAIRING_TTL_MS,
    PAIRED_BOT_TOKEN_RANDOM_BYTES, PAIRED_BOT_TOOL_POLICY_NO_TOOLS,
    PAIRED_BOT_WRITE_MODE_READ_ONLY, PairedBotAvailability, PairedBotGrantType, PairedBotMessage,
    PairedBotPairingRequest, PairedBotRosterEntry, PairedBotToolPolicy, PairedBotTurnRequest,
    PairedBotTurnResponse, PairedBotValidationError, PairedBotWriteMode, REMOTE_SHA256_LEN,
    validate_allowed_room_ids, validate_paired_bot_id, validate_pkce_challenge_s256,
};
use ring::digest::SHA256;
use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::dpop::{base64url_encode, verify_pkce_s256};

const PAIRING_CODE_HASH_DOMAIN: &[u8] = b"nara-paired-bot-code-v1\0";
const ACCESS_TOKEN_HASH_DOMAIN: &[u8] = b"nara-paired-bot-access-v1\0";
const REFRESH_TOKEN_HASH_DOMAIN: &[u8] = b"nara-paired-bot-refresh-v1\0";
const PAIRING_CODE_PREFIX: &str = "pb_code_";
const ACCESS_TOKEN_PREFIX: &str = "pb_at_";
const REFRESH_TOKEN_PREFIX: &str = "pb_rt_";
const ID_RANDOM_BYTES: usize = 16;
const DEFAULT_MAX_PAIRING_ATTEMPTS: u32 = 5;
const DEFAULT_MAX_ACTIVE_CODES: usize = 256;
const MAX_STORED_TOKENS: usize = 8_192;
const MAX_CONSUMED_REFRESH_PER_FAMILY: usize = 32;
const MAX_GLOBAL_CONSUMED_REFRESH_TOKENS: usize = MAX_STORED_TOKENS / 2;
const MAX_REFRESH_TOKEN_TTL_MS: u64 = 30 * 24 * 60 * 60 * 1_000;
const UNKNOWN_CODE_WINDOW_MS: u64 = 60 * 1_000;
const MAX_UNKNOWN_CODE_ATTEMPTS_CAP: usize = 64;

const fn base64url_encoded_len(raw_bytes: usize) -> usize {
    (raw_bytes * 8).div_ceil(6)
}

const PAIRING_CODE_ENCODED_LEN: usize =
    PAIRING_CODE_PREFIX.len() + base64url_encoded_len(PAIRED_BOT_CODE_RANDOM_BYTES);
const ACCESS_TOKEN_ENCODED_LEN: usize =
    ACCESS_TOKEN_PREFIX.len() + base64url_encoded_len(PAIRED_BOT_TOKEN_RANDOM_BYTES);
const REFRESH_TOKEN_ENCODED_LEN: usize =
    REFRESH_TOKEN_PREFIX.len() + base64url_encoded_len(PAIRED_BOT_TOKEN_RANDOM_BYTES);

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PairedBotError {
    #[error("external paired bot bridge is disabled")]
    FeatureDisabled,
    #[error("invalid paired bot configuration: {0}")]
    InvalidConfig(&'static str),
    #[error("validation failed: {0}")]
    Validation(#[from] PairedBotValidationError),
    #[error("bot_id is already paired")]
    BotIdTaken,
    #[error("paired bot not found")]
    BotNotFound,
    #[error("pairing code is invalid")]
    PairingCodeInvalid,
    #[error("pairing code has expired")]
    PairingCodeExpired,
    #[error("pairing code was already consumed")]
    PairingCodeConsumed,
    #[error("pairing code attempts exhausted")]
    TooManyAttempts,
    #[error("pkce verification failed")]
    PkceInvalid,
    #[error("paired bot token is invalid")]
    TokenInvalid,
    #[error("paired bot token has expired")]
    TokenExpired,
    #[error("refresh token replay detected; token family revoked")]
    RefreshTokenReplayed,
    #[error("paired bot has been revoked")]
    BotRevoked,
    #[error("paired bot is unavailable")]
    BotUnavailable(PairedBotAvailability),
    #[error("stale pairing_epoch: expected {expected}, got {got}")]
    StalePairingEpoch { expected: u64, got: u64 },
    #[error("bot_id does not match token or request")]
    BotIdMismatch,
    #[error("turn_id does not match request")]
    TurnIdMismatch,
    #[error("room_id is not allowed for this paired bot")]
    RoomNotAllowed,
    #[error("write_mode escalation rejected")]
    WriteModeEscalation,
    #[error("tool_policy escalation rejected")]
    ToolPolicyEscalation,
    #[error("host access escalation rejected")]
    HostAccessEscalation,
    #[error("secret leakage detected in paired bot response")]
    SecretLeakDetected,
    #[error("paired bot cache is full")]
    CacheFull,
    #[error("random source failure")]
    RngFailed,
    #[error("epoch counter exhausted")]
    CounterExhausted,
    #[error("internal paired bot state error")]
    InternalState,
}

impl PairedBotError {
    pub const fn http_status(&self) -> u16 {
        match self {
            Self::FeatureDisabled
            | Self::BotRevoked
            | Self::BotIdMismatch
            | Self::TurnIdMismatch
            | Self::RoomNotAllowed
            | Self::WriteModeEscalation
            | Self::ToolPolicyEscalation
            | Self::HostAccessEscalation
            | Self::SecretLeakDetected => 403,
            Self::InvalidConfig(_) | Self::Validation(_) | Self::PkceInvalid => 400,
            Self::BotIdTaken | Self::BotUnavailable(_) | Self::StalePairingEpoch { .. } => 409,
            Self::BotNotFound => 404,
            Self::PairingCodeInvalid
            | Self::TokenInvalid
            | Self::TokenExpired
            | Self::RefreshTokenReplayed => 401,
            Self::PairingCodeExpired | Self::PairingCodeConsumed => 410,
            Self::TooManyAttempts | Self::CacheFull => 429,
            Self::RngFailed | Self::CounterExhausted | Self::InternalState => 500,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PairedBotSecret(Zeroizing<String>);

impl PairedBotSecret {
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for PairedBotSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedBotConfig {
    pub enabled: bool,
    pub pairing_ttl_ms: u64,
    pub access_token_ttl_ms: u64,
    pub refresh_token_ttl_ms: u64,
    pub max_pairing_attempts: u32,
    pub max_active_codes: usize,
}

impl Default for PairedBotConfig {
    fn default() -> Self {
        Self {
            enabled: PAIRED_BOT_DEFAULT_ENABLED,
            pairing_ttl_ms: PAIRED_BOT_MAX_PAIRING_TTL_MS,
            access_token_ttl_ms: PAIRED_BOT_DEFAULT_ACCESS_TTL_MS,
            refresh_token_ttl_ms: PAIRED_BOT_DEFAULT_REFRESH_TTL_MS,
            max_pairing_attempts: DEFAULT_MAX_PAIRING_ATTEMPTS,
            max_active_codes: DEFAULT_MAX_ACTIVE_CODES,
        }
    }
}

impl PairedBotConfig {
    pub fn validate(&self) -> Result<(), PairedBotError> {
        if self.pairing_ttl_ms == 0 || self.pairing_ttl_ms > PAIRED_BOT_MAX_PAIRING_TTL_MS {
            return Err(PairedBotError::InvalidConfig("pairing_ttl_ms"));
        }
        if self.refresh_token_ttl_ms == 0 || self.refresh_token_ttl_ms > MAX_REFRESH_TOKEN_TTL_MS {
            return Err(PairedBotError::InvalidConfig("refresh_token_ttl_ms"));
        }
        if self.access_token_ttl_ms == 0
            || self.access_token_ttl_ms > PAIRED_BOT_DEFAULT_REFRESH_TTL_MS
            || self.access_token_ttl_ms > self.refresh_token_ttl_ms
        {
            return Err(PairedBotError::InvalidConfig("access_token_ttl_ms"));
        }
        if self.max_pairing_attempts == 0 {
            return Err(PairedBotError::InvalidConfig("max_pairing_attempts"));
        }
        if self.max_active_codes == 0 || self.max_active_codes > MAX_STORED_TOKENS {
            return Err(PairedBotError::InvalidConfig("max_active_codes"));
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct IssuedPairingCode {
    pub code_id: String,
    pub code: PairedBotSecret,
    pub grant_type: PairedBotGrantType,
    pub target_bot_id: Option<String>,
    pub code_challenge_s256: Option<String>,
    pub allowed_room_ids: Vec<String>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

impl fmt::Debug for IssuedPairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedPairingCode")
            .field("code_id", &self.code_id)
            .field("code", &"[REDACTED]")
            .field("grant_type", &self.grant_type)
            .field("target_bot_id", &self.target_bot_id)
            .field("code_challenge_s256", &self.code_challenge_s256)
            .field("allowed_room_ids", &self.allowed_room_ids)
            .field("issued_at_ms", &self.issued_at_ms)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PairedBotTokenPair {
    pub bot_id: String,
    pub pairing_epoch: u64,
    pub token_family_id: String,
    pub access_token: PairedBotSecret,
    pub access_expires_at_ms: u64,
    pub refresh_token: PairedBotSecret,
    pub refresh_expires_at_ms: u64,
    pub write_mode: PairedBotWriteMode,
    pub tool_policy: PairedBotToolPolicy,
}

impl fmt::Debug for PairedBotTokenPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedBotTokenPair")
            .field("bot_id", &self.bot_id)
            .field("pairing_epoch", &self.pairing_epoch)
            .field("token_family_id", &self.token_family_id)
            .field("access_token", &"[REDACTED]")
            .field("access_expires_at_ms", &self.access_expires_at_ms)
            .field("refresh_token", &"[REDACTED]")
            .field("refresh_expires_at_ms", &self.refresh_expires_at_ms)
            .field("write_mode", &self.write_mode)
            .field("tool_policy", &self.tool_policy)
            .finish()
    }
}

pub trait PairedBotTransport {
    fn send_turn(
        &mut self,
        request: &PairedBotTurnRequest,
    ) -> Result<PairedBotTurnResponse, PairedBotError>;
}

struct StoredPairingCode {
    code_hash: Zeroizing<[u8; REMOTE_SHA256_LEN]>,
    grant_type: PairedBotGrantType,
    target_bot_id: Option<String>,
    code_challenge_s256: Option<String>,
    allowed_room_ids: Vec<String>,
    issued_at_ms: u64,
    expires_at_ms: u64,
    attempts: u32,
    consumed: bool,
}

impl fmt::Debug for StoredPairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredPairingCode")
            .field("code_hash", &"[REDACTED]")
            .field("grant_type", &self.grant_type)
            .field("target_bot_id", &self.target_bot_id)
            .field("issued_at_ms", &self.issued_at_ms)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("attempts", &self.attempts)
            .field("consumed", &self.consumed)
            .finish()
    }
}

struct StoredAccessToken {
    token_hash: Zeroizing<[u8; REMOTE_SHA256_LEN]>,
    bot_id: String,
    pairing_epoch: u64,
    token_family_id: String,
    expires_at_ms: u64,
    revoked: bool,
}

impl fmt::Debug for StoredAccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredAccessToken")
            .field("token_hash", &"[REDACTED]")
            .field("bot_id", &self.bot_id)
            .field("pairing_epoch", &self.pairing_epoch)
            .field("token_family_id", &self.token_family_id)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("revoked", &self.revoked)
            .finish()
    }
}

struct StoredRefreshToken {
    token_hash: Zeroizing<[u8; REMOTE_SHA256_LEN]>,
    bot_id: String,
    pairing_epoch: u64,
    token_family_id: String,
    expires_at_ms: u64,
    consumed: bool,
    revoked: bool,
}

impl fmt::Debug for StoredRefreshToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredRefreshToken")
            .field("token_hash", &"[REDACTED]")
            .field("bot_id", &self.bot_id)
            .field("pairing_epoch", &self.pairing_epoch)
            .field("token_family_id", &self.token_family_id)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("consumed", &self.consumed)
            .field("revoked", &self.revoked)
            .finish()
    }
}

struct PairedBotRecord {
    bot_id: String,
    display_name: String,
    role: String,
    avatar: Option<String>,
    color: Option<String>,
    removed: bool,
    revoked_at_ms: Option<u64>,
    availability: PairedBotAvailability,
    pairing_epoch: u64,
    write_mode: PairedBotWriteMode,
    tool_policy: PairedBotToolPolicy,
    allowed_room_ids: Vec<String>,
}

impl PairedBotRecord {
    fn to_roster_entry(&self) -> PairedBotRosterEntry {
        PairedBotRosterEntry {
            bot_id: self.bot_id.clone(),
            display_name: self.display_name.clone(),
            role: self.role.clone(),
            avatar: self.avatar.clone(),
            color: self.color.clone(),
            removed: self.removed,
            availability: self.availability.clone(),
            pairing_epoch: self.pairing_epoch,
            write_mode: self.write_mode,
            tool_policy: self.tool_policy,
            allowed_room_ids: self.allowed_room_ids.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedBotRecordSnapshot {
    pub bot_id: String,
    pub display_name: String,
    pub role: String,
    pub avatar: Option<String>,
    pub color: Option<String>,
    pub removed: bool,
    pub revoked_at_ms: Option<u64>,
    pub availability: PairedBotAvailability,
    pub pairing_epoch: u64,
    pub write_mode: PairedBotWriteMode,
    pub tool_policy: PairedBotToolPolicy,
    pub allowed_room_ids: Vec<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct StoredPairingCodeSnapshot {
    pub code_hash: [u8; REMOTE_SHA256_LEN],
    pub grant_type: PairedBotGrantType,
    pub target_bot_id: Option<String>,
    pub code_challenge_s256: Option<String>,
    pub allowed_room_ids: Vec<String>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub attempts: u32,
    pub consumed: bool,
}

impl fmt::Debug for StoredPairingCodeSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredPairingCodeSnapshot")
            .field("code_hash", &"[REDACTED]")
            .field("grant_type", &self.grant_type)
            .field("target_bot_id", &self.target_bot_id)
            .field("issued_at_ms", &self.issued_at_ms)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("attempts", &self.attempts)
            .field("consumed", &self.consumed)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct StoredTokenSnapshot {
    pub token_hash: [u8; REMOTE_SHA256_LEN],
    pub bot_id: String,
    pub pairing_epoch: u64,
    pub token_family_id: String,
    pub expires_at_ms: u64,
    pub consumed: bool,
    pub revoked: bool,
}

impl fmt::Debug for StoredTokenSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredTokenSnapshot")
            .field("token_hash", &"[REDACTED]")
            .field("bot_id", &self.bot_id)
            .field("pairing_epoch", &self.pairing_epoch)
            .field("token_family_id", &self.token_family_id)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("consumed", &self.consumed)
            .field("revoked", &self.revoked)
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PairedBotRegistrySnapshot {
    pub high_water_now_ms: u64,
    pub codes: Vec<StoredPairingCodeSnapshot>,
    pub bots: Vec<PairedBotRecordSnapshot>,
    pub access_tokens: Vec<StoredTokenSnapshot>,
    pub refresh_tokens: Vec<StoredTokenSnapshot>,
}

pub struct PairedBotRegistry {
    config: PairedBotConfig,
    high_water_now_ms: u64,
    codes: Vec<StoredPairingCode>,
    unknown_code_attempts: Vec<u64>,
    bots: BTreeMap<String, PairedBotRecord>,
    access_tokens: Vec<StoredAccessToken>,
    refresh_tokens: Vec<StoredRefreshToken>,
}

impl fmt::Debug for PairedBotRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedBotRegistry")
            .field("enabled", &self.config.enabled)
            .field("code_count", &self.codes.len())
            .field(
                "unknown_code_attempt_count",
                &self.unknown_code_attempts.len(),
            )
            .field("bot_count", &self.bots.len())
            .field("access_token_count", &self.access_tokens.len())
            .field("refresh_token_count", &self.refresh_tokens.len())
            .finish()
    }
}

impl PairedBotRegistry {
    pub fn disabled() -> Self {
        Self {
            config: PairedBotConfig::default(),
            high_water_now_ms: 0,
            codes: Vec::new(),
            unknown_code_attempts: Vec::new(),
            bots: BTreeMap::new(),
            access_tokens: Vec::new(),
            refresh_tokens: Vec::new(),
        }
    }

    pub fn new(config: PairedBotConfig) -> Result<Self, PairedBotError> {
        config.validate()?;
        Ok(Self {
            config,
            high_water_now_ms: 0,
            codes: Vec::new(),
            unknown_code_attempts: Vec::new(),
            bots: BTreeMap::new(),
            access_tokens: Vec::new(),
            refresh_tokens: Vec::new(),
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn config(&self) -> &PairedBotConfig {
        &self.config
    }

    pub fn check_public_text(
        &self,
        field: &str,
        active_access_token: Option<&str>,
    ) -> Result<(), PairedBotError> {
        self.check_public_text_safety(field, active_access_token)
    }

    pub fn contains_loopback(text: &str) -> bool {
        contains_loopback_address(text)
    }

    pub fn contains_secret_prefix(text: &str) -> bool {
        text.contains(PAIRING_CODE_PREFIX)
            || text.contains(ACCESS_TOKEN_PREFIX)
            || text.contains(REFRESH_TOKEN_PREFIX)
    }

    pub fn prune_expired(&mut self, now_ms: u64) {
        let effective_now = self.advance_clock(now_ms);
        self.prune_expired_codes(effective_now);
        self.prune_tokens(effective_now);
    }

    pub fn code_hash_for(code: &str) -> [u8; REMOTE_SHA256_LEN] {
        *hash_with_domain(PAIRING_CODE_HASH_DOMAIN, code.as_bytes())
    }

    pub fn access_token_hash_for(access_token: &str) -> [u8; REMOTE_SHA256_LEN] {
        *hash_with_domain(ACCESS_TOKEN_HASH_DOMAIN, access_token.as_bytes())
    }

    pub fn is_access_token_hash_active(
        &self,
        bot_id: &str,
        pairing_epoch: u64,
        token_hash: &[u8; REMOTE_SHA256_LEN],
        now_ms: u64,
    ) -> bool {
        let effective_now = now_ms.max(self.high_water_now_ms);
        let Some(token_idx) = find_access_token_index(&self.access_tokens, token_hash) else {
            return false;
        };
        let token = &self.access_tokens[token_idx];
        if token.bot_id != bot_id
            || token.pairing_epoch != pairing_epoch
            || token.revoked
            || effective_now >= token.expires_at_ms
        {
            return false;
        }
        self.bots.get(bot_id).is_some_and(|bot| {
            !bot.removed
                && bot.availability != PairedBotAvailability::Revoked
                && bot.pairing_epoch == pairing_epoch
        })
    }

    pub fn sanitize_public_error_message(
        &self,
        message: &str,
        active_access_token: Option<&str>,
    ) -> String {
        if self
            .check_public_text_safety(message, active_access_token)
            .is_err()
        {
            "redacted sensitive paired bot error".to_owned()
        } else {
            message.to_owned()
        }
    }

    pub fn export_snapshot(&self) -> PairedBotRegistrySnapshot {
        let codes = self
            .codes
            .iter()
            .map(|c| StoredPairingCodeSnapshot {
                code_hash: *c.code_hash,
                grant_type: c.grant_type,
                target_bot_id: c.target_bot_id.clone(),
                code_challenge_s256: c.code_challenge_s256.clone(),
                allowed_room_ids: c.allowed_room_ids.clone(),
                issued_at_ms: c.issued_at_ms,
                expires_at_ms: c.expires_at_ms,
                attempts: c.attempts,
                consumed: c.consumed,
            })
            .collect();
        let bots = self
            .bots
            .values()
            .map(|b| PairedBotRecordSnapshot {
                bot_id: b.bot_id.clone(),
                display_name: b.display_name.clone(),
                role: b.role.clone(),
                avatar: b.avatar.clone(),
                color: b.color.clone(),
                removed: b.removed,
                revoked_at_ms: b.revoked_at_ms,
                availability: b.availability.clone(),
                pairing_epoch: b.pairing_epoch,
                write_mode: b.write_mode,
                tool_policy: b.tool_policy,
                allowed_room_ids: b.allowed_room_ids.clone(),
            })
            .collect();
        let access_tokens = self
            .access_tokens
            .iter()
            .map(|t| StoredTokenSnapshot {
                token_hash: *t.token_hash,
                bot_id: t.bot_id.clone(),
                pairing_epoch: t.pairing_epoch,
                token_family_id: t.token_family_id.clone(),
                expires_at_ms: t.expires_at_ms,
                consumed: false,
                revoked: t.revoked,
            })
            .collect();
        let refresh_tokens = self
            .refresh_tokens
            .iter()
            .map(|t| StoredTokenSnapshot {
                token_hash: *t.token_hash,
                bot_id: t.bot_id.clone(),
                pairing_epoch: t.pairing_epoch,
                token_family_id: t.token_family_id.clone(),
                expires_at_ms: t.expires_at_ms,
                consumed: t.consumed,
                revoked: t.revoked,
            })
            .collect();
        PairedBotRegistrySnapshot {
            high_water_now_ms: self.high_water_now_ms,
            codes,
            bots,
            access_tokens,
            refresh_tokens,
        }
    }

    pub fn restore_snapshot(
        config: PairedBotConfig,
        snapshot: PairedBotRegistrySnapshot,
    ) -> Result<Self, PairedBotError> {
        config.validate()?;
        let mut codes = Vec::with_capacity(snapshot.codes.len());
        for c in snapshot.codes {
            if !matches!(
                c.grant_type,
                PairedBotGrantType::Pairing | PairedBotGrantType::AuthorizationCode
            ) {
                return Err(PairedBotError::InternalState);
            }
            validate_allowed_room_ids(&c.allowed_room_ids)?;
            if let Some(ref bot_id) = c.target_bot_id {
                validate_paired_bot_id(bot_id)?;
            }
            if let Some(ref challenge) = c.code_challenge_s256 {
                validate_pkce_challenge_s256(challenge)?;
            }
            codes.push(StoredPairingCode {
                code_hash: Zeroizing::new(c.code_hash),
                grant_type: c.grant_type,
                target_bot_id: c.target_bot_id,
                code_challenge_s256: c.code_challenge_s256,
                allowed_room_ids: c.allowed_room_ids,
                issued_at_ms: c.issued_at_ms,
                expires_at_ms: c.expires_at_ms,
                attempts: c.attempts,
                consumed: c.consumed,
            });
        }
        let mut bots = BTreeMap::new();
        for b in snapshot.bots {
            validate_paired_bot_id(&b.bot_id)?;
            validate_allowed_room_ids(&b.allowed_room_ids)?;
            b.availability.validate()?;
            if b.pairing_epoch == 0 {
                return Err(PairedBotError::Validation(
                    PairedBotValidationError::InvalidPairingEpoch,
                ));
            }
            let removed = b.removed || b.availability == PairedBotAvailability::Revoked;
            let availability = if removed {
                PairedBotAvailability::Revoked
            } else {
                b.availability
            };
            bots.insert(
                b.bot_id.clone(),
                PairedBotRecord {
                    bot_id: b.bot_id,
                    display_name: b.display_name,
                    role: b.role,
                    avatar: b.avatar,
                    color: b.color,
                    removed,
                    revoked_at_ms: b.revoked_at_ms,
                    availability,
                    pairing_epoch: b.pairing_epoch,
                    write_mode: PairedBotWriteMode::ReadOnly,
                    tool_policy: PairedBotToolPolicy::NoTools,
                    allowed_room_ids: b.allowed_room_ids,
                },
            );
        }
        if snapshot.access_tokens.len() > MAX_STORED_TOKENS
            || snapshot.refresh_tokens.len() > MAX_STORED_TOKENS
        {
            return Err(PairedBotError::CacheFull);
        }
        let mut access_tokens = Vec::with_capacity(snapshot.access_tokens.len());
        for t in snapshot.access_tokens {
            validate_paired_bot_id(&t.bot_id)?;
            if t.pairing_epoch == 0 {
                return Err(PairedBotError::Validation(
                    PairedBotValidationError::InvalidPairingEpoch,
                ));
            }
            access_tokens.push(StoredAccessToken {
                token_hash: Zeroizing::new(t.token_hash),
                bot_id: t.bot_id,
                pairing_epoch: t.pairing_epoch,
                token_family_id: t.token_family_id,
                expires_at_ms: t.expires_at_ms,
                revoked: t.revoked,
            });
        }
        let mut refresh_tokens = Vec::with_capacity(snapshot.refresh_tokens.len());
        for t in snapshot.refresh_tokens {
            validate_paired_bot_id(&t.bot_id)?;
            if t.pairing_epoch == 0 {
                return Err(PairedBotError::Validation(
                    PairedBotValidationError::InvalidPairingEpoch,
                ));
            }
            refresh_tokens.push(StoredRefreshToken {
                token_hash: Zeroizing::new(t.token_hash),
                bot_id: t.bot_id,
                pairing_epoch: t.pairing_epoch,
                token_family_id: t.token_family_id,
                expires_at_ms: t.expires_at_ms,
                consumed: t.consumed,
                revoked: t.revoked,
            });
        }
        Ok(Self {
            config,
            high_water_now_ms: snapshot.high_water_now_ms,
            codes,
            unknown_code_attempts: Vec::new(),
            bots,
            access_tokens,
            refresh_tokens,
        })
    }

    pub fn issue_pairing_code(
        &mut self,
        allowed_room_ids: Vec<String>,
        ttl_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<IssuedPairingCode, PairedBotError> {
        self.issue_code_internal(
            PairedBotGrantType::Pairing,
            None,
            None,
            allowed_room_ids,
            ttl_ms,
            now_ms,
        )
    }

    pub fn issue_reconnect_code(
        &mut self,
        bot_id: String,
        allowed_room_ids: Vec<String>,
        ttl_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<IssuedPairingCode, PairedBotError> {
        self.ensure_bot_is_revoked(&bot_id)?;
        self.issue_code_internal(
            PairedBotGrantType::Pairing,
            Some(bot_id),
            None,
            allowed_room_ids,
            ttl_ms,
            now_ms,
        )
    }

    pub fn issue_authorization_code(
        &mut self,
        code_challenge_s256: String,
        allowed_room_ids: Vec<String>,
        ttl_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<IssuedPairingCode, PairedBotError> {
        self.require_enabled()?;
        validate_pkce_challenge_s256(&code_challenge_s256)?;
        self.issue_code_internal(
            PairedBotGrantType::AuthorizationCode,
            None,
            Some(code_challenge_s256),
            allowed_room_ids,
            ttl_ms,
            now_ms,
        )
    }

    pub fn issue_reconnect_authorization_code(
        &mut self,
        bot_id: String,
        code_challenge_s256: String,
        allowed_room_ids: Vec<String>,
        ttl_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<IssuedPairingCode, PairedBotError> {
        self.ensure_bot_is_revoked(&bot_id)?;
        validate_pkce_challenge_s256(&code_challenge_s256)?;
        self.issue_code_internal(
            PairedBotGrantType::AuthorizationCode,
            Some(bot_id),
            Some(code_challenge_s256),
            allowed_room_ids,
            ttl_ms,
            now_ms,
        )
    }

    fn ensure_bot_is_revoked(&self, bot_id: &str) -> Result<(), PairedBotError> {
        self.require_enabled()?;
        validate_paired_bot_id(bot_id)?;
        match self.bots.get(bot_id) {
            Some(b) if b.removed || b.availability == PairedBotAvailability::Revoked => Ok(()),
            Some(_) => Err(PairedBotError::BotIdTaken),
            None => Err(PairedBotError::BotNotFound),
        }
    }

    fn issue_code_internal(
        &mut self,
        grant_type: PairedBotGrantType,
        target_bot_id: Option<String>,
        code_challenge_s256: Option<String>,
        allowed_room_ids: Vec<String>,
        ttl_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<IssuedPairingCode, PairedBotError> {
        self.require_enabled()?;
        if let Some(ref bot_id) = target_bot_id {
            validate_paired_bot_id(bot_id)?;
            self.check_public_text_safety(bot_id, None)?;
        }
        validate_allowed_room_ids(&allowed_room_ids)?;
        for room_id in &allowed_room_ids {
            self.check_public_text_safety(room_id, None)?;
        }
        let effective_ttl = ttl_ms.unwrap_or(self.config.pairing_ttl_ms);
        if effective_ttl == 0 || effective_ttl > PAIRED_BOT_MAX_PAIRING_TTL_MS {
            return Err(PairedBotError::InvalidConfig("pairing_ttl_ms"));
        }
        let effective_now = self.advance_clock(now_ms);
        let expires_at_ms = effective_now
            .checked_add(effective_ttl)
            .ok_or(PairedBotError::CounterExhausted)?;
        self.prune_expired_codes(effective_now);
        if self.codes.len() >= self.config.max_active_codes {
            return Err(PairedBotError::CacheFull);
        }
        let code_id = random_id()?;
        let code_raw = random_prefixed_secret(PAIRING_CODE_PREFIX, PAIRED_BOT_CODE_RANDOM_BYTES)?;
        let code_hash = hash_with_domain(PAIRING_CODE_HASH_DOMAIN, code_raw.expose().as_bytes());
        self.codes.push(StoredPairingCode {
            code_hash,
            grant_type,
            target_bot_id: target_bot_id.clone(),
            code_challenge_s256: code_challenge_s256.clone(),
            allowed_room_ids: allowed_room_ids.clone(),
            issued_at_ms: effective_now,
            expires_at_ms,
            attempts: 0,
            consumed: false,
        });
        Ok(IssuedPairingCode {
            code_id,
            code: code_raw,
            grant_type,
            target_bot_id,
            code_challenge_s256,
            allowed_room_ids,
            issued_at_ms: effective_now,
            expires_at_ms,
        })
    }

    pub fn exchange_pairing_code(
        &mut self,
        req: &PairedBotPairingRequest,
        now_ms: u64,
    ) -> Result<PairedBotTokenPair, PairedBotError> {
        self.require_enabled()?;
        let effective_now = self.advance_clock(now_ms);
        if !matches!(
            req.grant_type,
            PairedBotGrantType::Pairing | PairedBotGrantType::AuthorizationCode
        ) {
            return Err(PairedBotError::Validation(
                PairedBotValidationError::InvalidCode,
            ));
        }
        let code = req.code.as_deref().ok_or(PairedBotError::Validation(
            PairedBotValidationError::MissingField("code"),
        ))?;
        if code.is_empty()
            || code.len() > PAIRED_BOT_MAX_CODE_LEN
            || !code.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(PairedBotError::Validation(
                PairedBotValidationError::InvalidCode,
            ));
        }
        let candidate_hash = hash_with_domain(PAIRING_CODE_HASH_DOMAIN, code.as_bytes());
        let Some(code_idx) = find_pairing_code_index(&self.codes, &candidate_hash) else {
            self.prune_unknown_code_attempts(effective_now);
            if self.unknown_code_attempts.len() >= self.max_unknown_code_attempts() {
                return Err(PairedBotError::TooManyAttempts);
            }
            self.unknown_code_attempts.push(effective_now);
            return Err(PairedBotError::PairingCodeInvalid);
        };

        if self.codes[code_idx].consumed {
            return Err(PairedBotError::PairingCodeConsumed);
        }
        if effective_now >= self.codes[code_idx].expires_at_ms {
            return Err(PairedBotError::PairingCodeExpired);
        }
        if self.codes[code_idx].attempts >= self.config.max_pairing_attempts {
            return Err(PairedBotError::TooManyAttempts);
        }
        if let Err(err) = req.validate() {
            self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
            return Err(PairedBotError::Validation(err));
        }
        if self.codes[code_idx].grant_type != req.grant_type {
            self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
            return Err(PairedBotError::PairingCodeInvalid);
        }
        if req.grant_type == PairedBotGrantType::AuthorizationCode {
            let expected_challenge = match self.codes[code_idx].code_challenge_s256.as_deref() {
                Some(c) => c,
                None => {
                    self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
                    return Err(PairedBotError::PkceInvalid);
                }
            };
            let verifier = req
                .code_verifier
                .as_deref()
                .ok_or(PairedBotError::Validation(
                    PairedBotValidationError::MissingField("codeVerifier"),
                ))?;
            if let Some(claimed_challenge) = req.code_challenge_s256.as_deref() {
                let matches: bool = claimed_challenge
                    .as_bytes()
                    .ct_eq(expected_challenge.as_bytes())
                    .into();
                if !matches {
                    self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
                    return Err(PairedBotError::PkceInvalid);
                }
            }
            if verify_pkce_s256(verifier, expected_challenge).is_err() {
                self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
                return Err(PairedBotError::PkceInvalid);
            }
        }
        if let Some(ref target_bot_id) = self.codes[code_idx].target_bot_id
            && target_bot_id != &req.bot_id
        {
            self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
            return Err(PairedBotError::BotIdMismatch);
        }

        let next_epoch = match self.bots.get(&req.bot_id) {
            Some(existing)
                if !existing.removed && existing.availability != PairedBotAvailability::Revoked =>
            {
                self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
                return Err(PairedBotError::BotIdTaken);
            }
            Some(existing) => {
                let Some(revoked_at_ms) = existing.revoked_at_ms else {
                    self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
                    return Err(PairedBotError::BotRevoked);
                };
                let target_matches =
                    self.codes[code_idx].target_bot_id.as_deref() == Some(req.bot_id.as_str());
                let issued_after = self.codes[code_idx].issued_at_ms > revoked_at_ms;
                if !target_matches || !issued_after {
                    self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
                    return Err(PairedBotError::BotRevoked);
                }
                existing
                    .pairing_epoch
                    .checked_add(1)
                    .ok_or(PairedBotError::CounterExhausted)?
            }
            None => 1,
        };

        let display_name = req
            .display_name
            .as_deref()
            .ok_or(PairedBotError::Validation(
                PairedBotValidationError::MissingField("displayName"),
            ))?
            .to_owned();
        let role = req
            .role
            .as_deref()
            .ok_or(PairedBotError::Validation(
                PairedBotValidationError::MissingField("role"),
            ))?
            .to_owned();
        let avatar = req.avatar.clone();
        let color = req.color.clone();

        if let Err(err) = self
            .check_public_text_safety(&req.bot_id, None)
            .and_then(|()| {
                self.check_profile_text_safety(
                    &display_name,
                    &role,
                    avatar.as_deref(),
                    color.as_deref(),
                )
            })
        {
            self.codes[code_idx].attempts = self.codes[code_idx].attempts.saturating_add(1);
            return Err(err);
        }

        let allowed_room_ids = self.codes[code_idx].allowed_room_ids.clone();
        let token_family_id = random_id()?;
        let token_pair = self.mint_token_pair(
            req.bot_id.clone(),
            next_epoch,
            token_family_id,
            effective_now,
        )?;

        self.codes[code_idx].consumed = true;
        self.bots.insert(
            req.bot_id.clone(),
            PairedBotRecord {
                bot_id: req.bot_id.clone(),
                display_name,
                role,
                avatar,
                color,
                removed: false,
                revoked_at_ms: None,
                availability: PairedBotAvailability::Ready,
                pairing_epoch: next_epoch,
                write_mode: PairedBotWriteMode::ReadOnly,
                tool_policy: PairedBotToolPolicy::NoTools,
                allowed_room_ids,
            },
        );
        Ok(token_pair)
    }

    pub fn refresh_token(
        &mut self,
        expected_bot_id: &str,
        refresh_token: &str,
        now_ms: u64,
    ) -> Result<PairedBotTokenPair, PairedBotError> {
        self.require_enabled()?;
        let effective_now = self.advance_clock(now_ms);
        let candidate_hash = hash_with_domain(REFRESH_TOKEN_HASH_DOMAIN, refresh_token.as_bytes());
        let idx = find_refresh_token_index(&self.refresh_tokens, &candidate_hash)
            .ok_or(PairedBotError::TokenInvalid)?;

        let bot_id = self.refresh_tokens[idx].bot_id.clone();
        if bot_id != expected_bot_id {
            return Err(PairedBotError::BotIdMismatch);
        }
        let token_epoch = self.refresh_tokens[idx].pairing_epoch;
        let family_id = self.refresh_tokens[idx].token_family_id.clone();
        let expires_at_ms = self.refresh_tokens[idx].expires_at_ms;
        let consumed = self.refresh_tokens[idx].consumed;
        let revoked = self.refresh_tokens[idx].revoked;

        if consumed {
            self.revoke_token_family(&family_id);
            return Err(PairedBotError::RefreshTokenReplayed);
        }
        if revoked {
            return Err(PairedBotError::TokenInvalid);
        }
        let (expected_epoch, is_revoked) = match self.bots.get(&bot_id) {
            Some(b) => (
                b.pairing_epoch,
                b.removed || b.availability == PairedBotAvailability::Revoked,
            ),
            None => {
                self.revoke_token_family(&family_id);
                return Err(PairedBotError::BotNotFound);
            }
        };
        if token_epoch != expected_epoch {
            self.revoke_token_family(&family_id);
            return Err(PairedBotError::StalePairingEpoch {
                expected: expected_epoch,
                got: token_epoch,
            });
        }
        if is_revoked {
            self.revoke_token_family(&family_id);
            return Err(PairedBotError::BotRevoked);
        }
        if effective_now >= expires_at_ms {
            self.refresh_tokens[idx].revoked = true;
            return Err(PairedBotError::TokenExpired);
        }

        let new_pair =
            self.mint_token_pair(bot_id, token_epoch, family_id.clone(), effective_now)?;
        let new_access_hash = hash_with_domain(
            ACCESS_TOKEN_HASH_DOMAIN,
            new_pair.access_token.expose().as_bytes(),
        );
        let Some(consumed_idx) = find_refresh_token_index(&self.refresh_tokens, &candidate_hash)
        else {
            self.revoke_token_family(&family_id);
            return Err(PairedBotError::InternalState);
        };
        self.refresh_tokens[consumed_idx].consumed = true;
        for access in &mut self.access_tokens {
            let is_new: bool = access
                .token_hash
                .as_slice()
                .ct_eq(new_access_hash.as_slice())
                .into();
            if access.token_family_id == family_id && !is_new {
                access.revoked = true;
            }
        }
        Ok(new_pair)
    }

    pub fn revoke_paired_bot(
        &mut self,
        bot_id: &str,
    ) -> Result<PairedBotRosterEntry, PairedBotError> {
        let revoked_at_ms = self.high_water_now_ms;
        self.revoke_paired_bot_at(bot_id, revoked_at_ms)
    }

    pub fn revoke_paired_bot_at(
        &mut self,
        bot_id: &str,
        now_ms: u64,
    ) -> Result<PairedBotRosterEntry, PairedBotError> {
        let revoked_at_ms = self.advance_clock(now_ms);
        let entry = {
            let bot = self
                .bots
                .get_mut(bot_id)
                .ok_or(PairedBotError::BotNotFound)?;
            bot.pairing_epoch = bot
                .pairing_epoch
                .checked_add(1)
                .ok_or(PairedBotError::CounterExhausted)?;
            bot.removed = true;
            bot.revoked_at_ms = Some(revoked_at_ms);
            bot.availability = PairedBotAvailability::Revoked;
            bot.to_roster_entry()
        };
        for token in &mut self.access_tokens {
            if token.bot_id == bot_id {
                token.revoked = true;
            }
        }
        for token in &mut self.refresh_tokens {
            if token.bot_id == bot_id {
                token.revoked = true;
            }
        }
        Ok(entry)
    }

    pub fn update_availability(
        &mut self,
        bot_id: &str,
        availability: PairedBotAvailability,
    ) -> Result<PairedBotRosterEntry, PairedBotError> {
        availability.validate()?;
        if let PairedBotAvailability::SubscriptionSuspended { ref reason } = availability {
            self.check_public_text_safety(reason, None)?;
        }
        if availability == PairedBotAvailability::Revoked {
            return self.revoke_paired_bot(bot_id);
        }
        let bot = self
            .bots
            .get_mut(bot_id)
            .ok_or(PairedBotError::BotNotFound)?;
        if bot.removed || bot.availability == PairedBotAvailability::Revoked {
            return Err(PairedBotError::BotRevoked);
        }
        bot.availability = availability;
        Ok(bot.to_roster_entry())
    }

    pub fn prepare_turn_request(
        &mut self,
        bot_id: &str,
        turn_id: String,
        room_id: String,
        allowed_messages: Vec<PairedBotMessage>,
        now_ms: u64,
    ) -> Result<PairedBotTurnRequest, PairedBotError> {
        self.require_enabled()?;
        let effective_now = self.advance_clock(now_ms);
        let bot = self.bots.get(bot_id).ok_or(PairedBotError::BotNotFound)?;
        if bot.removed || bot.availability == PairedBotAvailability::Revoked {
            return Err(PairedBotError::BotRevoked);
        }
        if !bot.availability.is_ready() {
            return Err(PairedBotError::BotUnavailable(bot.availability.clone()));
        }
        if !bot.allowed_room_ids.iter().any(|r| r == &room_id) {
            return Err(PairedBotError::RoomNotAllowed);
        }
        let req = PairedBotTurnRequest {
            turn_id,
            bot_id: bot.bot_id.clone(),
            room_id,
            pairing_epoch: bot.pairing_epoch,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
            allowed_messages,
            issued_at_ms: effective_now,
        };
        req.validate()?;
        Ok(req)
    }

    pub fn validate_turn_response(
        &mut self,
        request: &PairedBotTurnRequest,
        access_token: &str,
        response: &PairedBotTurnResponse,
        now_ms: u64,
    ) -> Result<(), PairedBotError> {
        self.require_enabled()?;
        let effective_now = self.advance_clock(now_ms);
        let token_hash = hash_with_domain(ACCESS_TOKEN_HASH_DOMAIN, access_token.as_bytes());
        let token_idx = find_access_token_index(&self.access_tokens, &token_hash)
            .ok_or(PairedBotError::TokenInvalid)?;
        let token = &self.access_tokens[token_idx];

        if token.bot_id != request.bot_id || response.bot_id != request.bot_id {
            return Err(PairedBotError::BotIdMismatch);
        }
        let bot = self
            .bots
            .get(&request.bot_id)
            .ok_or(PairedBotError::BotNotFound)?;
        if token.pairing_epoch != bot.pairing_epoch {
            return Err(PairedBotError::StalePairingEpoch {
                expected: bot.pairing_epoch,
                got: token.pairing_epoch,
            });
        }
        if request.pairing_epoch != bot.pairing_epoch {
            return Err(PairedBotError::StalePairingEpoch {
                expected: bot.pairing_epoch,
                got: request.pairing_epoch,
            });
        }
        if response.pairing_epoch != bot.pairing_epoch {
            return Err(PairedBotError::StalePairingEpoch {
                expected: bot.pairing_epoch,
                got: response.pairing_epoch,
            });
        }
        if bot.removed || bot.availability == PairedBotAvailability::Revoked {
            return Err(PairedBotError::BotRevoked);
        }
        if token.revoked {
            return Err(PairedBotError::TokenInvalid);
        }
        if effective_now >= token.expires_at_ms {
            return Err(PairedBotError::TokenExpired);
        }
        if response.room_id != request.room_id
            || !bot.allowed_room_ids.iter().any(|r| r == &response.room_id)
        {
            return Err(PairedBotError::RoomNotAllowed);
        }
        if response.turn_id != request.turn_id {
            return Err(PairedBotError::TurnIdMismatch);
        }
        if response.write_mode != PAIRED_BOT_WRITE_MODE_READ_ONLY {
            return Err(PairedBotError::WriteModeEscalation);
        }
        if response.tool_policy != PAIRED_BOT_TOOL_POLICY_NO_TOOLS {
            return Err(PairedBotError::ToolPolicyEscalation);
        }
        if response.requested_host_access.is_some() {
            return Err(PairedBotError::HostAccessEscalation);
        }
        response.validate()?;
        self.check_public_text_safety(&response.text, Some(access_token))?;
        if let Some(ref model) = response.model {
            self.check_public_text_safety(model, Some(access_token))?;
        }
        if let Some(ref usage) = response.usage
            && let Some(ref reported_model) = usage.reported_model
        {
            self.check_public_text_safety(reported_model, Some(access_token))?;
        }
        if let Some(ref handoff_bot_id) = response.handoff_bot_id {
            self.check_public_text_safety(handoff_bot_id, Some(access_token))?;
        }
        if !bot.availability.is_ready() {
            return Err(PairedBotError::BotUnavailable(bot.availability.clone()));
        }
        Ok(())
    }

    pub fn preflight_turn_dispatch(
        &mut self,
        access_token: &str,
        request: &PairedBotTurnRequest,
        now_ms: u64,
    ) -> Result<(), PairedBotError> {
        self.require_enabled()?;
        request.validate()?;
        let effective_now = self.advance_clock(now_ms);
        self.verify_active_access_token(&request.bot_id, access_token, effective_now)?;
        let bot = self
            .bots
            .get(&request.bot_id)
            .ok_or(PairedBotError::BotNotFound)?;
        if request.pairing_epoch != bot.pairing_epoch {
            return Err(PairedBotError::StalePairingEpoch {
                expected: bot.pairing_epoch,
                got: request.pairing_epoch,
            });
        }
        if !bot.availability.is_ready() {
            return Err(PairedBotError::BotUnavailable(bot.availability.clone()));
        }
        if !bot.allowed_room_ids.iter().any(|r| r == &request.room_id) {
            return Err(PairedBotError::RoomNotAllowed);
        }
        Ok(())
    }

    pub fn dispatch_turn<T: PairedBotTransport, F: FnMut() -> u64>(
        &mut self,
        transport: &mut T,
        access_token: &str,
        request: &PairedBotTurnRequest,
        mut now_ms_fn: F,
    ) -> Result<PairedBotTurnResponse, PairedBotError> {
        self.require_enabled()?;
        self.preflight_turn_dispatch(access_token, request, now_ms_fn())?;
        let response = transport.send_turn(request)?;
        let receive_now = now_ms_fn();
        self.validate_turn_response(request, access_token, &response, receive_now)?;
        Ok(response)
    }

    pub fn roster(&self) -> Vec<PairedBotRosterEntry> {
        self.bots
            .values()
            .map(PairedBotRecord::to_roster_entry)
            .collect()
    }

    pub fn active_roster(&self) -> Vec<PairedBotRosterEntry> {
        self.bots
            .values()
            .filter(|b| !b.removed && b.availability != PairedBotAvailability::Revoked)
            .map(PairedBotRecord::to_roster_entry)
            .collect()
    }

    pub fn get_roster_entry(&self, bot_id: &str) -> Option<PairedBotRosterEntry> {
        self.bots.get(bot_id).map(PairedBotRecord::to_roster_entry)
    }

    fn require_enabled(&self) -> Result<(), PairedBotError> {
        if !self.config.enabled {
            return Err(PairedBotError::FeatureDisabled);
        }
        Ok(())
    }

    fn advance_clock(&mut self, now_ms: u64) -> u64 {
        let effective = now_ms.max(self.high_water_now_ms);
        self.high_water_now_ms = effective;
        effective
    }

    fn prune_expired_codes(&mut self, effective_now: u64) {
        self.codes.retain(|c| c.expires_at_ms > effective_now);
    }

    fn max_unknown_code_attempts(&self) -> usize {
        usize::try_from(self.config.max_pairing_attempts)
            .unwrap_or(usize::MAX)
            .saturating_mul(2)
            .min(MAX_UNKNOWN_CODE_ATTEMPTS_CAP)
    }

    fn prune_unknown_code_attempts(&mut self, effective_now: u64) {
        self.unknown_code_attempts
            .retain(|&ts| effective_now.saturating_sub(ts) < UNKNOWN_CODE_WINDOW_MS);
    }

    fn prune_tokens(&mut self, effective_now: u64) {
        self.access_tokens
            .retain(|t| !t.revoked && t.expires_at_ms > effective_now);
        let mut active_families: BTreeSet<String> = self
            .access_tokens
            .iter()
            .map(|t| t.token_family_id.clone())
            .collect();
        let mut keep = vec![false; self.refresh_tokens.len()];
        let mut live_count = 0usize;
        for (idx, token) in self.refresh_tokens.iter().enumerate() {
            if !token.revoked && !token.consumed && token.expires_at_ms > effective_now {
                active_families.insert(token.token_family_id.clone());
                keep[idx] = true;
                live_count += 1;
            }
        }
        let consumed_budget = MAX_GLOBAL_CONSUMED_REFRESH_TOKENS.min(
            MAX_STORED_TOKENS
                .saturating_sub(live_count)
                .saturating_sub(1),
        );
        let mut kept_consumed: BTreeMap<String, usize> = BTreeMap::new();
        let mut kept_consumed_total = 0usize;
        for (idx, token) in self.refresh_tokens.iter().enumerate().rev() {
            if kept_consumed_total >= consumed_budget {
                break;
            }
            if token.revoked
                || !token.consumed
                || token.expires_at_ms <= effective_now
                || !active_families.contains(&token.token_family_id)
            {
                continue;
            }
            if !kept_consumed.contains_key(&token.token_family_id) {
                kept_consumed.insert(token.token_family_id.clone(), 1);
                kept_consumed_total += 1;
                keep[idx] = true;
            }
        }
        for (idx, token) in self.refresh_tokens.iter().enumerate().rev() {
            if kept_consumed_total >= consumed_budget {
                break;
            }
            if keep[idx]
                || token.revoked
                || !token.consumed
                || token.expires_at_ms <= effective_now
                || !active_families.contains(&token.token_family_id)
            {
                continue;
            }
            if let Some(count) = kept_consumed.get_mut(&token.token_family_id)
                && *count < MAX_CONSUMED_REFRESH_PER_FAMILY
            {
                *count += 1;
                kept_consumed_total += 1;
                keep[idx] = true;
            }
        }
        let mut idx = 0usize;
        self.refresh_tokens.retain(|_| {
            let retained = keep[idx];
            idx += 1;
            retained
        });
    }

    fn check_profile_text_safety(
        &self,
        display_name: &str,
        role: &str,
        avatar: Option<&str>,
        color: Option<&str>,
    ) -> Result<(), PairedBotError> {
        self.check_public_text_safety(display_name, None)?;
        self.check_public_text_safety(role, None)?;
        if let Some(avatar) = avatar {
            self.check_public_text_safety(avatar, None)?;
        }
        if let Some(color) = color {
            self.check_public_text_safety(color, None)?;
        }
        Ok(())
    }

    fn check_public_text_safety(
        &self,
        field: &str,
        active_access_token: Option<&str>,
    ) -> Result<(), PairedBotError> {
        if contains_loopback_address(field) {
            return Err(PairedBotError::SecretLeakDetected);
        }
        if let Some(tok) = active_access_token
            && !tok.is_empty()
            && field.contains(tok)
        {
            return Err(PairedBotError::SecretLeakDetected);
        }
        if contains_prefixed_hash(
            field,
            ACCESS_TOKEN_PREFIX,
            ACCESS_TOKEN_ENCODED_LEN,
            |raw| {
                let hash = hash_with_domain(ACCESS_TOKEN_HASH_DOMAIN, raw);
                find_access_token_index(&self.access_tokens, &hash).is_some()
            },
        ) {
            return Err(PairedBotError::SecretLeakDetected);
        }
        if contains_prefixed_hash(
            field,
            REFRESH_TOKEN_PREFIX,
            REFRESH_TOKEN_ENCODED_LEN,
            |raw| {
                let hash = hash_with_domain(REFRESH_TOKEN_HASH_DOMAIN, raw);
                find_refresh_token_index(&self.refresh_tokens, &hash).is_some()
            },
        ) {
            return Err(PairedBotError::SecretLeakDetected);
        }
        if contains_prefixed_hash(
            field,
            PAIRING_CODE_PREFIX,
            PAIRING_CODE_ENCODED_LEN,
            |raw| {
                let hash = hash_with_domain(PAIRING_CODE_HASH_DOMAIN, raw);
                find_pairing_code_index(&self.codes, &hash).is_some()
            },
        ) {
            return Err(PairedBotError::SecretLeakDetected);
        }
        Ok(())
    }

    fn verify_active_access_token(
        &mut self,
        bot_id: &str,
        access_token: &str,
        now_ms: u64,
    ) -> Result<(), PairedBotError> {
        self.require_enabled()?;
        let effective_now = self.advance_clock(now_ms);
        let token_hash = hash_with_domain(ACCESS_TOKEN_HASH_DOMAIN, access_token.as_bytes());
        let token_idx = find_access_token_index(&self.access_tokens, &token_hash)
            .ok_or(PairedBotError::TokenInvalid)?;
        let token = &self.access_tokens[token_idx];
        if token.bot_id != bot_id {
            return Err(PairedBotError::BotIdMismatch);
        }
        let bot = self.bots.get(bot_id).ok_or(PairedBotError::BotNotFound)?;
        if token.pairing_epoch != bot.pairing_epoch {
            return Err(PairedBotError::StalePairingEpoch {
                expected: bot.pairing_epoch,
                got: token.pairing_epoch,
            });
        }
        if bot.removed || bot.availability == PairedBotAvailability::Revoked {
            return Err(PairedBotError::BotRevoked);
        }
        if token.revoked {
            return Err(PairedBotError::TokenInvalid);
        }
        if effective_now >= token.expires_at_ms {
            return Err(PairedBotError::TokenExpired);
        }
        Ok(())
    }

    fn revoke_token_family(&mut self, family_id: &str) {
        for token in &mut self.access_tokens {
            if token.token_family_id == family_id {
                token.revoked = true;
            }
        }
        for token in &mut self.refresh_tokens {
            if token.token_family_id == family_id {
                token.revoked = true;
            }
        }
    }

    fn mint_token_pair(
        &mut self,
        bot_id: String,
        pairing_epoch: u64,
        token_family_id: String,
        effective_now: u64,
    ) -> Result<PairedBotTokenPair, PairedBotError> {
        self.prune_tokens(effective_now);
        if self.access_tokens.len() >= MAX_STORED_TOKENS
            || self.refresh_tokens.len() >= MAX_STORED_TOKENS
        {
            return Err(PairedBotError::CacheFull);
        }
        let access_expires_at_ms = effective_now
            .checked_add(self.config.access_token_ttl_ms)
            .ok_or(PairedBotError::CounterExhausted)?;
        let refresh_expires_at_ms = effective_now
            .checked_add(self.config.refresh_token_ttl_ms)
            .ok_or(PairedBotError::CounterExhausted)?;
        let access_token =
            random_prefixed_secret(ACCESS_TOKEN_PREFIX, PAIRED_BOT_TOKEN_RANDOM_BYTES)?;
        let refresh_token =
            random_prefixed_secret(REFRESH_TOKEN_PREFIX, PAIRED_BOT_TOKEN_RANDOM_BYTES)?;
        let access_hash =
            hash_with_domain(ACCESS_TOKEN_HASH_DOMAIN, access_token.expose().as_bytes());
        let refresh_hash =
            hash_with_domain(REFRESH_TOKEN_HASH_DOMAIN, refresh_token.expose().as_bytes());

        self.access_tokens.push(StoredAccessToken {
            token_hash: access_hash,
            bot_id: bot_id.clone(),
            pairing_epoch,
            token_family_id: token_family_id.clone(),
            expires_at_ms: access_expires_at_ms,
            revoked: false,
        });
        self.refresh_tokens.push(StoredRefreshToken {
            token_hash: refresh_hash,
            bot_id: bot_id.clone(),
            pairing_epoch,
            token_family_id: token_family_id.clone(),
            expires_at_ms: refresh_expires_at_ms,
            consumed: false,
            revoked: false,
        });

        Ok(PairedBotTokenPair {
            bot_id,
            pairing_epoch,
            token_family_id,
            access_token,
            access_expires_at_ms,
            refresh_token,
            refresh_expires_at_ms,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
        })
    }
}

fn hash_with_domain(domain: &[u8], secret: &[u8]) -> Zeroizing<[u8; REMOTE_SHA256_LEN]> {
    let mut ctx = ring::digest::Context::new(&SHA256);
    ctx.update(domain);
    ctx.update(secret);
    let d = ctx.finish();
    let mut out = Zeroizing::new([0u8; REMOTE_SHA256_LEN]);
    out.copy_from_slice(d.as_ref());
    out
}

fn random_id() -> Result<String, PairedBotError> {
    let rng = SystemRandom::new();
    let mut raw = [0u8; ID_RANDOM_BYTES];
    rng.fill(&mut raw).map_err(|_| PairedBotError::RngFailed)?;
    Ok(base64url_encode(&raw))
}

fn random_prefixed_secret(
    prefix: &str,
    random_bytes: usize,
) -> Result<PairedBotSecret, PairedBotError> {
    let rng = SystemRandom::new();
    let mut raw = Zeroizing::new(vec![0u8; random_bytes]);
    rng.fill(raw.as_mut_slice())
        .map_err(|_| PairedBotError::RngFailed)?;
    let encoded = Zeroizing::new(base64url_encode(raw.as_slice()));
    let mut out = Zeroizing::new(String::with_capacity(prefix.len() + encoded.len()));
    out.push_str(prefix);
    out.push_str(&encoded);
    Ok(PairedBotSecret(out))
}

fn is_base64url_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn contains_prefixed_hash<F>(
    text: &str,
    prefix: &str,
    expected_total_len: usize,
    matches: F,
) -> bool
where
    F: Fn(&[u8]) -> bool,
{
    let bytes = text.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    if bytes.len() < expected_total_len {
        return false;
    }
    let mut offset = 0usize;
    while let Some(rel) = text[offset..].find(prefix) {
        let start = offset + rel;
        let end = start + expected_total_len;
        if end > bytes.len() {
            break;
        }
        let body = &bytes[start + prefix_bytes.len()..end];
        if body.iter().copied().all(is_base64url_byte) && matches(&bytes[start..end]) {
            return true;
        }
        offset = start + prefix_bytes.len();
        while offset < bytes.len() && !text.is_char_boundary(offset) {
            offset += 1;
        }
    }
    false
}

fn contains_loopback_address(text: &str) -> bool {
    if contains_bounded_localhost(text) {
        return true;
    }
    text.split(is_token_delimiter).any(is_forbidden_ip_token)
}

fn is_token_delimiter(c: char) -> bool {
    !(c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '[' | ']' | '%'))
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_unspecified(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_unspecified())
        }
    }
}

fn parse_candidate_ip(raw: &str) -> Option<IpAddr> {
    let without_zone = raw.split_once('%').map_or(raw, |(ip, _)| ip);
    IpAddr::from_str(without_zone).ok()
}

fn strip_port_and_parse_ip(raw: &str) -> Option<IpAddr> {
    let (host, port) = raw.rsplit_once(':')?;
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || host.contains(':') {
        return None;
    }
    parse_candidate_ip(host).filter(IpAddr::is_ipv4)
}

fn matches_forbidden_ip_candidate(candidate: &str) -> bool {
    let check = |value: &str| {
        parse_candidate_ip(value).is_some_and(is_forbidden_ip)
            || strip_port_and_parse_ip(value).is_some_and(is_forbidden_ip)
    };
    if check(candidate) {
        return true;
    }
    if !candidate.ends_with("::")
        && let Some(stripped) = candidate.strip_suffix(':')
    {
        return check(stripped);
    }
    false
}

fn is_forbidden_ip_token(raw_token: &str) -> bool {
    for segment in raw_token.split('[').skip(1) {
        if let Some((inside, _)) = segment.split_once(']')
            && parse_candidate_ip(inside).is_some_and(is_forbidden_ip)
        {
            return true;
        }
    }
    let token = raw_token.trim_matches(|c| matches!(c, '.' | '[' | ']'));
    if token.is_empty() {
        return false;
    }
    if matches_forbidden_ip_candidate(token) {
        return true;
    }
    let mut tail = token;
    while let Some((prefix, rest)) = tail.split_once(':') {
        if prefix.is_empty() || prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            break;
        }
        let rest = rest.trim_matches(|c| matches!(c, '.' | '[' | ']'));
        if matches_forbidden_ip_candidate(rest) {
            return true;
        }
        tail = rest;
    }
    false
}

fn contains_bounded_localhost(text: &str) -> bool {
    let bytes = text.as_bytes();
    let needle = b"localhost";
    let mut offset = 0usize;
    while offset + needle.len() <= bytes.len() {
        let Some(rel) = bytes[offset..]
            .windows(needle.len())
            .position(|w| w.eq_ignore_ascii_case(needle))
        else {
            return false;
        };
        let start = offset + rel;
        let end = start + needle.len();
        let prev_blocks = start > 0 && bytes[start - 1].is_ascii_alphanumeric();
        let next_blocks = end < bytes.len() && bytes[end].is_ascii_alphanumeric();
        if !prev_blocks && !next_blocks {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn find_pairing_code_index(
    codes: &[StoredPairingCode],
    candidate_hash: &[u8; REMOTE_SHA256_LEN],
) -> Option<usize> {
    let mut found = None;
    for (idx, item) in codes.iter().enumerate() {
        let eq: bool = item
            .code_hash
            .as_slice()
            .ct_eq(candidate_hash.as_slice())
            .into();
        if eq {
            found = Some(idx);
        }
    }
    found
}

fn find_access_token_index(
    tokens: &[StoredAccessToken],
    candidate_hash: &[u8; REMOTE_SHA256_LEN],
) -> Option<usize> {
    let mut found = None;
    for (idx, item) in tokens.iter().enumerate() {
        let eq: bool = item
            .token_hash
            .as_slice()
            .ct_eq(candidate_hash.as_slice())
            .into();
        if eq {
            found = Some(idx);
        }
    }
    found
}

fn find_refresh_token_index(
    tokens: &[StoredRefreshToken],
    candidate_hash: &[u8; REMOTE_SHA256_LEN],
) -> Option<usize> {
    let mut found = None;
    for (idx, item) in tokens.iter().enumerate() {
        let eq: bool = item
            .token_hash
            .as_slice()
            .ct_eq(candidate_hash.as_slice())
            .into();
        if eq {
            found = Some(idx);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dpop::{generate_pkce_verifier, pkce_code_challenge_s256};

    struct FakeTransport {
        next_response: Option<PairedBotTurnResponse>,
        calls: usize,
    }

    impl PairedBotTransport for FakeTransport {
        fn send_turn(
            &mut self,
            _request: &PairedBotTurnRequest,
        ) -> Result<PairedBotTurnResponse, PairedBotError> {
            self.calls += 1;
            self.next_response
                .take()
                .ok_or(PairedBotError::BotUnavailable(
                    PairedBotAvailability::AuthExpired,
                ))
        }
    }

    fn enabled_registry() -> PairedBotRegistry {
        PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            ..PairedBotConfig::default()
        })
        .expect("enabled registry")
    }

    fn pairing_req(code: &str, bot_id: &str, display_name: &str) -> PairedBotPairingRequest {
        PairedBotPairingRequest {
            grant_type: PairedBotGrantType::Pairing,
            code: Some(code.to_owned()),
            refresh_token: None,
            bot_id: bot_id.to_owned(),
            display_name: Some(display_name.to_owned()),
            role: Some("reviewer".to_owned()),
            avatar: Some("avatar-ext".to_owned()),
            color: Some("#3B82F6".to_owned()),
            code_verifier: None,
            code_challenge_s256: None,
        }
    }

    fn valid_response(
        turn_id: &str,
        bot_id: &str,
        room_id: &str,
        pairing_epoch: u64,
        text: &str,
    ) -> PairedBotTurnResponse {
        PairedBotTurnResponse {
            turn_id: turn_id.to_owned(),
            bot_id: bot_id.to_owned(),
            room_id: room_id.to_owned(),
            pairing_epoch,
            write_mode: PAIRED_BOT_WRITE_MODE_READ_ONLY.to_owned(),
            tool_policy: PAIRED_BOT_TOOL_POLICY_NO_TOOLS.to_owned(),
            text: text.to_owned(),
            model: Some("external-v1".to_owned()),
            usage: None,
            requested_host_access: None,
            handoff_bot_id: None,
        }
    }

    fn make_request(
        turn_id: &str,
        bot_id: &str,
        room_id: &str,
        pairing_epoch: u64,
    ) -> PairedBotTurnRequest {
        PairedBotTurnRequest {
            turn_id: turn_id.to_owned(),
            bot_id: bot_id.to_owned(),
            room_id: room_id.to_owned(),
            pairing_epoch,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
            allowed_messages: Vec::new(),
            issued_at_ms: 1_100,
        }
    }

    #[test]
    fn disabled_by_default_blocks_pairing_and_dispatch() {
        let mut reg = PairedBotRegistry::disabled();
        assert!(!reg.is_enabled());
        assert_eq!(
            reg.issue_pairing_code(vec!["room-1".to_owned()], None, 1_000),
            Err(PairedBotError::FeatureDisabled)
        );
        assert_eq!(
            reg.issue_authorization_code("bad".to_owned(), vec!["room-1".to_owned()], None, 1_000,),
            Err(PairedBotError::FeatureDisabled)
        );
        let req = pairing_req("pb_code_dummy", "muse-ai", "Muse External");
        assert_eq!(
            reg.exchange_pairing_code(&req, 1_000),
            Err(PairedBotError::FeatureDisabled)
        );
        let mut transport = FakeTransport {
            next_response: None,
            calls: 0,
        };
        let mut bad_turn = make_request("t-1", "INVALID", "room-1", 0);
        bad_turn.turn_id = String::new();
        let mut clock_calls = 0usize;
        assert_eq!(
            reg.dispatch_turn(&mut transport, "pb_at_dummy", &bad_turn, || {
                clock_calls += 1;
                99_999
            }),
            Err(PairedBotError::FeatureDisabled)
        );
        assert_eq!(clock_calls, 0);
        assert_eq!(reg.high_water_now_ms, 0);
        assert!(reg.roster().is_empty());
    }

    #[test]
    fn pairing_happy_path_two_external_bots_and_replay_rejection() {
        let mut reg = enabled_registry();
        let muse_code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("issue muse code");
        assert_eq!(
            muse_code.expires_at_ms,
            1_000 + PAIRED_BOT_MAX_PAIRING_TTL_MS
        );

        let ext_a_code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_100)
            .expect("issue external-bot-a code");

        let muse_pair = reg
            .exchange_pairing_code(
                &pairing_req(muse_code.code.expose(), "muse-ai", "Muse External"),
                1_200,
            )
            .expect("pair muse-ai");
        assert_eq!(muse_pair.bot_id, "muse-ai");
        assert_eq!(muse_pair.pairing_epoch, 1);
        assert_eq!(muse_pair.write_mode, PairedBotWriteMode::ReadOnly);
        assert_eq!(muse_pair.tool_policy, PairedBotToolPolicy::NoTools);

        let ext_a_pair = reg
            .exchange_pairing_code(
                &pairing_req(ext_a_code.code.expose(), "external-bot-a", "External Bot A"),
                1_300,
            )
            .expect("pair external-bot-a");
        assert_eq!(ext_a_pair.bot_id, "external-bot-a");
        assert_eq!(ext_a_pair.pairing_epoch, 1);

        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(muse_code.code.expose(), "other-bot", "Other"),
                1_400
            ),
            Err(PairedBotError::PairingCodeConsumed)
        );

        let roster = reg.roster();
        assert_eq!(roster.len(), 2);
        let roster_dbg = format!("{roster:?}");
        assert!(!roster_dbg.contains(muse_code.code.expose()));
        assert!(!roster_dbg.contains(muse_pair.access_token.expose()));
        assert!(!roster_dbg.contains(muse_pair.refresh_token.expose()));
        assert!(!roster_dbg.contains(ext_a_pair.access_token.expose()));

        let code_dbg = format!("{muse_code:?}");
        let pair_dbg = format!("{muse_pair:?}");
        let reg_dbg = format!("{reg:?}");
        assert!(!code_dbg.contains(muse_code.code.expose()));
        assert!(!pair_dbg.contains(muse_pair.access_token.expose()));
        assert!(!pair_dbg.contains(muse_pair.refresh_token.expose()));
        assert!(!reg_dbg.contains(muse_pair.access_token.expose()));
        assert!(code_dbg.contains("[REDACTED]"));
        assert!(pair_dbg.contains("[REDACTED]"));
    }

    #[test]
    fn validation_400_and_bot_id_taken_409_do_not_consume_pairing_code() {
        let mut reg = enabled_registry();
        let existing_code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("issue code 1");
        reg.exchange_pairing_code(
            &pairing_req(existing_code.code.expose(), "muse-ai", "Muse"),
            1_001,
        )
        .expect("pair first bot");

        let retry_code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 2_000)
            .expect("issue code 2");

        let bad_req = PairedBotPairingRequest {
            color: Some("not-a-color".to_owned()),
            ..pairing_req(retry_code.code.expose(), "external-bot-a", "External Bot A")
        };
        let err_400 = reg
            .exchange_pairing_code(&bad_req, 2_001)
            .expect_err("reject invalid color");
        assert_eq!(err_400.http_status(), 400);

        let err_reserved = reg
            .exchange_pairing_code(
                &pairing_req(retry_code.code.expose(), "owner", "Owner"),
                2_002,
            )
            .expect_err("reject reserved bot_id");
        assert_eq!(err_reserved.http_status(), 400);

        let err_409 = reg
            .exchange_pairing_code(
                &pairing_req(retry_code.code.expose(), "muse-ai", "Duplicate Muse"),
                2_003,
            )
            .expect_err("reject duplicate bot_id");
        assert_eq!(err_409, PairedBotError::BotIdTaken);
        assert_eq!(err_409.http_status(), 409);

        let paired = reg
            .exchange_pairing_code(
                &pairing_req(retry_code.code.expose(), "external-bot-a", "External Bot A"),
                2_004,
            )
            .expect("retry succeeds because code was not consumed");
        assert_eq!(paired.bot_id, "external-bot-a");
    }

    #[test]
    fn pairing_code_expiry_24h_and_clock_rollback_guard() {
        let mut reg = enabled_registry();
        let issued = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 10_000)
            .expect("issue code");
        assert_eq!(
            reg.issue_pairing_code(
                vec!["room-1".to_owned()],
                Some(PAIRED_BOT_MAX_PAIRING_TTL_MS + 1),
                10_000
            ),
            Err(PairedBotError::InvalidConfig("pairing_ttl_ms"))
        );

        let expired_at = 10_000 + PAIRED_BOT_MAX_PAIRING_TTL_MS;
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(issued.code.expose(), "muse-ai", "Muse"),
                expired_at
            ),
            Err(PairedBotError::PairingCodeExpired)
        );
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(issued.code.expose(), "muse-ai", "Muse"),
                10_500
            ),
            Err(PairedBotError::PairingCodeExpired)
        );
    }

    #[test]
    fn oauth_pkce_s256_valid_and_tampered_verifier() {
        let mut reg = enabled_registry();
        let verifier = generate_pkce_verifier().expect("pkce verifier");
        let challenge = pkce_code_challenge_s256(verifier.as_str()).expect("pkce challenge");
        let auth_code = reg
            .issue_authorization_code(challenge.clone(), vec!["room-1".to_owned()], None, 5_000)
            .expect("issue auth code");

        let tampered_verifier = format!(
            "{}{}",
            if verifier.starts_with('A') { 'B' } else { 'A' },
            &verifier[1..]
        );
        let tampered_req = PairedBotPairingRequest {
            grant_type: PairedBotGrantType::AuthorizationCode,
            code: Some(auth_code.code.expose().to_owned()),
            refresh_token: None,
            bot_id: "muse-ai".to_owned(),
            display_name: Some("Muse External".to_owned()),
            role: Some("reviewer".to_owned()),
            avatar: None,
            color: Some("#10B981".to_owned()),
            code_verifier: Some(tampered_verifier),
            code_challenge_s256: Some(challenge.clone()),
        };
        assert_eq!(
            reg.exchange_pairing_code(&tampered_req, 5_100),
            Err(PairedBotError::PkceInvalid)
        );

        let valid_req = PairedBotPairingRequest {
            code_verifier: Some(verifier.as_str().to_owned()),
            ..tampered_req
        };
        let pair = reg
            .exchange_pairing_code(&valid_req, 5_200)
            .expect("pkce succeeds");
        assert_eq!(pair.bot_id, "muse-ai");
    }

    #[test]
    fn refresh_token_rotation_and_replay_revokes_entire_family() {
        let mut reg = enabled_registry();
        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("issue code");
        let pair1 = reg
            .exchange_pairing_code(
                &pairing_req(code.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair");
        let pair2 = reg
            .refresh_token("muse-ai", pair1.refresh_token.expose(), 2_000)
            .expect("rotate refresh token");
        assert_eq!(pair2.token_family_id, pair1.token_family_id);
        assert_ne!(pair2.access_token.expose(), pair1.access_token.expose());
        assert_ne!(pair2.refresh_token.expose(), pair1.refresh_token.expose());

        let turn_req = make_request("turn-1", "muse-ai", "room-1", 1);
        let resp = valid_response("turn-1", "muse-ai", "room-1", 1, "ok");
        assert_eq!(
            reg.validate_turn_response(&turn_req, pair1.access_token.expose(), &resp, 2_100),
            Err(PairedBotError::TokenInvalid)
        );
        reg.validate_turn_response(&turn_req, pair2.access_token.expose(), &resp, 2_100)
            .expect("rotated access token works");

        assert_eq!(
            reg.refresh_token("muse-ai", pair1.refresh_token.expose(), 2_200),
            Err(PairedBotError::RefreshTokenReplayed)
        );
        assert_eq!(
            reg.validate_turn_response(&turn_req, pair2.access_token.expose(), &resp, 2_300),
            Err(PairedBotError::TokenInvalid)
        );
        assert_eq!(
            reg.refresh_token("muse-ai", pair2.refresh_token.expose(), 2_400),
            Err(PairedBotError::TokenInvalid)
        );
    }

    #[test]
    fn revoke_fences_stale_epoch_preserves_history_and_allows_repair_with_new_epoch() {
        let mut reg = enabled_registry();
        let code1 = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code 1");
        let pair1 = reg
            .exchange_pairing_code(
                &pairing_req(code1.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair 1");

        let revoked = reg.revoke_paired_bot("muse-ai").expect("revoke");
        assert!(revoked.removed);
        assert_eq!(revoked.availability, PairedBotAvailability::Revoked);
        assert_eq!(revoked.pairing_epoch, 2);
        assert_eq!(revoked.display_name, "Muse External");
        assert!(reg.active_roster().is_empty());
        assert_eq!(reg.roster().len(), 1);

        let late_req = make_request("turn-late", "muse-ai", "room-1", 1);
        let late_resp = valid_response("turn-late", "muse-ai", "room-1", 1, "late answer");
        assert_eq!(
            reg.validate_turn_response(&late_req, pair1.access_token.expose(), &late_resp, 1_200),
            Err(PairedBotError::StalePairingEpoch {
                expected: 2,
                got: 1,
            })
        );
        assert_eq!(
            reg.refresh_token("muse-ai", pair1.refresh_token.expose(), 1_200),
            Err(PairedBotError::TokenInvalid)
        );

        let code2 = reg
            .issue_reconnect_code("muse-ai".to_owned(), vec!["room-1".to_owned()], None, 2_000)
            .expect("reconnect code");
        assert_eq!(code2.target_bot_id.as_deref(), Some("muse-ai"));
        let pair2 = reg
            .exchange_pairing_code(
                &pairing_req(code2.code.expose(), "muse-ai", "Muse Re-Paired"),
                2_100,
            )
            .expect("re-pair");
        assert_eq!(pair2.pairing_epoch, 3);

        let fresh_req = make_request("turn-late", "muse-ai", "room-1", 3);
        assert_eq!(
            reg.validate_turn_response(&fresh_req, pair2.access_token.expose(), &late_resp, 2_200),
            Err(PairedBotError::StalePairingEpoch {
                expected: 3,
                got: 1,
            })
        );
        let fresh_turn_req = make_request("turn-fresh", "muse-ai", "room-1", 3);
        let fresh_resp = valid_response("turn-fresh", "muse-ai", "room-1", 3, "fresh answer");
        reg.validate_turn_response(
            &fresh_turn_req,
            pair2.access_token.expose(),
            &fresh_resp,
            2_200,
        )
        .expect("fresh epoch accepted");
    }

    #[test]
    fn revoked_bot_rejects_pre_revocation_unbound_same_tick_and_mismatched_codes() {
        let mut reg = enabled_registry();
        let pre_unused = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("pre unused code");
        let code1 = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code 1");
        let _pair1 = reg
            .exchange_pairing_code(
                &pairing_req(code1.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair 1");

        assert_eq!(
            reg.issue_reconnect_code("muse-ai".to_owned(), vec!["room-1".to_owned()], None, 1_100),
            Err(PairedBotError::BotIdTaken)
        );
        assert_eq!(
            reg.issue_reconnect_code("unknown".to_owned(), vec!["room-1".to_owned()], None, 1_100),
            Err(PairedBotError::BotNotFound)
        );

        reg.revoke_paired_bot("muse-ai").expect("revoke");

        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(pre_unused.code.expose(), "muse-ai", "Muse Revived"),
                1_200
            ),
            Err(PairedBotError::BotRevoked)
        );

        let generic_post = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_300)
            .expect("generic post code");
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(generic_post.code.expose(), "muse-ai", "Muse Revived"),
                1_301
            ),
            Err(PairedBotError::BotRevoked)
        );

        let mut reg2 = enabled_registry();
        let c = reg2
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        reg2.exchange_pairing_code(&pairing_req(c.code.expose(), "muse-ai", "Muse"), 1_500)
            .expect("pair");
        reg2.revoke_paired_bot("muse-ai").expect("revoke");
        let same_tick = reg2
            .issue_reconnect_code("muse-ai".to_owned(), vec!["room-1".to_owned()], None, 1_500)
            .expect("same tick code");
        assert_eq!(
            reg2.exchange_pairing_code(
                &pairing_req(same_tick.code.expose(), "muse-ai", "Muse"),
                1_501
            ),
            Err(PairedBotError::BotRevoked)
        );
        let mismatched_target = reg2
            .issue_reconnect_code("muse-ai".to_owned(), vec!["room-1".to_owned()], None, 1_600)
            .expect("target code");
        assert_eq!(
            reg2.exchange_pairing_code(
                &pairing_req(mismatched_target.code.expose(), "other-bot", "Other"),
                1_601
            ),
            Err(PairedBotError::BotIdMismatch)
        );
        let re_paired = reg2
            .exchange_pairing_code(
                &pairing_req(mismatched_target.code.expose(), "muse-ai", "Muse"),
                1_602,
            )
            .expect("valid post-revocation reconnect succeeds");
        assert_eq!(re_paired.pairing_epoch, 3);
    }

    #[test]
    fn enforces_read_only_no_tools_host_access_and_secret_leak_guards() {
        let mut reg = enabled_registry();
        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        let pair = reg
            .exchange_pairing_code(
                &pairing_req(code.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair");

        let mut write_esc = valid_response("t1", "muse-ai", "room-1", 1, "ok");
        write_esc.write_mode = "workspace_write".to_owned();
        assert_eq!(
            reg.validate_turn_response(
                &make_request("t1", "muse-ai", "room-1", 1),
                pair.access_token.expose(),
                &write_esc,
                1_200
            ),
            Err(PairedBotError::WriteModeEscalation)
        );

        let mut tool_esc = valid_response("t2", "muse-ai", "room-1", 1, "ok");
        tool_esc.tool_policy = "shell_exec".to_owned();
        assert_eq!(
            reg.validate_turn_response(
                &make_request("t2", "muse-ai", "room-1", 1),
                pair.access_token.expose(),
                &tool_esc,
                1_200
            ),
            Err(PairedBotError::ToolPolicyEscalation)
        );

        let mut host_esc = valid_response("t3", "muse-ai", "room-1", 1, "ok");
        host_esc.requested_host_access = Some("install_token".to_owned());
        assert_eq!(
            reg.validate_turn_response(
                &make_request("t3", "muse-ai", "room-1", 1),
                pair.access_token.expose(),
                &host_esc,
                1_200
            ),
            Err(PairedBotError::HostAccessEscalation)
        );

        let leaked = valid_response(
            "t4",
            "muse-ai",
            "room-1",
            1,
            &format!("echo {}", pair.access_token.expose()),
        );
        assert_eq!(
            reg.validate_turn_response(
                &make_request("t4", "muse-ai", "room-1", 1),
                pair.access_token.expose(),
                &leaked,
                1_200
            ),
            Err(PairedBotError::SecretLeakDetected)
        );

        let wrong_room = valid_response("t5", "muse-ai", "room-secret", 1, "ok");
        assert_eq!(
            reg.validate_turn_response(
                &make_request("t5", "muse-ai", "room-1", 1),
                pair.access_token.expose(),
                &wrong_room,
                1_200
            ),
            Err(PairedBotError::RoomNotAllowed)
        );

        let wrong_turn = valid_response("t-other", "muse-ai", "room-1", 1, "ok");
        assert_eq!(
            reg.validate_turn_response(
                &make_request("t6", "muse-ai", "room-1", 1),
                pair.access_token.expose(),
                &wrong_turn,
                1_200
            ),
            Err(PairedBotError::TurnIdMismatch)
        );
    }

    #[test]
    fn secret_leak_and_loopback_guards_cover_all_public_fields_and_cross_bot_secrets() {
        let mut reg = enabled_registry();
        let code_a = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code a");
        let pair_a = reg
            .exchange_pairing_code(
                &pairing_req(code_a.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair a");
        let code_b = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_200)
            .expect("code b");
        let pair_b = reg
            .exchange_pairing_code(
                &pairing_req(code_b.code.expose(), "external-bot-a", "External Bot A"),
                1_300,
            )
            .expect("pair b");
        let req_a = make_request("t-leak", "muse-ai", "room-1", 1);

        for secret in [
            pair_b.access_token.expose(),
            pair_a.refresh_token.expose(),
            pair_b.refresh_token.expose(),
            code_a.code.expose(),
        ] {
            let text_resp = valid_response("t-leak", "muse-ai", "room-1", 1, secret);
            assert_eq!(
                reg.validate_turn_response(&req_a, pair_a.access_token.expose(), &text_resp, 1_400),
                Err(PairedBotError::SecretLeakDetected)
            );
            let mut model_resp = valid_response("t-leak", "muse-ai", "room-1", 1, "ok");
            model_resp.model = Some(secret.to_owned());
            assert_eq!(
                reg.validate_turn_response(
                    &req_a,
                    pair_a.access_token.expose(),
                    &model_resp,
                    1_400
                ),
                Err(PairedBotError::SecretLeakDetected)
            );
            let mut usage_resp = valid_response("t-leak", "muse-ai", "room-1", 1, "ok");
            usage_resp.usage = Some(af_protocol::PairedBotUsageReport {
                trust: af_protocol::PairedBotUsageTrust::Unverified,
                input_tokens: Some(1),
                output_tokens: Some(1),
                total_tokens: Some(2),
                reported_model: Some(secret.to_owned()),
            });
            assert_eq!(
                reg.validate_turn_response(
                    &req_a,
                    pair_a.access_token.expose(),
                    &usage_resp,
                    1_400
                ),
                Err(PairedBotError::SecretLeakDetected)
            );
        }

        for addr in [
            "http://127.0.0.1:4226",
            "http://localhost:4226",
            "LOCALHOST",
            "http://[::1]:4226",
            "::1",
            "0.0.0.0",
        ] {
            let resp = valid_response("t-leak", "muse-ai", "room-1", 1, addr);
            assert_eq!(
                reg.validate_turn_response(&req_a, pair_a.access_token.expose(), &resp, 1_400),
                Err(PairedBotError::SecretLeakDetected)
            );
            assert_eq!(
                reg.update_availability(
                    "muse-ai",
                    PairedBotAvailability::SubscriptionSuspended {
                        reason: addr.to_owned(),
                    }
                ),
                Err(PairedBotError::SecretLeakDetected)
            );
        }

        let code_c = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_500)
            .expect("code c");
        let mut bad_name = pairing_req(code_c.code.expose(), "external-bot-c", "127.0.0.1");
        assert_eq!(
            reg.exchange_pairing_code(&bad_name, 1_501),
            Err(PairedBotError::SecretLeakDetected)
        );
        bad_name.display_name = Some("External Bot C".to_owned());
        bad_name.role = Some(pair_a.access_token.expose().to_owned());
        assert_eq!(
            reg.exchange_pairing_code(&bad_name, 1_502),
            Err(PairedBotError::SecretLeakDetected)
        );
        bad_name.role = Some("reviewer".to_owned());
        bad_name.avatar = Some("http://[::1]/a.png".to_owned());
        assert_eq!(
            reg.exchange_pairing_code(&bad_name, 1_503),
            Err(PairedBotError::SecretLeakDetected)
        );
        assert_eq!(
            reg.update_availability(
                "muse-ai",
                PairedBotAvailability::SubscriptionSuspended {
                    reason: pair_a.refresh_token.expose().to_owned(),
                }
            ),
            Err(PairedBotError::SecretLeakDetected)
        );

        let benign = valid_response(
            "t-leak",
            "muse-ai",
            "room-1",
            1,
            "notlocalhost 10.0.0.0 2001:db8::1",
        );
        reg.validate_turn_response(&req_a, pair_a.access_token.expose(), &benign, 1_600)
            .expect("benign non-loopback text allowed");
    }

    #[test]
    fn quota_cooldown_and_subscription_suspended_fail_closed_preserving_history() {
        let mut reg = enabled_registry();
        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        let pair = reg
            .exchange_pairing_code(
                &pairing_req(code.code.expose(), "external-bot-a", "External Bot A"),
                1_100,
            )
            .expect("pair");
        let mut transport = FakeTransport {
            next_response: Some(valid_response("t-ok", "external-bot-a", "room-1", 1, "hi")),
            calls: 0,
        };
        let msg = PairedBotMessage {
            message_id: "msg-1".to_owned(),
            sender_id: "owner".to_owned(),
            text: "ping".to_owned(),
            sent_at_ms: 1_150,
        };
        let req_ok = reg
            .prepare_turn_request(
                "external-bot-a",
                "t-ok".to_owned(),
                "room-1".to_owned(),
                vec![msg.clone()],
                1_200,
            )
            .expect("prepare ready request");
        let reply = reg
            .dispatch_turn(&mut transport, pair.access_token.expose(), &req_ok, || {
                1_200
            })
            .expect("ready dispatch succeeds");
        assert_eq!(reply.text, "hi");
        assert_eq!(transport.calls, 1);

        let cooldown = PairedBotAvailability::QuotaCooldown {
            resets_at_ms: Some(99_000),
        };
        reg.update_availability("external-bot-a", cooldown.clone())
            .expect("set cooldown");
        assert_eq!(
            reg.prepare_turn_request(
                "external-bot-a",
                "t-q".to_owned(),
                "room-1".to_owned(),
                vec![msg.clone()],
                1_300,
            ),
            Err(PairedBotError::BotUnavailable(cooldown.clone()))
        );
        assert_eq!(
            reg.dispatch_turn(&mut transport, pair.access_token.expose(), &req_ok, || {
                1_300
            }),
            Err(PairedBotError::BotUnavailable(cooldown))
        );
        assert_eq!(transport.calls, 1);

        let suspended = PairedBotAvailability::SubscriptionSuspended {
            reason: "no_allowance".to_owned(),
        };
        reg.update_availability("external-bot-a", suspended.clone())
            .expect("set suspended");
        assert_eq!(
            reg.prepare_turn_request(
                "external-bot-a",
                "t-s".to_owned(),
                "room-1".to_owned(),
                vec![msg],
                1_400,
            ),
            Err(PairedBotError::BotUnavailable(suspended.clone()))
        );
        assert_eq!(
            reg.dispatch_turn(&mut transport, pair.access_token.expose(), &req_ok, || {
                1_400
            }),
            Err(PairedBotError::BotUnavailable(suspended.clone()))
        );
        assert_eq!(transport.calls, 1);

        let entry = reg
            .get_roster_entry("external-bot-a")
            .expect("history preserved");
        assert_eq!(entry.display_name, "External Bot A");
        assert_eq!(entry.availability, suspended);
        assert!(!entry.removed);

        reg.update_availability("external-bot-a", PairedBotAvailability::Ready)
            .expect("restore ready");
        assert_eq!(
            reg.get_roster_entry("external-bot-a")
                .expect("entry")
                .availability,
            PairedBotAvailability::Ready
        );
    }

    #[test]
    fn revoked_bot_cannot_be_re_enabled_via_update_availability_and_expired_token_rejects_rollback()
    {
        let mut reg = enabled_registry();
        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        let pair = reg
            .exchange_pairing_code(
                &pairing_req(code.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair");
        let req = make_request("t-exp", "muse-ai", "room-1", 1);
        let resp = valid_response("t-exp", "muse-ai", "room-1", 1, "ok");

        assert_eq!(
            reg.validate_turn_response(
                &req,
                pair.access_token.expose(),
                &resp,
                pair.access_expires_at_ms
            ),
            Err(PairedBotError::TokenExpired)
        );
        assert_eq!(
            reg.validate_turn_response(&req, pair.access_token.expose(), &resp, 1_200),
            Err(PairedBotError::TokenExpired)
        );

        reg.update_availability("muse-ai", PairedBotAvailability::AuthExpired)
            .expect("auth expired");
        assert_eq!(
            reg.update_availability("muse-ai", PairedBotAvailability::Revoked)
                .expect("revoke via availability")
                .availability,
            PairedBotAvailability::Revoked
        );
        assert_eq!(
            reg.update_availability("muse-ai", PairedBotAvailability::Ready),
            Err(PairedBotError::BotRevoked)
        );
    }

    #[test]
    fn pkce_brute_force_hits_max_attempts_limit() {
        let mut reg = enabled_registry();
        let verifier = generate_pkce_verifier().expect("pkce verifier");
        let challenge = pkce_code_challenge_s256(verifier.as_str()).expect("pkce challenge");
        let auth_code = reg
            .issue_authorization_code(challenge.clone(), vec!["room-1".to_owned()], None, 1_000)
            .expect("auth code");
        let bad_verifier = format!(
            "{}{}",
            if verifier.starts_with('A') { 'B' } else { 'A' },
            &verifier[1..]
        );
        let req = PairedBotPairingRequest {
            grant_type: PairedBotGrantType::AuthorizationCode,
            code: Some(auth_code.code.expose().to_owned()),
            refresh_token: None,
            bot_id: "muse-ai".to_owned(),
            display_name: Some("Muse External".to_owned()),
            role: Some("reviewer".to_owned()),
            avatar: None,
            color: None,
            code_verifier: Some(bad_verifier),
            code_challenge_s256: Some(challenge.clone()),
        };
        for step in 0..DEFAULT_MAX_PAIRING_ATTEMPTS {
            assert_eq!(
                reg.exchange_pairing_code(&req, 1_100 + u64::from(step)),
                Err(PairedBotError::PkceInvalid)
            );
        }
        let valid_req = PairedBotPairingRequest {
            code_verifier: Some(verifier.as_str().to_owned()),
            ..req
        };
        assert_eq!(
            reg.exchange_pairing_code(&valid_req, 1_200),
            Err(PairedBotError::TooManyAttempts)
        );
    }

    #[test]
    fn validation_400_and_conflict_409_exhaust_attempts_and_unknown_codes_rate_limited() {
        let mut reg = PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            max_pairing_attempts: 3,
            ..PairedBotConfig::default()
        })
        .expect("registry");

        let c0 = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code 0");
        reg.exchange_pairing_code(&pairing_req(c0.code.expose(), "muse-ai", "Muse"), 1_001)
            .expect("pair muse-ai");

        let c1 = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 2_000)
            .expect("code 1");
        let bad_color = PairedBotPairingRequest {
            color: Some("bad".to_owned()),
            ..pairing_req(c1.code.expose(), "external-bot-a", "External Bot A")
        };
        assert_eq!(
            reg.exchange_pairing_code(&bad_color, 2_001)
                .expect_err("400")
                .http_status(),
            400
        );
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(c1.code.expose(), "muse-ai", "Duplicate"),
                2_002
            ),
            Err(PairedBotError::BotIdTaken)
        );
        assert_eq!(
            reg.exchange_pairing_code(&bad_color, 2_003)
                .expect_err("third failure")
                .http_status(),
            400
        );
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(c1.code.expose(), "external-bot-a", "External Bot A"),
                2_004
            ),
            Err(PairedBotError::TooManyAttempts)
        );
        assert_eq!(
            reg.exchange_pairing_code(&bad_color, 2_005),
            Err(PairedBotError::TooManyAttempts)
        );
        let consumed_bad = PairedBotPairingRequest {
            color: Some("bad".to_owned()),
            ..pairing_req(c0.code.expose(), "external-bot-a", "External Bot A")
        };
        assert_eq!(
            reg.exchange_pairing_code(&consumed_bad, 2_006),
            Err(PairedBotError::PairingCodeConsumed)
        );

        let max_unknown = reg.max_unknown_code_attempts();
        for step in 0..max_unknown {
            let fake = format!("pb_code_unknown_{step}");
            assert_eq!(
                reg.exchange_pairing_code(
                    &pairing_req(&fake, "external-bot-b", "External Bot B"),
                    3_000 + step as u64
                ),
                Err(PairedBotError::PairingCodeInvalid)
            );
        }
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req("pb_code_unknown_over", "external-bot-b", "External Bot B"),
                3_100
            ),
            Err(PairedBotError::TooManyAttempts)
        );
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req("pb_code_unknown_after", "external-bot-b", "External Bot B"),
                3_000 + UNKNOWN_CODE_WINDOW_MS + 100
            ),
            Err(PairedBotError::PairingCodeInvalid)
        );
    }

    #[test]
    fn dispatch_rejects_verified_usage_and_catches_in_flight_token_expiry_and_stale_token_epoch() {
        let mut reg = enabled_registry();
        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        let pair = reg
            .exchange_pairing_code(
                &pairing_req(code.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair");
        let req = make_request("t-ver", "muse-ai", "room-1", 1);
        let mut verified_resp = valid_response("t-ver", "muse-ai", "room-1", 1, "ok");
        verified_resp.usage = Some(af_protocol::PairedBotUsageReport {
            trust: af_protocol::PairedBotUsageTrust::Verified,
            input_tokens: Some(10),
            output_tokens: Some(5),
            total_tokens: Some(15),
            reported_model: Some("external-chat-v1".to_owned()),
        });
        assert_eq!(
            reg.validate_turn_response(&req, pair.access_token.expose(), &verified_resp, 1_200),
            Err(PairedBotError::Validation(
                PairedBotValidationError::InvalidUsage
            ))
        );
        let mut transport = FakeTransport {
            next_response: Some(verified_resp),
            calls: 0,
        };
        assert_eq!(
            reg.dispatch_turn(&mut transport, pair.access_token.expose(), &req, || {
                1_200
            }),
            Err(PairedBotError::Validation(
                PairedBotValidationError::InvalidUsage
            ))
        );

        let mut transport2 = FakeTransport {
            next_response: Some(valid_response("t-ver", "muse-ai", "room-1", 1, "ok")),
            calls: 0,
        };
        let mut tick = 0u64;
        let expires = pair.access_expires_at_ms;
        assert_eq!(
            reg.dispatch_turn(&mut transport2, pair.access_token.expose(), &req, || {
                tick += 1;
                if tick == 1 { expires - 1 } else { expires }
            }),
            Err(PairedBotError::TokenExpired)
        );
        assert_eq!(transport2.calls, 1);

        let mut reg2 = enabled_registry();
        let c1 = reg2
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("c1");
        let p1 = reg2
            .exchange_pairing_code(&pairing_req(c1.code.expose(), "muse-ai", "Muse"), 1_100)
            .expect("p1");
        reg2.revoke_paired_bot("muse-ai").expect("revoke");
        let c2 = reg2
            .issue_reconnect_code("muse-ai".to_owned(), vec!["room-1".to_owned()], None, 1_200)
            .expect("c2");
        let _p2 = reg2
            .exchange_pairing_code(&pairing_req(c2.code.expose(), "muse-ai", "Muse"), 1_300)
            .expect("p2");
        reg2.access_tokens.push(StoredAccessToken {
            token_hash: hash_with_domain(
                ACCESS_TOKEN_HASH_DOMAIN,
                p1.access_token.expose().as_bytes(),
            ),
            bot_id: "muse-ai".to_owned(),
            pairing_epoch: 1,
            token_family_id: p1.token_family_id.clone(),
            expires_at_ms: 9_999_999,
            revoked: true,
        });
        let epoch3_req = make_request("t-epoch", "muse-ai", "room-1", 3);
        let epoch3_resp = valid_response("t-epoch", "muse-ai", "room-1", 3, "ok");
        assert_eq!(
            reg2.validate_turn_response(&epoch3_req, p1.access_token.expose(), &epoch3_resp, 1_400),
            Err(PairedBotError::StalePairingEpoch {
                expected: 3,
                got: 1,
            })
        );
    }

    #[test]
    fn prunes_expired_consumed_codes_and_dead_token_families() {
        let mut reg = PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            pairing_ttl_ms: 1_000,
            max_active_codes: 2,
            ..PairedBotConfig::default()
        })
        .expect("registry");

        let c1 = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 100)
            .expect("c1");
        let _p1 = reg
            .exchange_pairing_code(&pairing_req(c1.code.expose(), "bot-one", "Bot One"), 150)
            .expect("p1");
        let c2 = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 200)
            .expect("c2");
        let _p2 = reg
            .exchange_pairing_code(&pairing_req(c2.code.expose(), "bot-two", "Bot Two"), 250)
            .expect("p2");

        assert_eq!(
            reg.issue_pairing_code(vec!["room-1".to_owned()], None, 300),
            Err(PairedBotError::CacheFull)
        );
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(c1.code.expose(), "bot-three", "Bot Three"),
                400
            ),
            Err(PairedBotError::PairingCodeConsumed)
        );

        let c3 = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_200)
            .expect("expired consumed codes pruned");
        assert_eq!(reg.codes.len(), 1);
        assert_eq!(c3.issued_at_ms, 1_200);

        let mut token_reg = enabled_registry();
        let tc = token_reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("tc");
        let tp1 = token_reg
            .exchange_pairing_code(&pairing_req(tc.code.expose(), "muse-ai", "Muse"), 1_100)
            .expect("tp1");
        let tp2 = token_reg
            .refresh_token("muse-ai", tp1.refresh_token.expose(), 1_200)
            .expect("tp2");
        token_reg
            .mint_token_pair("other-bot".to_owned(), 1, "other-family".to_owned(), 1_300)
            .expect("mint unrelated");
        assert_eq!(
            token_reg.refresh_token("muse-ai", tp1.refresh_token.expose(), 1_400),
            Err(PairedBotError::RefreshTokenReplayed)
        );
        let dead_now = 1_500 + PAIRED_BOT_DEFAULT_REFRESH_TTL_MS;
        token_reg.prune_tokens(dead_now);
        assert!(token_reg.access_tokens.is_empty());
        assert!(token_reg.refresh_tokens.is_empty());
        assert_eq!(
            token_reg.refresh_token("muse-ai", tp2.refresh_token.expose(), dead_now + 1),
            Err(PairedBotError::TokenInvalid)
        );
    }

    #[test]
    fn refresh_token_binds_bot_id_and_config_validates_ttl_bounds() {
        let mut reg = enabled_registry();
        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        let pair = reg
            .exchange_pairing_code(
                &pairing_req(code.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair");
        assert_eq!(
            reg.refresh_token("other-bot", pair.refresh_token.expose(), 1_200),
            Err(PairedBotError::BotIdMismatch)
        );
        let rotated = reg
            .refresh_token("muse-ai", pair.refresh_token.expose(), 1_300)
            .expect("original token still usable after mismatched attempt");
        assert_eq!(rotated.bot_id, "muse-ai");

        assert_eq!(
            PairedBotConfig {
                enabled: true,
                access_token_ttl_ms: 60_000,
                refresh_token_ttl_ms: 30_000,
                ..PairedBotConfig::default()
            }
            .validate(),
            Err(PairedBotError::InvalidConfig("access_token_ttl_ms"))
        );
        assert_eq!(
            PairedBotConfig {
                enabled: true,
                refresh_token_ttl_ms: MAX_REFRESH_TOKEN_TTL_MS + 1,
                ..PairedBotConfig::default()
            }
            .validate(),
            Err(PairedBotError::InvalidConfig("refresh_token_ttl_ms"))
        );
    }

    #[test]
    fn refresh_token_survives_prune_index_shift_for_one_and_two_earlier_bots() {
        let mut reg_one = enabled_registry();
        let c1 = reg_one
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("c1");
        let _p1 = reg_one
            .exchange_pairing_code(&pairing_req(c1.code.expose(), "bot-one", "Bot One"), 1_100)
            .expect("p1");
        let c_live = reg_one
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_200)
            .expect("c live");
        let p_live_1 = reg_one
            .exchange_pairing_code(
                &pairing_req(c_live.code.expose(), "bot-live", "Bot Live"),
                1_300,
            )
            .expect("p live 1");
        reg_one
            .revoke_paired_bot("bot-one")
            .expect("revoke bot-one");

        let p_live_2 = reg_one
            .refresh_token("bot-live", p_live_1.refresh_token.expose(), 1_400)
            .expect("refresh after 1 revoked earlier bot");
        let p_live_3 = reg_one
            .refresh_token("bot-live", p_live_2.refresh_token.expose(), 1_500)
            .expect("newly minted token refreshes cleanly after 1 pruned");
        assert_ne!(
            p_live_3.refresh_token.expose(),
            p_live_2.refresh_token.expose()
        );
        assert_eq!(
            reg_one.refresh_token("bot-live", p_live_1.refresh_token.expose(), 1_600),
            Err(PairedBotError::RefreshTokenReplayed)
        );

        let mut reg_one_replay = enabled_registry();
        let cr1 = reg_one_replay
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("cr1");
        let _pr1 = reg_one_replay
            .exchange_pairing_code(&pairing_req(cr1.code.expose(), "bot-one", "Bot One"), 1_100)
            .expect("pr1");
        let cr_live = reg_one_replay
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_200)
            .expect("cr live");
        let pr_live_1 = reg_one_replay
            .exchange_pairing_code(
                &pairing_req(cr_live.code.expose(), "bot-live", "Bot Live"),
                1_300,
            )
            .expect("pr live 1");
        reg_one_replay
            .revoke_paired_bot("bot-one")
            .expect("revoke bot-one");
        let _pr_live_2 = reg_one_replay
            .refresh_token("bot-live", pr_live_1.refresh_token.expose(), 1_400)
            .expect("refresh after 1 revoked earlier bot");
        assert_eq!(
            reg_one_replay.refresh_token("bot-live", pr_live_1.refresh_token.expose(), 1_500),
            Err(PairedBotError::RefreshTokenReplayed)
        );

        let mut reg_two_revoked = enabled_registry();
        for (idx, bot_id) in ["bot-one", "bot-two"].into_iter().enumerate() {
            let code = reg_two_revoked
                .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000 + idx as u64)
                .expect("earlier code");
            reg_two_revoked
                .exchange_pairing_code(&pairing_req(code.code.expose(), bot_id, "Earlier"), 1_100)
                .expect("earlier pair");
        }
        let c_live2 = reg_two_revoked
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_200)
            .expect("c live 2");
        let p_live2_1 = reg_two_revoked
            .exchange_pairing_code(
                &pairing_req(c_live2.code.expose(), "bot-live", "Bot Live"),
                1_300,
            )
            .expect("p live 2 1");
        reg_two_revoked
            .revoke_paired_bot("bot-one")
            .expect("revoke bot-one");
        reg_two_revoked
            .revoke_paired_bot("bot-two")
            .expect("revoke bot-two");
        let p_live2_2 = reg_two_revoked
            .refresh_token("bot-live", p_live2_1.refresh_token.expose(), 1_400)
            .expect("refresh after 2 revoked earlier bots");
        let _p_live2_3 = reg_two_revoked
            .refresh_token("bot-live", p_live2_2.refresh_token.expose(), 1_500)
            .expect("newly minted token refreshes cleanly after 2 revoked");
        assert_eq!(
            reg_two_revoked.refresh_token("bot-live", p_live2_1.refresh_token.expose(), 1_600),
            Err(PairedBotError::RefreshTokenReplayed)
        );

        let refresh_ttl = 10_000;
        let mut reg_two_expired = PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            access_token_ttl_ms: 5_000,
            refresh_token_ttl_ms: refresh_ttl,
            ..PairedBotConfig::default()
        })
        .expect("registry");
        for (idx, bot_id) in ["exp-one", "exp-two"].into_iter().enumerate() {
            let code = reg_two_expired
                .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000 + idx as u64)
                .expect("exp code");
            reg_two_expired
                .exchange_pairing_code(&pairing_req(code.code.expose(), bot_id, "Expired"), 1_000)
                .expect("exp pair");
        }
        let c_live_exp = reg_two_expired
            .issue_pairing_code(vec!["room-1".to_owned()], None, 5_000)
            .expect("live exp code");
        let p_live_exp_1 = reg_two_expired
            .exchange_pairing_code(
                &pairing_req(c_live_exp.code.expose(), "bot-live", "Bot Live"),
                6_000,
            )
            .expect("live exp pair");
        let after_expiry = 1_000 + refresh_ttl;
        let p_live_exp_2 = reg_two_expired
            .refresh_token(
                "bot-live",
                p_live_exp_1.refresh_token.expose(),
                after_expiry,
            )
            .expect("refresh after 2 expired earlier bots");
        let _p_live_exp_3 = reg_two_expired
            .refresh_token(
                "bot-live",
                p_live_exp_2.refresh_token.expose(),
                after_expiry + 100,
            )
            .expect("newly minted token refreshes cleanly after 2 expired");
        assert_eq!(
            reg_two_expired.refresh_token(
                "bot-live",
                p_live_exp_1.refresh_token.expose(),
                after_expiry + 200
            ),
            Err(PairedBotError::RefreshTokenReplayed)
        );
    }

    #[test]
    fn loopback_and_unspecified_ip_parser_blocks_all_public_fields() {
        let mut reg = enabled_registry();
        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        let pair = reg
            .exchange_pairing_code(
                &pairing_req(code.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair");
        let req = make_request("t-ip", "muse-ai", "room-1", 1);

        let blocked = [
            "127.0.0.2",
            "http://127.0.0.2:4317/health",
            "\"127.0.0.2\"",
            "(127.0.0.2)",
            "host:127.0.0.2:4317",
            "127.255.255.254",
            "0.0.0.0",
            "http://0.0.0.0:4317",
            "::",
            "[::]:4317",
            "0:0:0:0:0:0:0:0",
            "0:0:0:0:0:0:0:1",
            "[0:0:0:0:0:0:0:1]:4317",
            "http://[0:0:0:0:0:0:0:1]:4317/api",
            "0000:0000:0000:0000:0000:0000:0000:0001",
            "::1%lo0",
            "[::1%lo0]:4317",
            "::ffff:127.0.0.2",
            "::ffff:0.0.0.0",
            "127.0.0.1: 연결 실패",
            "dial tcp 127.0.0.1:4317: connection refused",
            "connect ::1: refused",
            "127.0.0.1에 연결할 수 없습니다",
            "localhost로 접속 실패",
            "localhost에서",
            "::1에서 거부됨",
            "[::1]에",
            "127.0.0.1:4317에서",
            "호스트127.0.0.1에서",
            "0.0.0.0으로 바인딩",
            "room-127.0.0.1",
            "room_127.0.0.1",
        ];

        for addr in blocked {
            let text_resp = valid_response("t-ip", "muse-ai", "room-1", 1, addr);
            assert_eq!(
                reg.validate_turn_response(&req, pair.access_token.expose(), &text_resp, 1_200),
                Err(PairedBotError::SecretLeakDetected),
                "text field should reject {addr}"
            );
            let mut model_resp = valid_response("t-ip", "muse-ai", "room-1", 1, "ok");
            model_resp.model = Some(addr.to_owned());
            assert_eq!(
                reg.validate_turn_response(&req, pair.access_token.expose(), &model_resp, 1_200),
                Err(PairedBotError::SecretLeakDetected),
                "model field should reject {addr}"
            );
            let mut usage_resp = valid_response("t-ip", "muse-ai", "room-1", 1, "ok");
            usage_resp.usage = Some(af_protocol::PairedBotUsageReport {
                trust: af_protocol::PairedBotUsageTrust::Unverified,
                input_tokens: Some(1),
                output_tokens: Some(1),
                total_tokens: Some(2),
                reported_model: Some(addr.to_owned()),
            });
            assert_eq!(
                reg.validate_turn_response(&req, pair.access_token.expose(), &usage_resp, 1_200),
                Err(PairedBotError::SecretLeakDetected),
                "reported_model field should reject {addr}"
            );
            assert_eq!(
                reg.update_availability(
                    "muse-ai",
                    PairedBotAvailability::SubscriptionSuspended {
                        reason: addr.to_owned(),
                    }
                ),
                Err(PairedBotError::SecretLeakDetected),
                "reason field should reject {addr}"
            );
            let profile_code = reg
                .issue_pairing_code(vec!["room-1".to_owned()], None, 1_300)
                .expect("profile code");
            let mut bad_name = pairing_req(profile_code.code.expose(), "ext-ip", addr);
            assert_eq!(
                reg.exchange_pairing_code(&bad_name, 1_301),
                Err(PairedBotError::SecretLeakDetected),
                "display_name field should reject {addr}"
            );
            bad_name.display_name = Some("Ext IP".to_owned());
            bad_name.role = Some(addr.to_owned());
            assert_eq!(
                reg.exchange_pairing_code(&bad_name, 1_302),
                Err(PairedBotError::SecretLeakDetected),
                "role field should reject {addr}"
            );
            bad_name.role = Some("reviewer".to_owned());
            bad_name.avatar = Some(addr.to_owned());
            assert_eq!(
                reg.exchange_pairing_code(&bad_name, 1_303),
                Err(PairedBotError::SecretLeakDetected),
                "avatar field should reject {addr}"
            );
        }

        let allowed = valid_response(
            "t-ip",
            "muse-ai",
            "room-1",
            1,
            "notlocalhost 10.0.0.0 2001:db8::1 2001:db8::127.0.0.1 ::0:2 std::net::IpAddr foo::1",
        );
        reg.validate_turn_response(&req, pair.access_token.expose(), &allowed, 1_400)
            .expect("non-loopback addresses and benign text allowed");
    }

    #[test]
    fn unknown_code_rate_limit_triggers_at_epoch_zero() {
        let mut reg = PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            max_pairing_attempts: 3,
            ..PairedBotConfig::default()
        })
        .expect("registry");
        let max_unknown = reg.max_unknown_code_attempts();
        for step in 0..max_unknown {
            let fake = format!("pb_code_zero_{step}");
            assert_eq!(
                reg.exchange_pairing_code(
                    &pairing_req(&fake, "external-bot-zero", "External Bot Zero"),
                    0
                ),
                Err(PairedBotError::PairingCodeInvalid)
            );
        }
        let err = reg
            .exchange_pairing_code(
                &pairing_req(
                    "pb_code_zero_over",
                    "external-bot-zero",
                    "External Bot Zero",
                ),
                0,
            )
            .expect_err("rate limit triggers at now_ms == 0");
        assert_eq!(err, PairedBotError::TooManyAttempts);
        assert_eq!(err.http_status(), 429);
        assert_eq!(
            reg.exchange_pairing_code(
                &pairing_req(
                    "pb_code_zero_after_window",
                    "external-bot-zero",
                    "External Bot Zero"
                ),
                UNKNOWN_CODE_WINDOW_MS
            ),
            Err(PairedBotError::PairingCodeInvalid)
        );
    }

    #[test]
    fn long_lived_active_family_bounds_consumed_refresh_tokens_without_cache_full() {
        let access_ttl = 1_000;
        let refresh_ttl = 10_000;
        let mut reg = PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            access_token_ttl_ms: access_ttl,
            refresh_token_ttl_ms: refresh_ttl,
            ..PairedBotConfig::default()
        })
        .expect("registry");

        let code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("code");
        let mut current = reg
            .exchange_pairing_code(&pairing_req(code.code.expose(), "muse-ai", "Muse"), 1_000)
            .expect("pair");
        let first_refresh = current.refresh_token.expose().to_owned();
        let mut now = 1_000u64;
        let mut previous_refresh = first_refresh.clone();

        for _ in 0..(MAX_CONSUMED_REFRESH_PER_FAMILY + 16) {
            now += 10;
            previous_refresh = current.refresh_token.expose().to_owned();
            current = reg
                .refresh_token("muse-ai", &previous_refresh, now)
                .expect("rapid rotation never hits CacheFull");
            assert!(reg.refresh_tokens.len() <= MAX_CONSUMED_REFRESH_PER_FAMILY + 2);
        }

        assert_eq!(
            reg.refresh_token("muse-ai", &first_refresh, now + 1),
            Err(PairedBotError::TokenInvalid)
        );
        assert_eq!(
            reg.refresh_token("muse-ai", &previous_refresh, now + 1),
            Err(PairedBotError::RefreshTokenReplayed)
        );

        let mut time_reg = PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            access_token_ttl_ms: access_ttl,
            refresh_token_ttl_ms: refresh_ttl,
            ..PairedBotConfig::default()
        })
        .expect("time registry");
        let tc = time_reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("tc");
        let mut tcur = time_reg
            .exchange_pairing_code(&pairing_req(tc.code.expose(), "muse-time", "Muse"), 1_000)
            .expect("tpair");
        let mut tnow = 1_000u64;
        let mut prev_t = tcur.refresh_token.expose().to_owned();
        for _ in 0..(MAX_STORED_TOKENS + 64) {
            tnow += access_ttl;
            prev_t = tcur.refresh_token.expose().to_owned();
            tcur = time_reg
                .refresh_token("muse-time", &prev_t, tnow)
                .expect("long-lived refresh never hits CacheFull");
        }
        assert!(time_reg.refresh_tokens.len() <= MAX_CONSUMED_REFRESH_PER_FAMILY + 2);
        assert_eq!(
            time_reg.refresh_token("muse-time", &prev_t, tnow + 1),
            Err(PairedBotError::RefreshTokenReplayed)
        );
    }

    #[test]
    fn many_active_families_enforce_global_consumed_budget_without_cache_full() {
        let family_count = 260usize;
        let mut reg = PairedBotRegistry::new(PairedBotConfig {
            enabled: true,
            access_token_ttl_ms: 100_000,
            refresh_token_ttl_ms: 1_000_000,
            max_active_codes: family_count,
            ..PairedBotConfig::default()
        })
        .expect("registry");

        let mut families: Vec<(String, PairedBotTokenPair, String)> =
            Vec::with_capacity(family_count);
        let mut now = 1_000u64;
        for idx in 0..family_count {
            let bot_id = format!("bot-{idx}");
            let code = reg
                .issue_pairing_code(vec!["room-1".to_owned()], None, now)
                .expect("code");
            let pair = reg
                .exchange_pairing_code(&pairing_req(code.code.expose(), &bot_id, "Bot"), now)
                .expect("pair");
            let prev_refresh = pair.refresh_token.expose().to_owned();
            families.push((bot_id, pair, prev_refresh));
        }

        let quiet_prev = {
            let (bot_id, pair, prev) = &mut families[0];
            now += 1;
            *prev = pair.refresh_token.expose().to_owned();
            *pair = reg
                .refresh_token(bot_id, prev, now)
                .expect("quiet family initial rotation");
            prev.clone()
        };

        for _ in 0..(MAX_CONSUMED_REFRESH_PER_FAMILY + 1) {
            now += 1;
            for (bot_id, pair, prev_refresh) in families.iter_mut().skip(1) {
                *prev_refresh = pair.refresh_token.expose().to_owned();
                *pair = reg
                    .refresh_token(bot_id, prev_refresh, now)
                    .expect("rotation never hits CacheFull");
            }
            assert!(
                reg.refresh_tokens.len() <= MAX_GLOBAL_CONSUMED_REFRESH_TOKENS + family_count + 1
            );
            assert!(reg.refresh_tokens.len() < MAX_STORED_TOKENS);
        }

        let quiet_prev_hash = hash_with_domain(REFRESH_TOKEN_HASH_DOMAIN, quiet_prev.as_bytes());
        assert!(find_refresh_token_index(&reg.refresh_tokens, &quiet_prev_hash).is_some());

        for (bot_id, pair, prev_refresh) in families.iter_mut() {
            now += 1;
            *prev_refresh = pair.refresh_token.expose().to_owned();
            *pair = reg
                .refresh_token(bot_id, prev_refresh, now)
                .expect("all 260 active families continue refreshing cleanly");
        }
        assert!(reg.refresh_tokens.len() < MAX_STORED_TOKENS);

        let (victim_bot, victim_pair, victim_prev) = families[0].clone();
        assert_eq!(
            reg.refresh_token(&victim_bot, &victim_prev, now + 1),
            Err(PairedBotError::RefreshTokenReplayed)
        );
        assert_eq!(
            reg.refresh_token(&victim_bot, victim_pair.refresh_token.expose(), now + 2),
            Err(PairedBotError::TokenInvalid)
        );
        assert_eq!(
            reg.verify_active_access_token(&victim_bot, victim_pair.access_token.expose(), now + 3),
            Err(PairedBotError::TokenInvalid)
        );

        let (survivor_bot, survivor_pair, _) = families[family_count - 1].clone();
        reg.refresh_token(&survivor_bot, survivor_pair.refresh_token.expose(), now + 4)
            .expect("other active families remain unaffected");
    }

    #[test]
    fn public_identifier_guards_reject_loopback_and_secrets() {
        let mut reg = enabled_registry();
        let active_code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
            .expect("active code");
        let pair = reg
            .exchange_pairing_code(
                &pairing_req(active_code.code.expose(), "muse-ai", "Muse External"),
                1_100,
            )
            .expect("pair");
        let unused_code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_200)
            .expect("unused code");

        let lowercase_secret = format!("pb_code_{}", "a".repeat(22));
        reg.codes.push(StoredPairingCode {
            code_hash: hash_with_domain(PAIRING_CODE_HASH_DOMAIN, lowercase_secret.as_bytes()),
            grant_type: PairedBotGrantType::Pairing,
            target_bot_id: None,
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-1".to_owned()],
            issued_at_ms: 1_200,
            expires_at_ms: 1_200 + PAIRED_BOT_MAX_PAIRING_TTL_MS,
            attempts: 0,
            consumed: false,
        });

        for bad_room in [
            "127.0.0.1",
            "localhost",
            "::1",
            "0.0.0.0",
            "room-127.0.0.1",
            "room_127.0.0.1",
            pair.access_token.expose(),
            pair.refresh_token.expose(),
            unused_code.code.expose(),
            lowercase_secret.as_str(),
        ] {
            assert_eq!(
                reg.issue_pairing_code(vec![bad_room.to_owned()], None, 1_300),
                Err(PairedBotError::SecretLeakDetected),
                "allowed_room_ids should reject {bad_room}"
            );
        }

        let bot_code = reg
            .issue_pairing_code(vec!["room-1".to_owned()], None, 1_400)
            .expect("bot code");
        for bad_bot_id in ["localhost", "my-localhost", lowercase_secret.as_str()] {
            assert_eq!(
                reg.exchange_pairing_code(
                    &pairing_req(bot_code.code.expose(), bad_bot_id, "Ext Bot"),
                    1_401
                ),
                Err(PairedBotError::SecretLeakDetected),
                "bot_id should reject {bad_bot_id}"
            );
        }

        let req = make_request("t-handoff", "muse-ai", "room-1", 1);
        for bad_handoff in ["localhost", "my-localhost", lowercase_secret.as_str()] {
            let mut resp = valid_response("t-handoff", "muse-ai", "room-1", 1, "ok");
            resp.handoff_bot_id = Some(bad_handoff.to_owned());
            assert_eq!(
                reg.validate_turn_response(&req, pair.access_token.expose(), &resp, 1_500),
                Err(PairedBotError::SecretLeakDetected),
                "handoff_bot_id should reject {bad_handoff}"
            );
        }

        let mut ok_resp = valid_response("t-handoff", "muse-ai", "room-1", 1, "ok");
        ok_resp.handoff_bot_id = Some("external-bot-a".to_owned());
        reg.validate_turn_response(&req, pair.access_token.expose(), &ok_resp, 1_500)
            .expect("safe handoff_bot_id accepted");
    }
}
