use std::fmt;

use serde::{Deserialize, Serialize};

use crate::remote::validate_remote_identifier;

pub const PAIRED_BOT_GRANT_PAIRING: &str = "urn:nara:bot-pairing";
pub const PAIRED_BOT_GRANT_AUTHORIZATION_CODE: &str = "authorization_code";
pub const PAIRED_BOT_GRANT_REFRESH_TOKEN: &str = "refresh_token";
pub const PAIRED_BOT_WRITE_MODE_READ_ONLY: &str = "read_only";
pub const PAIRED_BOT_TOOL_POLICY_NO_TOOLS: &str = "no_tools";
pub const PAIRED_BOT_MAX_PAIRING_TTL_MS: u64 = 24 * 60 * 60 * 1_000;
pub const PAIRED_BOT_DEFAULT_ACCESS_TTL_MS: u64 = 15 * 60 * 1_000;
pub const PAIRED_BOT_DEFAULT_REFRESH_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1_000;
pub const PAIRED_BOT_CODE_RANDOM_BYTES: usize = 16;
pub const PAIRED_BOT_TOKEN_RANDOM_BYTES: usize = 32;
pub const PAIRED_BOT_MIN_BOT_ID_LEN: usize = 2;
pub const PAIRED_BOT_MAX_BOT_ID_LEN: usize = 32;
pub const PAIRED_BOT_MAX_DISPLAY_NAME_LEN: usize = 64;
pub const PAIRED_BOT_MAX_ROLE_LEN: usize = 64;
pub const PAIRED_BOT_MAX_AVATAR_LEN: usize = 128;
pub const PAIRED_BOT_MAX_CODE_LEN: usize = 256;
pub const PAIRED_BOT_MAX_REFRESH_TOKEN_LEN: usize = 256;
pub const PAIRED_BOT_MAX_ALLOWED_ROOMS: usize = 64;
pub const PAIRED_BOT_MAX_MESSAGES_PER_TURN: usize = 128;
pub const PAIRED_BOT_MAX_TURN_TEXT_BYTES: usize = 64 * 1024;
pub const PAIRED_BOT_MAX_REASON_LEN: usize = 256;
pub const PAIRED_BOT_MAX_MODEL_LEN: usize = 128;
pub const PAIRED_BOT_PKCE_MIN_VERIFIER_LEN: usize = 43;
pub const PAIRED_BOT_PKCE_MAX_VERIFIER_LEN: usize = 128;
pub const PAIRED_BOT_PKCE_CHALLENGE_LEN: usize = 43;
pub const PAIRED_BOT_DEFAULT_ENABLED: bool = false;
pub const PAIRED_BOT_RESERVED_IDS: &[&str] = &["owner", "all", "system"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairedBotValidationError {
    InvalidBotId,
    ReservedBotId,
    InvalidDisplayName,
    InvalidRole,
    InvalidAvatar,
    InvalidColor,
    InvalidCode,
    InvalidRefreshToken,
    InvalidPkceVerifier,
    InvalidPkceChallenge,
    MissingField(&'static str),
    UnexpectedField(&'static str),
    InvalidIdentifier(&'static str),
    TooManyRooms,
    TooManyMessages,
    TextTooLarge,
    InvalidReason,
    InvalidModel,
    InvalidUsage,
    InvalidPairingEpoch,
    InvalidRoomId,
}

impl fmt::Display for PairedBotValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBotId => f.write_str("invalid bot_id format"),
            Self::ReservedBotId => f.write_str("bot_id is reserved"),
            Self::InvalidDisplayName => f.write_str("invalid display_name"),
            Self::InvalidRole => f.write_str("invalid role"),
            Self::InvalidAvatar => f.write_str("invalid avatar"),
            Self::InvalidColor => f.write_str("invalid #RRGGBB color"),
            Self::InvalidCode => f.write_str("invalid pairing or authorization code"),
            Self::InvalidRefreshToken => f.write_str("invalid refresh token"),
            Self::InvalidPkceVerifier => f.write_str("invalid PKCE code_verifier"),
            Self::InvalidPkceChallenge => f.write_str("invalid PKCE code_challenge_s256"),
            Self::MissingField(field) => write!(f, "missing required field: {field}"),
            Self::UnexpectedField(field) => write!(f, "unexpected field for grant_type: {field}"),
            Self::InvalidIdentifier(field) => write!(f, "invalid identifier: {field}"),
            Self::TooManyRooms => f.write_str("too many allowed rooms"),
            Self::TooManyMessages => f.write_str("too many messages in turn request"),
            Self::TextTooLarge => f.write_str("turn text exceeds byte limit"),
            Self::InvalidReason => f.write_str("invalid availability reason"),
            Self::InvalidModel => f.write_str("invalid model identifier"),
            Self::InvalidUsage => f.write_str("invalid usage report totals"),
            Self::InvalidPairingEpoch => f.write_str("pairing_epoch must be greater than zero"),
            Self::InvalidRoomId => f.write_str("invalid room_id"),
        }
    }
}

impl std::error::Error for PairedBotValidationError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairedBotGrantType {
    #[serde(rename = "urn:nara:bot-pairing")]
    Pairing,
    #[serde(rename = "authorization_code")]
    AuthorizationCode,
    #[serde(rename = "refresh_token")]
    RefreshToken,
}

impl PairedBotGrantType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pairing => PAIRED_BOT_GRANT_PAIRING,
            Self::AuthorizationCode => PAIRED_BOT_GRANT_AUTHORIZATION_CODE,
            Self::RefreshToken => PAIRED_BOT_GRANT_REFRESH_TOKEN,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PairedBotWriteMode {
    #[default]
    ReadOnly,
}

impl PairedBotWriteMode {
    pub const fn as_str(self) -> &'static str {
        PAIRED_BOT_WRITE_MODE_READ_ONLY
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PairedBotToolPolicy {
    #[default]
    NoTools,
}

impl PairedBotToolPolicy {
    pub const fn as_str(self) -> &'static str {
        PAIRED_BOT_TOOL_POLICY_NO_TOOLS
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PairedBotUsageTrust {
    Verified,
    #[default]
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairedBotUsageReport {
    #[serde(default)]
    pub trust: PairedBotUsageTrust,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u64>,
    #[serde(default)]
    pub reported_model: Option<String>,
}

impl PairedBotUsageReport {
    pub fn validate(&self) -> Result<(), PairedBotValidationError> {
        if let (Some(input), Some(output), Some(total)) =
            (self.input_tokens, self.output_tokens, self.total_tokens)
        {
            let sum = input
                .checked_add(output)
                .ok_or(PairedBotValidationError::InvalidUsage)?;
            if total < sum {
                return Err(PairedBotValidationError::InvalidUsage);
            }
        }
        if let Some(ref model) = self.reported_model {
            validate_bounded_text(
                model,
                PAIRED_BOT_MAX_MODEL_LEN,
                PairedBotValidationError::InvalidModel,
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PairedBotAvailability {
    Ready,
    QuotaCooldown { resets_at_ms: Option<u64> },
    SubscriptionSuspended { reason: String },
    AuthExpired,
    Revoked,
}

impl PairedBotAvailability {
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub fn validate(&self) -> Result<(), PairedBotValidationError> {
        if let Self::SubscriptionSuspended { reason } = self {
            validate_bounded_text(
                reason,
                PAIRED_BOT_MAX_REASON_LEN,
                PairedBotValidationError::InvalidReason,
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairedBotPairingRequest {
    pub grant_type: PairedBotGrantType,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    pub bot_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub code_verifier: Option<String>,
    #[serde(default)]
    pub code_challenge_s256: Option<String>,
}

impl fmt::Debug for PairedBotPairingRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedBotPairingRequest")
            .field("grant_type", &self.grant_type)
            .field("code", &self.code.as_ref().map(|_| "[REDACTED]"))
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("bot_id", &self.bot_id)
            .field("display_name", &self.display_name)
            .field("role", &self.role)
            .field("avatar", &self.avatar)
            .field("color", &self.color)
            .field(
                "code_verifier",
                &self.code_verifier.as_ref().map(|_| "[REDACTED]"),
            )
            .field("code_challenge_s256", &self.code_challenge_s256)
            .finish()
    }
}

impl PairedBotPairingRequest {
    pub fn validate(&self) -> Result<(), PairedBotValidationError> {
        validate_paired_bot_id(&self.bot_id)?;
        match self.grant_type {
            PairedBotGrantType::Pairing => {
                if self.refresh_token.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("refreshToken"));
                }
                if self.code_verifier.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("codeVerifier"));
                }
                if self.code_challenge_s256.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField(
                        "codeChallengeS256",
                    ));
                }
                let code = self
                    .code
                    .as_deref()
                    .ok_or(PairedBotValidationError::MissingField("code"))?;
                validate_secret_token(
                    code,
                    PAIRED_BOT_MAX_CODE_LEN,
                    PairedBotValidationError::InvalidCode,
                )?;
                self.validate_profile_fields()?;
            }
            PairedBotGrantType::AuthorizationCode => {
                if self.refresh_token.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("refreshToken"));
                }
                let code = self
                    .code
                    .as_deref()
                    .ok_or(PairedBotValidationError::MissingField("code"))?;
                validate_secret_token(
                    code,
                    PAIRED_BOT_MAX_CODE_LEN,
                    PairedBotValidationError::InvalidCode,
                )?;
                let verifier = self
                    .code_verifier
                    .as_deref()
                    .ok_or(PairedBotValidationError::MissingField("codeVerifier"))?;
                validate_pkce_verifier(verifier)?;
                if let Some(challenge) = self.code_challenge_s256.as_deref() {
                    validate_pkce_challenge_s256(challenge)?;
                }
                self.validate_profile_fields()?;
            }
            PairedBotGrantType::RefreshToken => {
                if self.code.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("code"));
                }
                if self.code_verifier.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("codeVerifier"));
                }
                if self.code_challenge_s256.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField(
                        "codeChallengeS256",
                    ));
                }
                if self.display_name.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("displayName"));
                }
                if self.role.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("role"));
                }
                if self.avatar.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("avatar"));
                }
                if self.color.is_some() {
                    return Err(PairedBotValidationError::UnexpectedField("color"));
                }
                let token = self
                    .refresh_token
                    .as_deref()
                    .ok_or(PairedBotValidationError::MissingField("refreshToken"))?;
                validate_secret_token(
                    token,
                    PAIRED_BOT_MAX_REFRESH_TOKEN_LEN,
                    PairedBotValidationError::InvalidRefreshToken,
                )?;
            }
        }
        Ok(())
    }

    fn validate_profile_fields(&self) -> Result<(), PairedBotValidationError> {
        let display_name = self
            .display_name
            .as_deref()
            .ok_or(PairedBotValidationError::MissingField("displayName"))?;
        validate_bounded_text(
            display_name,
            PAIRED_BOT_MAX_DISPLAY_NAME_LEN,
            PairedBotValidationError::InvalidDisplayName,
        )?;
        let role = self
            .role
            .as_deref()
            .ok_or(PairedBotValidationError::MissingField("role"))?;
        validate_bounded_text(
            role,
            PAIRED_BOT_MAX_ROLE_LEN,
            PairedBotValidationError::InvalidRole,
        )?;
        if let Some(avatar) = self.avatar.as_deref() {
            validate_bounded_text(
                avatar,
                PAIRED_BOT_MAX_AVATAR_LEN,
                PairedBotValidationError::InvalidAvatar,
            )?;
        }
        if let Some(color) = self.color.as_deref() {
            validate_hex_color(color)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairedBotRosterEntry {
    pub bot_id: String,
    pub display_name: String,
    pub role: String,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    pub removed: bool,
    pub availability: PairedBotAvailability,
    pub pairing_epoch: u64,
    pub write_mode: PairedBotWriteMode,
    pub tool_policy: PairedBotToolPolicy,
    pub allowed_room_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairedBotMessage {
    pub message_id: String,
    pub sender_id: String,
    pub text: String,
    pub sent_at_ms: u64,
}

impl PairedBotMessage {
    pub fn validate(&self) -> Result<(), PairedBotValidationError> {
        validate_remote_identifier(&self.message_id, "messageId")
            .map_err(|_| PairedBotValidationError::InvalidIdentifier("messageId"))?;
        validate_remote_identifier(&self.sender_id, "senderId")
            .map_err(|_| PairedBotValidationError::InvalidIdentifier("senderId"))?;
        if self.text.len() > PAIRED_BOT_MAX_TURN_TEXT_BYTES {
            return Err(PairedBotValidationError::TextTooLarge);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairedBotTurnRequest {
    pub turn_id: String,
    pub bot_id: String,
    pub room_id: String,
    pub pairing_epoch: u64,
    pub write_mode: PairedBotWriteMode,
    pub tool_policy: PairedBotToolPolicy,
    pub allowed_messages: Vec<PairedBotMessage>,
    pub issued_at_ms: u64,
}

impl PairedBotTurnRequest {
    pub fn validate(&self) -> Result<(), PairedBotValidationError> {
        validate_remote_identifier(&self.turn_id, "turnId")
            .map_err(|_| PairedBotValidationError::InvalidIdentifier("turnId"))?;
        validate_paired_bot_id(&self.bot_id)?;
        validate_remote_identifier(&self.room_id, "roomId")
            .map_err(|_| PairedBotValidationError::InvalidRoomId)?;
        if self.pairing_epoch == 0 {
            return Err(PairedBotValidationError::InvalidPairingEpoch);
        }
        if self.allowed_messages.len() > PAIRED_BOT_MAX_MESSAGES_PER_TURN {
            return Err(PairedBotValidationError::TooManyMessages);
        }
        let mut total_bytes = 0usize;
        for msg in &self.allowed_messages {
            msg.validate()?;
            total_bytes = total_bytes
                .checked_add(msg.text.len())
                .ok_or(PairedBotValidationError::TextTooLarge)?;
            if total_bytes > PAIRED_BOT_MAX_TURN_TEXT_BYTES {
                return Err(PairedBotValidationError::TextTooLarge);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairedBotTurnResponse {
    pub turn_id: String,
    pub bot_id: String,
    pub room_id: String,
    pub pairing_epoch: u64,
    pub write_mode: String,
    pub tool_policy: String,
    pub text: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub usage: Option<PairedBotUsageReport>,
    #[serde(default)]
    pub requested_host_access: Option<String>,
    #[serde(default)]
    pub handoff_bot_id: Option<String>,
}

impl PairedBotTurnResponse {
    pub fn validate(&self) -> Result<(), PairedBotValidationError> {
        validate_remote_identifier(&self.turn_id, "turnId")
            .map_err(|_| PairedBotValidationError::InvalidIdentifier("turnId"))?;
        validate_paired_bot_id(&self.bot_id)?;
        validate_remote_identifier(&self.room_id, "roomId")
            .map_err(|_| PairedBotValidationError::InvalidRoomId)?;
        if self.pairing_epoch == 0 {
            return Err(PairedBotValidationError::InvalidPairingEpoch);
        }
        if self.text.len() > PAIRED_BOT_MAX_TURN_TEXT_BYTES {
            return Err(PairedBotValidationError::TextTooLarge);
        }
        if let Some(ref model) = self.model {
            validate_bounded_text(
                model,
                PAIRED_BOT_MAX_MODEL_LEN,
                PairedBotValidationError::InvalidModel,
            )?;
        }
        if let Some(ref usage) = self.usage {
            if usage.trust == PairedBotUsageTrust::Verified {
                return Err(PairedBotValidationError::InvalidUsage);
            }
            usage.validate()?;
        }
        if let Some(ref handoff) = self.handoff_bot_id {
            validate_paired_bot_id(handoff)?;
        }
        Ok(())
    }
}

pub fn validate_paired_bot_id(bot_id: &str) -> Result<(), PairedBotValidationError> {
    let bytes = bot_id.as_bytes();
    if bytes.len() < PAIRED_BOT_MIN_BOT_ID_LEN || bytes.len() > PAIRED_BOT_MAX_BOT_ID_LEN {
        return Err(PairedBotValidationError::InvalidBotId);
    }
    if !bytes[0].is_ascii_lowercase() {
        return Err(PairedBotValidationError::InvalidBotId);
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return Err(PairedBotValidationError::InvalidBotId);
    }
    if PAIRED_BOT_RESERVED_IDS.contains(&bot_id) {
        return Err(PairedBotValidationError::ReservedBotId);
    }
    Ok(())
}

pub fn validate_hex_color(color: &str) -> Result<(), PairedBotValidationError> {
    let bytes = color.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        return Err(PairedBotValidationError::InvalidColor);
    }
    Ok(())
}

pub fn validate_bounded_text(
    value: &str,
    max_chars: usize,
    err: PairedBotValidationError,
) -> Result<(), PairedBotValidationError> {
    if value.is_empty()
        || value.len() > max_chars.saturating_mul(4)
        || value.trim() != value
        || value.chars().count() > max_chars
    {
        return Err(err);
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(err);
    }
    Ok(())
}

pub fn validate_allowed_room_ids(room_ids: &[String]) -> Result<(), PairedBotValidationError> {
    if room_ids.len() > PAIRED_BOT_MAX_ALLOWED_ROOMS {
        return Err(PairedBotValidationError::TooManyRooms);
    }
    for room_id in room_ids {
        validate_remote_identifier(room_id, "roomId")
            .map_err(|_| PairedBotValidationError::InvalidRoomId)?;
    }
    Ok(())
}

fn validate_secret_token(
    value: &str,
    max_len: usize,
    err: PairedBotValidationError,
) -> Result<(), PairedBotValidationError> {
    if value.is_empty() || value.len() > max_len {
        return Err(err);
    }
    if !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(err);
    }
    Ok(())
}

pub fn validate_pkce_verifier(verifier: &str) -> Result<(), PairedBotValidationError> {
    if verifier.len() < PAIRED_BOT_PKCE_MIN_VERIFIER_LEN
        || verifier.len() > PAIRED_BOT_PKCE_MAX_VERIFIER_LEN
    {
        return Err(PairedBotValidationError::InvalidPkceVerifier);
    }
    if !verifier
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    {
        return Err(PairedBotValidationError::InvalidPkceVerifier);
    }
    Ok(())
}

pub fn validate_pkce_challenge_s256(challenge: &str) -> Result<(), PairedBotValidationError> {
    if challenge.len() != PAIRED_BOT_PKCE_CHALLENGE_LEN {
        return Err(PairedBotValidationError::InvalidPkceChallenge);
    }
    if !challenge
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(PairedBotValidationError::InvalidPkceChallenge);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bot_id_accepts_valid_and_rejects_reserved_and_invalid() {
        assert!(validate_paired_bot_id("muse-ai").is_ok());
        assert!(validate_paired_bot_id("external_bot_2").is_ok());
        assert!(validate_paired_bot_id("ab").is_ok());
        assert!(validate_paired_bot_id(&"a".repeat(32)).is_ok());

        assert_eq!(
            validate_paired_bot_id("owner"),
            Err(PairedBotValidationError::ReservedBotId)
        );
        assert_eq!(
            validate_paired_bot_id("all"),
            Err(PairedBotValidationError::ReservedBotId)
        );
        assert_eq!(
            validate_paired_bot_id("system"),
            Err(PairedBotValidationError::ReservedBotId)
        );
        assert_eq!(
            validate_paired_bot_id("a"),
            Err(PairedBotValidationError::InvalidBotId)
        );
        assert_eq!(
            validate_paired_bot_id("1bot"),
            Err(PairedBotValidationError::InvalidBotId)
        );
        assert_eq!(
            validate_paired_bot_id("Muse"),
            Err(PairedBotValidationError::InvalidBotId)
        );
        assert_eq!(
            validate_paired_bot_id("bot.ext"),
            Err(PairedBotValidationError::InvalidBotId)
        );
        assert_eq!(
            validate_paired_bot_id(&"a".repeat(33)),
            Err(PairedBotValidationError::InvalidBotId)
        );
    }

    #[test]
    fn hex_color_requires_exact_rrggbb() {
        assert!(validate_hex_color("#00aAff").is_ok());
        assert!(validate_hex_color("#123456").is_ok());
        assert_eq!(
            validate_hex_color("#fff"),
            Err(PairedBotValidationError::InvalidColor)
        );
        assert_eq!(
            validate_hex_color("123456"),
            Err(PairedBotValidationError::InvalidColor)
        );
        assert_eq!(
            validate_hex_color("#12345g"),
            Err(PairedBotValidationError::InvalidColor)
        );
    }

    #[test]
    fn pairing_request_grant_types_roundtrip_and_redact_debug() {
        let raw = json!({
            "grantType": "urn:nara:bot-pairing",
            "code": "pb_code_super_secret",
            "botId": "muse-ai",
            "displayName": "Muse External",
            "role": "reviewer",
            "avatar": "muse-avatar",
            "color": "#3B82F6"
        });
        let req: PairedBotPairingRequest = serde_json::from_value(raw).expect("parse request");
        assert_eq!(req.grant_type, PairedBotGrantType::Pairing);
        req.validate().expect("valid request");
        let dbg = format!("{req:?}");
        assert!(!dbg.contains("pb_code_super_secret"));
        assert!(dbg.contains("[REDACTED]"));

        let unknown = json!({
            "grantType": "urn:nara:bot-pairing",
            "code": "pb_code_abc",
            "botId": "muse-ai",
            "displayName": "Muse",
            "role": "reviewer",
            "installToken": "must-reject"
        });
        assert!(serde_json::from_value::<PairedBotPairingRequest>(unknown).is_err());
    }

    #[test]
    fn turn_response_rejects_unknown_fields_and_invalid_usage_totals() {
        let bad_field = json!({
            "turnId": "turn-1",
            "botId": "muse-ai",
            "roomId": "room-1",
            "pairingEpoch": 1,
            "writeMode": "read_only",
            "toolPolicy": "no_tools",
            "text": "hello",
            "installToken": "stolen"
        });
        assert!(serde_json::from_value::<PairedBotTurnResponse>(bad_field).is_err());

        let bad_usage = PairedBotUsageReport {
            trust: PairedBotUsageTrust::Unverified,
            input_tokens: Some(100),
            output_tokens: Some(50),
            total_tokens: Some(120),
            reported_model: Some("muse-external-1".to_owned()),
        };
        assert_eq!(
            bad_usage.validate(),
            Err(PairedBotValidationError::InvalidUsage)
        );
    }

    #[test]
    fn roster_entry_contains_public_metadata_only() {
        let entry = PairedBotRosterEntry {
            bot_id: "muse-ai".to_owned(),
            display_name: "Muse External".to_owned(),
            role: "reviewer".to_owned(),
            avatar: Some("muse".to_owned()),
            color: Some("#3B82F6".to_owned()),
            removed: false,
            availability: PairedBotAvailability::Ready,
            pairing_epoch: 1,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
            allowed_room_ids: vec!["room-1".to_owned()],
        };
        let value = serde_json::to_value(&entry).expect("serialize roster entry");
        let obj = value.as_object().expect("object");
        for forbidden in [
            "token",
            "accessToken",
            "refreshToken",
            "code",
            "joinCode",
            "secret",
            "installToken",
        ] {
            assert!(!obj.contains_key(forbidden));
        }
        let parsed: PairedBotRosterEntry =
            serde_json::from_value(value).expect("deserialize roster entry");
        assert_eq!(parsed, entry);
    }

    #[test]
    fn refresh_grant_rejects_unexpected_profile_fields() {
        for field in ["displayName", "role", "avatar", "color"] {
            let mut raw = json!({
                "grantType": "refresh_token",
                "refreshToken": "pb_rt_valid_token",
                "botId": "muse-ai"
            });
            raw.as_object_mut()
                .expect("object")
                .insert(field.to_owned(), json!("value"));
            let req: PairedBotPairingRequest = serde_json::from_value(raw).expect("parse refresh");
            assert_eq!(
                req.validate(),
                Err(PairedBotValidationError::UnexpectedField(field))
            );
        }
    }

    #[test]
    fn turn_response_rejects_verified_usage_self_attestation() {
        let host_verified = PairedBotUsageReport {
            trust: PairedBotUsageTrust::Verified,
            input_tokens: Some(10),
            output_tokens: Some(5),
            total_tokens: Some(15),
            reported_model: Some("external-chat-v1".to_owned()),
        };
        assert!(host_verified.validate().is_ok());

        let resp = PairedBotTurnResponse {
            turn_id: "turn-1".to_owned(),
            bot_id: "muse-ai".to_owned(),
            room_id: "room-1".to_owned(),
            pairing_epoch: 1,
            write_mode: PAIRED_BOT_WRITE_MODE_READ_ONLY.to_owned(),
            tool_policy: PAIRED_BOT_TOOL_POLICY_NO_TOOLS.to_owned(),
            text: "ok".to_owned(),
            model: Some("external-chat-v1".to_owned()),
            usage: Some(host_verified),
            requested_host_access: None,
            handoff_bot_id: None,
        };
        assert_eq!(resp.validate(), Err(PairedBotValidationError::InvalidUsage));
    }

    #[test]
    fn bounded_text_rejects_outer_whitespace_control_chars_and_untrimmed_overflow() {
        for bad in [" lead", "trail ", "a\nb", "a\rb", "a\tb", "   ", ""] {
            assert_eq!(
                validate_bounded_text(bad, 16, PairedBotValidationError::InvalidModel),
                Err(PairedBotValidationError::InvalidModel)
            );
        }
        let padded = format!(" {} ", "a".repeat(16));
        assert_eq!(
            validate_bounded_text(&padded, 16, PairedBotValidationError::InvalidModel),
            Err(PairedBotValidationError::InvalidModel)
        );
        assert!(
            validate_bounded_text(
                "external-chat-v1",
                16,
                PairedBotValidationError::InvalidModel
            )
            .is_ok()
        );
    }
}
