use std::collections::BTreeSet;

use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{chat, denied, missing, owner_binding};
use crate::bot_workflows::personal::{WorkflowServer, current};
use crate::channel_pairings::ct_eq_hex_64;
use crate::write::{append_event_on_conn, new_uuid, now_millis};
use crate::write_bots::{estop_epoch_on_conn, is_estop_on_conn};
use crate::{DbError, DeskDb};

const DEFAULT_ACTION_TTL_MS: i64 = 5 * 60_000;
const MIN_ACTION_TTL_MS: i64 = 5_000;
const MAX_ACTION_TTL_MS: i64 = 30 * 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PersonalActionKind {
    #[serde(rename = "mail.send")]
    MailSend,
    #[serde(rename = "channel.send")]
    ChannelSend,
    #[serde(rename = "calendar.create")]
    CalendarCreate,
}

impl PersonalActionKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "mail.send" => Some(Self::MailSend),
            "channel.send" => Some(Self::ChannelSend),
            "calendar.create" => Some(Self::CalendarCreate),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MailSend => "mail.send",
            Self::ChannelSend => "channel.send",
            Self::CalendarCreate => "calendar.create",
        }
    }

    pub const fn service_kind(self) -> &'static str {
        match self {
            Self::MailSend => "gmail",
            Self::ChannelSend => "slack",
            Self::CalendarCreate => "google_calendar",
        }
    }

    pub const fn bot_action_class(self) -> &'static str {
        match self {
            Self::MailSend | Self::ChannelSend => "send",
            Self::CalendarCreate => "write_external",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalActionActorKind {
    LocalOwner,
    AttachOwner,
    MobileStandard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalActionActor {
    pub kind: PersonalActionActorKind,
    pub actor: String,
    pub device_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MailSendPayload {
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    #[serde(default)]
    pub reply_to_message_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChannelSendPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    pub channel_id: String,
    #[serde(default)]
    pub thread_ts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CalendarCreatePayload {
    pub calendar_id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub time_zone: String,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub allow_conflicts: bool,
    #[serde(default)]
    pub attendees: Vec<String>,
    #[serde(default)]
    pub send_invites: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub reminder_minutes: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct NormalizedActionPayload {
    pub canonical_value: Value,
    pub canonical_json: String,
    pub target_ref: String,
    pub reconcile_scope: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalActionSummary {
    pub action_id: String,
    pub approval_id: Option<String>,
    pub owner: String,
    pub device_scope: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub connection_id: String,
    pub connector_id: String,
    pub service_kind: String,
    pub account_id: String,
    pub action_kind: String,
    pub state: String,
    pub canonical_payload_sha256: String,
    pub effect_fingerprint: String,
    pub effect_id: String,
    pub permission_version: i64,
    pub policy_epoch: i64,
    pub expires_at: i64,
    pub confirm_repeat: bool,
    pub target_ref: String,
    pub preview: Option<Value>,
    pub approved_at: Option<i64>,
    pub approved_by: Option<String>,
    pub approved_device: Option<String>,
    pub claimed_at: Option<i64>,
    pub dispatch_attempted_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub outcome_code: Option<String>,
    pub external_ref: Option<String>,
    pub external_link: Option<String>,
    pub confirmed_start: Option<String>,
    pub confirmed_end: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalActionAuditRecord {
    pub audit_id: String,
    pub action_id: String,
    pub effect_id: String,
    pub event_kind: String,
    pub actor: String,
    pub device_id: String,
    pub recorded_at: i64,
    pub action_kind: String,
    pub connection_id: String,
    pub target_ref: String,
    pub outcome: String,
    pub outcome_code: String,
    pub external_ref: Option<String>,
    pub permission_version: i64,
}

#[derive(Debug, Clone)]
pub struct ProposePersonalActionInput {
    pub owner: String,
    pub actor: PersonalActionActor,
    pub device_scope: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub connection_id: String,
    pub action_kind: PersonalActionKind,
    pub raw_payload: Value,
    pub ttl_ms: Option<i64>,
    pub confirm_repeat: bool,
}

#[derive(Debug, Clone)]
pub struct EditPersonalActionInput {
    pub owner: String,
    pub actor: PersonalActionActor,
    pub action_id: String,
    pub connection_id: Option<String>,
    pub raw_payload: Value,
    pub device_scope: Option<String>,
    pub ttl_ms: Option<i64>,
    pub confirm_repeat: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct DecidePersonalActionInput {
    pub owner: String,
    pub actor: PersonalActionActor,
    pub action_id: String,
    pub approval_id: String,
    pub canonical_payload_sha256: String,
    pub permission_version: i64,
    pub effect_id: String,
}

#[derive(Debug, Clone)]
pub struct RejectPersonalActionInput {
    pub owner: String,
    pub actor: PersonalActionActor,
    pub action_id: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ClaimPersonalActionInput {
    pub owner: String,
    pub actor: PersonalActionActor,
    pub boot_id: String,
    pub lease_id: String,
    pub action_id: String,
    pub approval_id: String,
    pub canonical_payload_sha256: String,
    pub permission_version: i64,
    pub effect_id: String,
}

#[derive(Debug, Clone)]
pub struct ClaimedPersonalAction {
    pub action_id: String,
    pub approval_id: String,
    pub lease_id: String,
    pub connection_id: String,
    pub connector_id: String,
    pub is_oauth_source: bool,
    pub service_kind: String,
    pub account_id: String,
    pub action_kind: PersonalActionKind,
    pub effect_id: String,
    pub canonical_payload_sha256: String,
    pub permission_version: i64,
    pub target_ref: String,
    pub reconcile_scope: String,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct ReconcileTarget {
    pub action_id: String,
    pub effect_id: String,
    pub connection_id: String,
    pub connector_id: String,
    pub is_oauth_source: bool,
    pub service_kind: String,
    pub account_id: String,
    pub action_kind: PersonalActionKind,
    pub permission_version: i64,
    pub target_ref: String,
    pub reconcile_scope: String,
}

#[derive(Debug, Clone)]
pub struct FinalizePersonalActionInput<'a> {
    pub owner: &'a str,
    pub actor: &'a PersonalActionActor,
    pub action_id: &'a str,
    pub lease_id: &'a str,
    pub outcome: PersonalActionOutcome,
    pub outcome_code: &'a str,
    pub external_ref: Option<&'a str>,
    pub external_link: Option<&'a str>,
    pub confirmed_start: Option<&'a str>,
    pub confirmed_end: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct ApplyReconcilePersonalActionInput<'a> {
    pub owner: &'a str,
    pub actor: &'a PersonalActionActor,
    pub action_id: &'a str,
    pub outcome: PersonalActionOutcome,
    pub outcome_code: &'a str,
    pub external_ref: Option<&'a str>,
    pub external_link: Option<&'a str>,
    pub confirmed_start: Option<&'a str>,
    pub confirmed_end: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalActionOutcome {
    Succeeded,
    FailedConfirmed,
    OutcomeUncertain,
}

impl PersonalActionOutcome {
    pub const fn as_state(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::FailedConfirmed => "failed_confirmed",
            Self::OutcomeUncertain => "outcome_uncertain",
        }
    }
}

pub(super) const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS personal_action_permissions (
    connection_id TEXT NOT NULL REFERENCES personal_connections(id) ON DELETE CASCADE,
    bot TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    action_kind TEXT NOT NULL CHECK(action_kind IN ('mail.send','channel.send','calendar.create')),
    policy_epoch INTEGER NOT NULL,
    binding_generation INTEGER NOT NULL,
    PRIMARY KEY (connection_id, bot, conversation_id, action_kind)
);
CREATE TABLE IF NOT EXISTS personal_action_approvals (
    action_id TEXT PRIMARY KEY NOT NULL,
    approval_id TEXT UNIQUE,
    owner TEXT NOT NULL,
    binding TEXT NOT NULL,
    device_scope TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    connector_id TEXT NOT NULL,
    service_kind TEXT NOT NULL CHECK(service_kind IN ('gmail','slack','google_calendar')),
    account_id TEXT NOT NULL,
    action_kind TEXT NOT NULL CHECK(action_kind IN ('mail.send','channel.send','calendar.create')),
    state TEXT NOT NULL CHECK(state IN ('proposed','pending_approval','claimed','succeeded','failed_confirmed','outcome_uncertain','rejected','expired','revoked')),
    canonical_payload_sha256 TEXT NOT NULL CHECK(length(canonical_payload_sha256) = 64 AND canonical_payload_sha256 NOT GLOB '*[^0-9a-f]*'),
    effect_fingerprint TEXT NOT NULL CHECK(length(effect_fingerprint) = 64 AND effect_fingerprint NOT GLOB '*[^0-9a-f]*'),
    effect_id TEXT NOT NULL UNIQUE,
    permission_version INTEGER NOT NULL,
    policy_epoch INTEGER NOT NULL,
    binding_generation INTEGER NOT NULL,
    estop_epoch INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    confirm_repeat INTEGER NOT NULL DEFAULT 0 CHECK(confirm_repeat IN (0, 1)),
    target_ref TEXT NOT NULL,
    reconcile_scope TEXT NOT NULL,
    payload_json TEXT,
    approved_at INTEGER,
    approved_by TEXT,
    approved_device TEXT,
    lease_id TEXT UNIQUE,
    lease_boot_id TEXT,
    claimed_at INTEGER,
    dispatch_attempted_at INTEGER,
    completed_at INTEGER,
    outcome_code TEXT,
    external_ref TEXT,
    external_link TEXT,
    confirmed_start TEXT,
    confirmed_end TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS personal_action_dedup_idx
    ON personal_action_approvals(owner, service_kind, account_id, effect_fingerprint, state);
CREATE INDEX IF NOT EXISTS personal_action_conn_state_idx
    ON personal_action_approvals(connection_id, state);
CREATE TABLE IF NOT EXISTS personal_action_audit (
    audit_id TEXT PRIMARY KEY NOT NULL,
    action_id TEXT NOT NULL,
    effect_id TEXT NOT NULL,
    event_kind TEXT NOT NULL,
    actor TEXT NOT NULL,
    device_id TEXT NOT NULL,
    recorded_at INTEGER NOT NULL,
    action_kind TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    target_ref TEXT NOT NULL,
    outcome TEXT NOT NULL,
    outcome_code TEXT NOT NULL,
    external_ref TEXT,
    permission_version INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS personal_action_audit_action_idx
    ON personal_action_audit(action_id, recorded_at);
CREATE TRIGGER IF NOT EXISTS personal_clear_action_permissions
AFTER UPDATE OF status ON personal_connections WHEN NEW.status <> 'active'
BEGIN
    DELETE FROM personal_action_permissions WHERE connection_id = NEW.id;
    UPDATE bot_approvals SET status = 'void'
        WHERE status IN ('pending','approved')
          AND approval_id IN (
              SELECT approval_id FROM personal_action_approvals
              WHERE connection_id = NEW.id AND approval_id IS NOT NULL
                AND state IN ('proposed','pending_approval')
          );
    UPDATE personal_action_approvals
        SET state = 'revoked', outcome_code = 'connection_revoked', payload_json = NULL,
            updated_at = (CAST(strftime('%s','now') AS INTEGER) * 1000)
        WHERE connection_id = NEW.id AND state IN ('proposed','pending_approval');
END;
";

pub(super) fn ensure_schema_columns(conn: &Connection) -> Result<(), DbError> {
    let has_confirm_repeat: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('personal_action_approvals') WHERE name = 'confirm_repeat')",
        [],
        |r| r.get(0),
    )?;
    if !has_confirm_repeat {
        conn.execute(
            "ALTER TABLE personal_action_approvals ADD COLUMN confirm_repeat INTEGER NOT NULL DEFAULT 0 CHECK(confirm_repeat IN (0, 1))",
            [],
        )?;
    }
    for col in ["external_link", "confirmed_start", "confirmed_end"] {
        let present: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('personal_action_approvals') WHERE name = ?1)",
            [col],
            |r| r.get(0),
        )?;
        if !present {
            conn.execute(
                &format!("ALTER TABLE personal_action_approvals ADD COLUMN {col} TEXT"),
                [],
            )?;
        }
    }
    Ok(())
}

fn invalid_input(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for key in keys {
                if let Some(v) = map.get(key) {
                    out.insert(key.clone(), canonicalize_json(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

fn has_control_or_crlf(s: &str) -> bool {
    s.chars().any(char::is_control)
}

fn is_safe_opaque_ref(s: &str, max_len: usize) -> bool {
    !s.is_empty()
        && s.len() <= max_len
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn normalize_text_body(
    raw: &str,
    max_bytes: usize,
    field: &'static str,
) -> Result<String, DbError> {
    if raw.contains('\0') {
        return Err(invalid_input(
            "invalid_action_payload",
            format!("{field} must not contain NUL"),
        ));
    }
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.trim().is_empty() {
        return Err(invalid_input(
            "invalid_action_payload",
            format!("{field} must be non-empty"),
        ));
    }
    if normalized.len() > max_bytes {
        return Err(invalid_input(
            "payload_too_large",
            format!("{field} exceeds maximum allowed size of {max_bytes} bytes"),
        ));
    }
    Ok(normalized)
}

fn is_single_valid_email(addr: &str) -> bool {
    if addr.is_empty()
        || addr.len() > 320
        || has_control_or_crlf(addr)
        || addr.chars().any(|c| {
            c.is_whitespace() || matches!(c, ',' | ';' | '<' | '>' | '"' | '\\' | '(' | ')')
        })
    {
        return false;
    }
    let mut parts = addr.split('@');
    let Some(local) = parts.next() else {
        return false;
    };
    let Some(domain) = parts.next() else {
        return false;
    };
    if parts.next().is_some() || local.is_empty() || domain.is_empty() {
        return false;
    }
    domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

fn normalize_email_list(
    raw: &[String],
    min: usize,
    max: usize,
    field: &'static str,
) -> Result<Vec<String>, DbError> {
    if raw.len() < min || raw.len() > max {
        return Err(invalid_input(
            "invalid_action_payload",
            format!("{field} count out of range"),
        ));
    }
    let mut set = BTreeSet::new();
    for entry in raw {
        let trimmed = entry.trim().to_ascii_lowercase();
        if !is_single_valid_email(&trimmed) {
            return Err(invalid_input(
                "invalid_action_payload",
                format!("{field} contains an invalid recipient"),
            ));
        }
        set.insert(trimmed);
    }
    if set.len() < min {
        return Err(invalid_input(
            "invalid_action_payload",
            format!("{field} must contain at least {min} valid recipient"),
        ));
    }
    Ok(set.into_iter().collect())
}

pub const PERSONAL_APPROVAL_ID_PREFIX: &str = "pa_appr_";

pub fn validate_device_scope(scope: &str) -> Result<String, DbError> {
    let trimmed = scope.trim();
    if trimmed == "local_only" || trimmed == "owner_devices" {
        return Ok(trimmed.to_string());
    }
    if let Some(id) = trimmed.strip_prefix("device:")
        && is_safe_opaque_ref(id, 96)
        && !id.eq_ignore_ascii_case("readonly")
        && !id.starts_with("mobile:readonly")
    {
        return Ok(trimmed.to_string());
    }
    Err(invalid_input(
        "invalid_device_scope",
        "deviceScope must be local_only, owner_devices, or device:<id>",
    ))
}

pub fn device_scope_allows(scope: &str, actor: &PersonalActionActor) -> bool {
    match scope {
        "local_only" => matches!(
            actor.kind,
            PersonalActionActorKind::LocalOwner | PersonalActionActorKind::AttachOwner
        ),
        "owner_devices" => matches!(
            actor.kind,
            PersonalActionActorKind::LocalOwner
                | PersonalActionActorKind::AttachOwner
                | PersonalActionActorKind::MobileStandard
        ),
        other => other
            .strip_prefix("device:")
            .is_some_and(|expected| match actor.kind {
                PersonalActionActorKind::LocalOwner | PersonalActionActorKind::AttachOwner => true,
                PersonalActionActorKind::MobileStandard => {
                    actor.device_id == expected || actor.device_id == format!("mobile:{expected}")
                }
            }),
    }
}

fn reject_unsupported_reply_fields(
    action_kind: PersonalActionKind,
    raw: &mut Value,
) -> Result<(), DbError> {
    let Some(obj) = raw.as_object_mut() else {
        return Ok(());
    };
    for key in ["attachments", "files", "attachmentIds"] {
        if let Some(v) = obj.get(key)
            && !v.is_null()
        {
            return Err(invalid_input(
                "attachments_unsupported",
                "Attachments are not supported for personal replies",
            ));
        }
    }
    match action_kind {
        PersonalActionKind::MailSend => {
            for key in ["replyAll", "reply_all"] {
                if let Some(v) = obj.get(key)
                    && !v.is_null()
                {
                    if v.as_bool() == Some(false) {
                        obj.remove(key);
                    } else {
                        return Err(invalid_input(
                            "reply_all_not_allowed",
                            "Automatic Reply-All is not allowed; specify explicit recipients",
                        ));
                    }
                }
            }
            if let Some(v) = obj.get("bcc")
                && !v.is_null()
                && v.as_array().is_none_or(|a| !a.is_empty())
            {
                return Err(invalid_input(
                    "bcc_not_supported",
                    "BCC recipients are not supported for personal replies",
                ));
            }
        }
        PersonalActionKind::ChannelSend => {
            for key in ["replyBroadcast", "reply_broadcast"] {
                if let Some(v) = obj.get(key)
                    && !v.is_null()
                {
                    if v.as_bool() == Some(false) {
                        obj.remove(key);
                    } else {
                        return Err(invalid_input(
                            "reply_broadcast_forbidden",
                            "Broadcasting thread replies to the full channel is forbidden",
                        ));
                    }
                }
            }
        }
        PersonalActionKind::CalendarCreate => {}
    }
    Ok(())
}

pub fn normalize_action_payload(
    action_kind: PersonalActionKind,
    mut raw: Value,
) -> Result<NormalizedActionPayload, DbError> {
    reject_unsupported_reply_fields(action_kind, &mut raw)?;
    match action_kind {
        PersonalActionKind::MailSend => {
            let parsed: MailSendPayload = serde_json::from_value(raw).map_err(|_| {
                invalid_input(
                    "invalid_action_payload",
                    "mail.send payload contains invalid or unknown fields",
                )
            })?;
            let to = normalize_email_list(&parsed.to, 1, 20, "to")?;
            let cc = normalize_email_list(&parsed.cc, 0, 20, "cc")?;
            let subject = parsed.subject.trim().to_string();
            if subject.is_empty() || has_control_or_crlf(&subject) {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "subject must be non-empty without control characters",
                ));
            }
            if subject.len() > 500 {
                return Err(invalid_input(
                    "payload_too_large",
                    "subject exceeds maximum allowed length of 500 bytes",
                ));
            }
            let body = normalize_text_body(&parsed.body, 32_768, "body")?;
            let reply_to_message_id = parsed
                .reply_to_message_id
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            if let Some(ref id) = reply_to_message_id
                && !is_safe_opaque_ref(id, 128)
            {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "replyToMessageId is invalid",
                ));
            }
            let thread_id = parsed
                .thread_id
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            if let Some(ref id) = thread_id
                && !is_safe_opaque_ref(id, 128)
            {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "threadId is invalid",
                ));
            }
            let normalized = MailSendPayload {
                to: to.clone(),
                cc: cc.clone(),
                subject,
                body,
                reply_to_message_id,
                thread_id,
            };
            let canonical_value = canonicalize_json(&serde_json::to_value(&normalized)?);
            let canonical_json = serde_json::to_string(&canonical_value)?;
            let target_digest =
                sha256_hex(serde_json::to_string(&json!({ "to": to, "cc": cc }))?.as_bytes());
            let target_ref = format!("gmail:rcpt:{}", &target_digest[..16]);
            Ok(NormalizedActionPayload {
                canonical_value,
                canonical_json,
                target_ref,
                reconcile_scope: "me".to_string(),
            })
        }
        PersonalActionKind::ChannelSend => {
            let parsed: ChannelSendPayload = serde_json::from_value(raw).map_err(|_| {
                invalid_input(
                    "invalid_action_payload",
                    "channel.send payload contains invalid or unknown fields",
                )
            })?;
            let workspace_id = parsed
                .workspace_id
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            if let Some(ref ws) = workspace_id
                && !is_safe_opaque_ref(ws, 128)
            {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "workspaceId is invalid",
                ));
            }
            let channel_id = parsed.channel_id.trim().to_string();
            if !is_safe_opaque_ref(&channel_id, 128) {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "channelId is invalid",
                ));
            }
            let thread_ts = parsed
                .thread_ts
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            if let Some(ref ts) = thread_ts
                && !is_safe_opaque_ref(ts, 64)
            {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "threadTs is invalid",
                ));
            }
            let bot_id = parsed
                .bot_id
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            if let Some(ref bid) = bot_id
                && !is_safe_opaque_ref(bid, 128)
            {
                return Err(invalid_input("invalid_action_payload", "botId is invalid"));
            }
            let text = normalize_text_body(&parsed.text, 16_384, "text")?;
            let reconcile_scope = match thread_ts {
                Some(ref ts) => format!("{channel_id}\t{ts}"),
                None => channel_id.clone(),
            };
            let normalized = ChannelSendPayload {
                workspace_id,
                channel_id: channel_id.clone(),
                thread_ts,
                bot_id,
                text,
            };
            let canonical_value = canonicalize_json(&serde_json::to_value(&normalized)?);
            let canonical_json = serde_json::to_string(&canonical_value)?;
            let target_ref = format!("slack:channel:{channel_id}");
            Ok(NormalizedActionPayload {
                canonical_value,
                canonical_json,
                target_ref,
                reconcile_scope,
            })
        }
        PersonalActionKind::CalendarCreate => {
            let parsed: CalendarCreatePayload = serde_json::from_value(raw).map_err(|_| {
                invalid_input(
                    "invalid_action_payload",
                    "calendar.create payload contains invalid or unknown fields",
                )
            })?;
            let calendar_id = parsed.calendar_id.trim().to_string();
            if calendar_id != "primary" && !is_safe_opaque_ref(&calendar_id, 128) {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "calendarId is invalid",
                ));
            }
            let title = parsed.title.trim().to_string();
            if title.is_empty() || title.len() > 300 || has_control_or_crlf(&title) {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "title must be non-empty without control characters",
                ));
            }
            let (start_norm, end_norm) = if parsed.all_day {
                let start_date = chrono::NaiveDate::parse_from_str(parsed.start.trim(), "%Y-%m-%d")
                    .map_err(|_| {
                        invalid_input("invalid_action_payload", "all-day start must be YYYY-MM-DD")
                    })?;
                let end_date = chrono::NaiveDate::parse_from_str(parsed.end.trim(), "%Y-%m-%d")
                    .map_err(|_| {
                        invalid_input("invalid_action_payload", "all-day end must be YYYY-MM-DD")
                    })?;
                if end_date <= start_date || (end_date - start_date).num_days() > 31 {
                    return Err(invalid_input(
                        "invalid_action_payload",
                        "all-day end must be after start and within 31 days",
                    ));
                }
                (
                    start_date.format("%Y-%m-%d").to_string(),
                    end_date.format("%Y-%m-%d").to_string(),
                )
            } else {
                let start_dt = DateTime::parse_from_rfc3339(parsed.start.trim()).map_err(|_| {
                    invalid_input("invalid_action_payload", "start must be valid RFC 3339")
                })?;
                let end_dt = DateTime::parse_from_rfc3339(parsed.end.trim()).map_err(|_| {
                    invalid_input("invalid_action_payload", "end must be valid RFC 3339")
                })?;
                if end_dt <= start_dt || end_dt - start_dt > chrono::Duration::days(31) {
                    return Err(invalid_input(
                        "invalid_action_payload",
                        "end must be after start and within 31 days",
                    ));
                }
                (start_dt.to_rfc3339(), end_dt.to_rfc3339())
            };
            let time_zone = parsed.time_zone.trim().to_string();
            if time_zone.is_empty() || time_zone.len() > 64 || has_control_or_crlf(&time_zone) {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "timeZone is invalid",
                ));
            }
            let attendees = normalize_email_list(&parsed.attendees, 0, 50, "attendees")?;
            let description = match parsed.description {
                Some(raw_desc) if !raw_desc.trim().is_empty() => {
                    Some(normalize_text_body(&raw_desc, 8_192, "description")?)
                }
                _ => None,
            };
            if let Some(mins) = parsed.reminder_minutes
                && mins > 40_320
            {
                return Err(invalid_input(
                    "invalid_action_payload",
                    "reminderMinutes out of range",
                ));
            }
            let normalized = CalendarCreatePayload {
                calendar_id: calendar_id.clone(),
                title,
                start: start_norm,
                end: end_norm,
                time_zone,
                all_day: parsed.all_day,
                allow_conflicts: parsed.allow_conflicts,
                attendees,
                send_invites: parsed.send_invites,
                description,
                reminder_minutes: parsed.reminder_minutes,
            };
            let canonical_value = canonicalize_json(&serde_json::to_value(&normalized)?);
            let canonical_json = serde_json::to_string(&canonical_value)?;
            let target_ref = format!("calendar:{calendar_id}");
            Ok(NormalizedActionPayload {
                canonical_value,
                canonical_json,
                target_ref,
                reconcile_scope: calendar_id,
            })
        }
    }
}

struct BindingHashInput<'a> {
    owner: &'a str,
    device_scope: &'a str,
    bot_id: &'a str,
    conversation_id: &'a str,
    connection_id: &'a str,
    account_id: &'a str,
    action_kind: PersonalActionKind,
    permission_version: i64,
    expires_at: i64,
    effect_id: &'a str,
    payload: &'a Value,
}

fn compute_canonical_payload_sha256(input: &BindingHashInput<'_>) -> Result<String, DbError> {
    let envelope = canonicalize_json(&json!({
        "v": 1,
        "owner": input.owner,
        "deviceScope": input.device_scope,
        "botId": input.bot_id,
        "conversationId": input.conversation_id,
        "connectionId": input.connection_id,
        "accountId": input.account_id,
        "actionKind": input.action_kind.as_str(),
        "permissionVersion": input.permission_version,
        "expiresAt": input.expires_at,
        "effectId": input.effect_id,
        "payload": input.payload,
    }));
    let bytes = serde_json::to_vec(&envelope)?;
    Ok(sha256_hex(&bytes))
}

fn compute_effect_fingerprint(
    owner: &str,
    service_kind: &str,
    account_id: &str,
    action_kind: PersonalActionKind,
    canonical_payload: &Value,
) -> Result<String, DbError> {
    let mut effect_payload = canonicalize_json(canonical_payload);
    if action_kind == PersonalActionKind::CalendarCreate
        && let Some(obj) = effect_payload.as_object_mut()
    {
        obj.remove("allowConflicts");
    }
    let envelope = json!([
        "af.personal_effect.v1",
        owner,
        service_kind,
        account_id,
        action_kind.as_str(),
        effect_payload,
    ]);
    let bytes = serde_json::to_vec(&envelope)?;
    Ok(sha256_hex(&bytes))
}

struct LiveActionPermission {
    connector_id: String,
    is_oauth_source: bool,
    service_kind: String,
    account_id: String,
    permission_version: i64,
    policy_epoch: i64,
    binding_generation: i64,
    estop_epoch: i64,
    binding: String,
    allowlist_json: Option<String>,
    config_json_nonsecret: Option<String>,
}

struct AuditInsert<'a> {
    action_id: &'a str,
    effect_id: &'a str,
    event_kind: &'a str,
    actor: &'a str,
    device_id: &'a str,
    action_kind: &'a str,
    connection_id: &'a str,
    target_ref: &'a str,
    outcome: &'a str,
    outcome_code: &'a str,
    external_ref: Option<&'a str>,
    permission_version: i64,
    now: i64,
}

fn append_audit_on_tx(tx: &Connection, entry: &AuditInsert<'_>) -> Result<(), DbError> {
    let audit_id = format!("pa_aud_{}", new_uuid());
    tx.execute(
        "INSERT INTO personal_action_audit \
         (audit_id, action_id, effect_id, event_kind, actor, device_id, recorded_at, \
          action_kind, connection_id, target_ref, outcome, outcome_code, external_ref, permission_version) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            audit_id,
            entry.action_id,
            entry.effect_id,
            entry.event_kind,
            entry.actor,
            entry.device_id,
            entry.now,
            entry.action_kind,
            entry.connection_id,
            entry.target_ref,
            entry.outcome,
            entry.outcome_code,
            entry.external_ref,
            entry.permission_version,
        ],
    )?;
    append_event_on_conn(
        tx,
        None,
        &format!("personal_action.{}", entry.event_kind),
        &json!({
            "auditId": audit_id,
            "actionId": entry.action_id,
            "effectId": entry.effect_id,
            "actor": entry.actor,
            "deviceId": entry.device_id,
            "recordedAt": entry.now,
            "actionKind": entry.action_kind,
            "connectionId": entry.connection_id,
            "targetRef": entry.target_ref,
            "outcome": entry.outcome,
            "outcomeCode": entry.outcome_code,
            "externalRef": entry.external_ref,
            "permissionVersion": entry.permission_version,
        }),
    )?;
    Ok(())
}

fn check_live_action_permission(
    tx: &Connection,
    owner: &str,
    connection_id: &str,
    bot_id: &str,
    conversation_id: &str,
    action_kind: PersonalActionKind,
) -> Result<LiveActionPermission, DbError> {
    if is_estop_on_conn(tx)? {
        return Err(DbError::Conflict {
            code: "estop_active",
            message: "Global E-Stop is active".into(),
        });
    }
    let binding = owner_binding(tx, owner)?;
    let stop_epoch = estop_epoch_on_conn(tx)?;
    let conn_exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_connections \
         WHERE id = ?1 AND owner = ?2 AND binding = ?3 AND status = 'active')",
        params![connection_id, owner, binding],
        |r| r.get(0),
    )?;
    if !conn_exists {
        return Err(missing());
    }
    let suspended: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id = ?1)",
        params![connection_id],
        |r| r.get(0),
    )?;
    if suspended {
        return Err(DbError::Conflict {
            code: "account_suspended",
            message: "Personal account is suspended; outbound actions are blocked".into(),
        });
    }
    chat::check_conversation(tx, bot_id, conversation_id)?;
    let row = tx
        .query_row(
            "SELECT c.connector, (s.instance IS NOT NULL), COALESCE(e.kind, s.kind), \
                    c.account, c.version, b.policy_epoch, b.binding_generation, \
                    e.allowlist_json, e.config_json_nonsecret \
             FROM personal_connections c \
             JOIN personal_action_permissions p ON p.connection_id = c.id \
             LEFT JOIN external_connectors e ON e.id = c.connector AND e.state = 'connected' \
             LEFT JOIN personal_oauth_sources s ON s.connector = c.connector \
                  AND s.owner = c.owner AND s.binding = c.binding \
             JOIN bots b ON b.bot_id = p.bot AND b.state = 'active' \
                  AND b.policy_epoch = p.policy_epoch \
                  AND b.binding_generation = p.binding_generation \
             WHERE c.id = ?1 AND c.owner = ?2 AND c.binding = ?3 AND c.status = 'active' \
               AND ((e.id IS NOT NULL) <> (s.instance IS NOT NULL)) \
               AND NOT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id = c.id) \
               AND p.bot = ?4 AND p.conversation_id = ?5 AND p.action_kind = ?6",
            params![
                connection_id,
                owner,
                binding,
                bot_id,
                conversation_id,
                action_kind.as_str(),
            ],
            |r| {
                Ok(LiveActionPermission {
                    connector_id: r.get(0)?,
                    is_oauth_source: r.get(1)?,
                    service_kind: r.get(2)?,
                    account_id: r.get(3)?,
                    permission_version: r.get(4)?,
                    policy_epoch: r.get(5)?,
                    binding_generation: r.get(6)?,
                    estop_epoch: stop_epoch,
                    binding: binding.clone(),
                    allowlist_json: r.get(7)?,
                    config_json_nonsecret: r.get(8)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| DbError::Forbidden {
            code: "personal_action_denied",
            message: "Personal action permission is missing or revoked".into(),
        })?;
    if row.service_kind != action_kind.service_kind() {
        return Err(DbError::Forbidden {
            code: "personal_action_denied",
            message: "Connection service does not match actionKind".into(),
        });
    }
    Ok(row)
}

pub(super) fn validate_slack_target_binding(
    account_id: &str,
    allowlist_json: Option<&str>,
    config_json_nonsecret: Option<&str>,
    payload: &ChannelSendPayload,
    require_explicit_workspace_and_bot: bool,
) -> Result<(), DbError> {
    if let Some(ref ws) = payload.workspace_id {
        if ws != account_id {
            return Err(DbError::Conflict {
                code: "workspace_mismatch",
                message: "workspaceId does not match the bound Slack workspace".into(),
            });
        }
    } else if require_explicit_workspace_and_bot {
        return Err(invalid_input(
            "invalid_action_payload",
            "workspaceId is required for Slack reply drafts",
        ));
    }
    let parsed_allowlist = allowlist_json
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|val| {
            val.get("allowlistedChannels")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
        });
    match parsed_allowlist {
        Some(allowed) if !allowed.is_empty() => {
            if !allowed.iter().any(|c| c == &payload.channel_id) {
                return Err(DbError::Forbidden {
                    code: "channel_not_allowlisted",
                    message: "channelId is not in the Slack connector allowlist".into(),
                });
            }
        }
        _ if require_explicit_workspace_and_bot => {
            return Err(DbError::Forbidden {
                code: "channel_not_allowlisted",
                message: "Slack connector must configure allowlistedChannels for personal replies"
                    .into(),
            });
        }
        _ => {}
    }
    let configured_bot_id = config_json_nonsecret
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|val| {
            val.get("slackBotId")
                .or_else(|| val.get("botUserId"))
                .or_else(|| val.get("botId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        });
    if let Some(ref bid) = payload.bot_id {
        match configured_bot_id {
            Some(ref expected) if bid != expected => {
                return Err(DbError::Conflict {
                    code: "slack_bot_mismatch",
                    message: "botId does not match the bound Slack bot".into(),
                });
            }
            None if require_explicit_workspace_and_bot => {
                return Err(DbError::Conflict {
                    code: "slack_bot_mismatch",
                    message: "Slack connector must configure slackBotId for personal replies"
                        .into(),
                });
            }
            _ => {}
        }
    } else if require_explicit_workspace_and_bot {
        return Err(invalid_input(
            "invalid_action_payload",
            "botId is required for Slack reply drafts",
        ));
    }
    Ok(())
}

fn validate_provider_target_binding(
    live: &LiveActionPermission,
    action_kind: PersonalActionKind,
    canonical_payload: &Value,
) -> Result<(), DbError> {
    if action_kind == PersonalActionKind::ChannelSend {
        let parsed: ChannelSendPayload = serde_json::from_value(canonical_payload.clone())
            .map_err(|_| invalid_input("invalid_action_payload", "Invalid channel.send payload"))?;
        let strict = parsed.workspace_id.is_some() || parsed.bot_id.is_some();
        validate_slack_target_binding(
            &live.account_id,
            live.allowlist_json.as_deref(),
            live.config_json_nonsecret.as_deref(),
            &parsed,
            strict,
        )?;
    }
    Ok(())
}

fn check_effect_dedup_on_tx(
    tx: &Connection,
    owner: &str,
    service_kind: &str,
    account_id: &str,
    effect_fingerprint: &str,
    exclude_action_id: Option<&str>,
    confirm_repeat: bool,
) -> Result<(), DbError> {
    let unresolved: Option<String> = tx
        .query_row(
            "SELECT action_id FROM personal_action_approvals \
             WHERE owner = ?1 AND service_kind = ?2 AND account_id = ?3 \
               AND effect_fingerprint = ?4 \
               AND state IN ('claimed', 'outcome_uncertain') \
               AND (?5 IS NULL OR action_id <> ?5) \
             LIMIT 1",
            params![
                owner,
                service_kind,
                account_id,
                effect_fingerprint,
                exclude_action_id
            ],
            |r| r.get(0),
        )
        .optional()?;
    if unresolved.is_some() {
        return Err(DbError::Conflict {
            code: "effect_reconcile_required",
            message:
                "An unresolved or uncertain attempt exists for this effect; reconcile before retrying"
                    .into(),
        });
    }
    if !confirm_repeat {
        let succeeded: Option<Option<String>> = tx
            .query_row(
                "SELECT external_ref FROM personal_action_approvals \
                 WHERE owner = ?1 AND service_kind = ?2 AND account_id = ?3 \
                   AND effect_fingerprint = ?4 AND state = 'succeeded' \
                   AND (?5 IS NULL OR action_id <> ?5) \
                 ORDER BY completed_at DESC LIMIT 1",
                params![
                    owner,
                    service_kind,
                    account_id,
                    effect_fingerprint,
                    exclude_action_id
                ],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(ext_ref) = succeeded {
            let suffix = ext_ref
                .as_deref()
                .map(|r| format!(" (externalRef={r})"))
                .unwrap_or_default();
            return Err(DbError::Conflict {
                code: "effect_already_succeeded",
                message: format!(
                    "This exact external effect has already succeeded{suffix}; set confirmRepeat=true to propose an intentional repeat"
                ),
            });
        }
    }
    Ok(())
}

struct StoredActionRow {
    action_id: String,
    approval_id: Option<String>,
    owner: String,
    device_scope: String,
    bot_id: String,
    conversation_id: String,
    connection_id: String,
    connector_id: String,
    service_kind: String,
    account_id: String,
    action_kind: String,
    state: String,
    canonical_payload_sha256: String,
    effect_fingerprint: String,
    effect_id: String,
    permission_version: i64,
    policy_epoch: i64,
    binding_generation: i64,
    estop_epoch: i64,
    expires_at: i64,
    confirm_repeat: bool,
    target_ref: String,
    reconcile_scope: String,
    payload_json: Option<String>,
    approved_at: Option<i64>,
    approved_by: Option<String>,
    approved_device: Option<String>,
    lease_id: Option<String>,
    lease_boot_id: Option<String>,
    claimed_at: Option<i64>,
    dispatch_attempted_at: Option<i64>,
    completed_at: Option<i64>,
    outcome_code: Option<String>,
    external_ref: Option<String>,
    external_link: Option<String>,
    confirmed_start: Option<String>,
    confirmed_end: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl StoredActionRow {
    fn to_summary(&self, include_preview: bool) -> PersonalActionSummary {
        let preview =
            if include_preview && matches!(self.state.as_str(), "proposed" | "pending_approval") {
                self.payload_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
            } else {
                None
            };
        PersonalActionSummary {
            action_id: self.action_id.clone(),
            approval_id: self.approval_id.clone(),
            owner: self.owner.clone(),
            device_scope: self.device_scope.clone(),
            bot_id: self.bot_id.clone(),
            conversation_id: self.conversation_id.clone(),
            connection_id: self.connection_id.clone(),
            connector_id: self.connector_id.clone(),
            service_kind: self.service_kind.clone(),
            account_id: self.account_id.clone(),
            action_kind: self.action_kind.clone(),
            state: self.state.clone(),
            canonical_payload_sha256: self.canonical_payload_sha256.clone(),
            effect_fingerprint: self.effect_fingerprint.clone(),
            effect_id: self.effect_id.clone(),
            permission_version: self.permission_version,
            policy_epoch: self.policy_epoch,
            expires_at: self.expires_at,
            confirm_repeat: self.confirm_repeat,
            target_ref: self.target_ref.clone(),
            preview,
            approved_at: self.approved_at,
            approved_by: self.approved_by.clone(),
            approved_device: self.approved_device.clone(),
            claimed_at: self.claimed_at,
            dispatch_attempted_at: self.dispatch_attempted_at,
            completed_at: self.completed_at,
            outcome_code: self.outcome_code.clone(),
            external_ref: self.external_ref.clone(),
            external_link: self.external_link.clone(),
            confirmed_start: self.confirmed_start.clone(),
            confirmed_end: self.confirmed_end.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

fn load_action_row(
    tx: &Connection,
    owner: &str,
    action_id: &str,
) -> Result<StoredActionRow, DbError> {
    let binding = owner_binding(tx, owner)?;
    tx.query_row(
        "SELECT action_id, approval_id, owner, device_scope, bot_id, conversation_id, \
                connection_id, connector_id, service_kind, account_id, action_kind, state, \
                canonical_payload_sha256, effect_fingerprint, effect_id, permission_version, \
                policy_epoch, binding_generation, estop_epoch, expires_at, confirm_repeat, \
                target_ref, reconcile_scope, payload_json, approved_at, approved_by, \
                approved_device, lease_id, lease_boot_id, claimed_at, dispatch_attempted_at, \
                completed_at, outcome_code, external_ref, external_link, \
                confirmed_start, confirmed_end, created_at, updated_at \
         FROM personal_action_approvals \
         WHERE action_id = ?1 AND owner = ?2 AND binding = ?3",
        params![action_id, owner, binding],
        |r| {
            Ok(StoredActionRow {
                action_id: r.get(0)?,
                approval_id: r.get(1)?,
                owner: r.get(2)?,
                device_scope: r.get(3)?,
                bot_id: r.get(4)?,
                conversation_id: r.get(5)?,
                connection_id: r.get(6)?,
                connector_id: r.get(7)?,
                service_kind: r.get(8)?,
                account_id: r.get(9)?,
                action_kind: r.get(10)?,
                state: r.get(11)?,
                canonical_payload_sha256: r.get(12)?,
                effect_fingerprint: r.get(13)?,
                effect_id: r.get(14)?,
                permission_version: r.get(15)?,
                policy_epoch: r.get(16)?,
                binding_generation: r.get(17)?,
                estop_epoch: r.get(18)?,
                expires_at: r.get(19)?,
                confirm_repeat: r.get::<_, i64>(20)? != 0,
                target_ref: r.get(21)?,
                reconcile_scope: r.get(22)?,
                payload_json: r.get(23)?,
                approved_at: r.get(24)?,
                approved_by: r.get(25)?,
                approved_device: r.get(26)?,
                lease_id: r.get(27)?,
                lease_boot_id: r.get(28)?,
                claimed_at: r.get(29)?,
                dispatch_attempted_at: r.get(30)?,
                completed_at: r.get(31)?,
                outcome_code: r.get(32)?,
                external_ref: r.get(33)?,
                external_link: r.get(34)?,
                confirmed_start: r.get(35)?,
                confirmed_end: r.get(36)?,
                created_at: r.get(37)?,
                updated_at: r.get(38)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "personal_action_not_found",
        message: "Personal action not found".into(),
    })
}

pub(crate) fn recover_personal_actions_on_boot_on_tx(
    tx: &Connection,
    boot: &str,
) -> Result<usize, DbError> {
    recover_stale_claimed_actions_on_tx(tx, boot, |_| false)
}

pub(crate) fn recover_stale_claimed_actions_on_tx(
    tx: &Connection,
    boot: &str,
    is_lease_active: impl Fn(&str) -> bool,
) -> Result<usize, DbError> {
    struct StaleClaimRow {
        action_id: String,
        effect_id: String,
        action_kind: String,
        connection_id: String,
        target_ref: String,
        permission_version: i64,
        lease_id: Option<String>,
        lease_boot_id: Option<String>,
        dispatch_attempted_at: Option<i64>,
    }
    let now = now_millis();
    let mut stmt = tx.prepare(
        "SELECT action_id, effect_id, action_kind, connection_id, target_ref, \
                permission_version, lease_id, lease_boot_id, dispatch_attempted_at \
         FROM personal_action_approvals \
         WHERE state = 'claimed'",
    )?;
    let claimed_rows: Vec<StaleClaimRow> = stmt
        .query_map([], |r| {
            Ok(StaleClaimRow {
                action_id: r.get(0)?,
                effect_id: r.get(1)?,
                action_kind: r.get(2)?,
                connection_id: r.get(3)?,
                target_ref: r.get(4)?,
                permission_version: r.get(5)?,
                lease_id: r.get(6)?,
                lease_boot_id: r.get(7)?,
                dispatch_attempted_at: r.get(8)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut recovered = 0usize;
    for row in claimed_rows {
        let same_boot = row.lease_boot_id.as_deref() == Some(boot);
        if same_boot && row.lease_id.as_deref().is_some_and(&is_lease_active) {
            continue;
        }
        recovered += 1;
        let (actor_label, code_after, code_before) = if same_boot {
            (
                "system:lease_recovery",
                "claim_abandoned_after_dispatch",
                "claim_abandoned_before_dispatch",
            )
        } else {
            (
                "system:boot_recovery",
                "server_restarted_after_dispatch",
                "server_restarted_before_dispatch",
            )
        };
        if row.dispatch_attempted_at.is_some() {
            tx.execute(
                "UPDATE personal_action_approvals \
                 SET state = 'outcome_uncertain', outcome_code = ?2, \
                     payload_json = NULL, updated_at = ?3 \
                 WHERE action_id = ?1 AND state = 'claimed'",
                params![row.action_id, code_after, now],
            )?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &row.action_id,
                    effect_id: &row.effect_id,
                    event_kind: "outcome_uncertain",
                    actor: actor_label,
                    device_id: actor_label,
                    action_kind: &row.action_kind,
                    connection_id: &row.connection_id,
                    target_ref: &row.target_ref,
                    outcome: "outcome_uncertain",
                    outcome_code: code_after,
                    external_ref: None,
                    permission_version: row.permission_version,
                    now,
                },
            )?;
        } else {
            tx.execute(
                "UPDATE personal_action_approvals \
                 SET state = 'failed_confirmed', outcome_code = ?2, \
                     payload_json = NULL, completed_at = ?3, updated_at = ?3 \
                 WHERE action_id = ?1 AND state = 'claimed'",
                params![row.action_id, code_before, now],
            )?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &row.action_id,
                    effect_id: &row.effect_id,
                    event_kind: "failed_confirmed",
                    actor: actor_label,
                    device_id: actor_label,
                    action_kind: &row.action_kind,
                    connection_id: &row.connection_id,
                    target_ref: &row.target_ref,
                    outcome: "failed_confirmed",
                    outcome_code: code_before,
                    external_ref: None,
                    permission_version: row.permission_version,
                    now,
                },
            )?;
        }
    }
    Ok(recovered)
}

pub(crate) fn revoke_pending_personal_actions_on_estop_on_tx(
    tx: &Connection,
    now: i64,
) -> Result<(), DbError> {
    if !crate::write_sessions::table_exists_on_conn(tx, "personal_action_approvals")? {
        return Ok(());
    }
    struct RevokeRow {
        action_id: String,
        effect_id: String,
        action_kind: String,
        connection_id: String,
        target_ref: String,
        permission_version: i64,
    }
    let mut stmt = tx.prepare(
        "SELECT action_id, effect_id, action_kind, connection_id, target_ref, permission_version \
         FROM personal_action_approvals \
         WHERE state IN ('proposed', 'pending_approval')",
    )?;
    let rows: Vec<RevokeRow> = stmt
        .query_map([], |r| {
            Ok(RevokeRow {
                action_id: r.get(0)?,
                effect_id: r.get(1)?,
                action_kind: r.get(2)?,
                connection_id: r.get(3)?,
                target_ref: r.get(4)?,
                permission_version: r.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    for row in rows {
        tx.execute(
            "UPDATE personal_action_approvals \
             SET state = 'revoked', outcome_code = 'estop_active', \
                 payload_json = NULL, updated_at = ?2 \
             WHERE action_id = ?1 AND state IN ('proposed', 'pending_approval')",
            params![row.action_id, now],
        )?;
        super::reply_drafts::sync_draft_with_action_on_tx(tx, &row.action_id, "revoked", now)?;
        append_audit_on_tx(
            tx,
            &AuditInsert {
                action_id: &row.action_id,
                effect_id: &row.effect_id,
                event_kind: "revoked",
                actor: "system:estop",
                device_id: "system:estop",
                action_kind: &row.action_kind,
                connection_id: &row.connection_id,
                target_ref: &row.target_ref,
                outcome: "revoked",
                outcome_code: "estop_active",
                external_ref: None,
                permission_version: row.permission_version,
                now,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn revoke_pending_personal_actions_for_connection_on_tx(
    tx: &Connection,
    connection_id: &str,
    owner: &str,
    now: i64,
) -> Result<(), DbError> {
    struct RevokeRow {
        action_id: String,
        approval_id: Option<String>,
        effect_id: String,
        action_kind: String,
        target_ref: String,
        permission_version: i64,
    }
    let mut stmt = tx.prepare(
        "SELECT action_id, approval_id, effect_id, action_kind, target_ref, permission_version \
         FROM personal_action_approvals \
         WHERE connection_id = ?1 AND state IN ('proposed', 'pending_approval')",
    )?;
    let rows: Vec<RevokeRow> = stmt
        .query_map([connection_id], |r| {
            Ok(RevokeRow {
                action_id: r.get(0)?,
                approval_id: r.get(1)?,
                effect_id: r.get(2)?,
                action_kind: r.get(3)?,
                target_ref: r.get(4)?,
                permission_version: r.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    for row in rows {
        if let Some(ref aid) = row.approval_id {
            tx.execute(
                "UPDATE bot_approvals SET status = 'void' \
                 WHERE approval_id = ?1 AND status IN ('pending', 'approved')",
                [aid],
            )?;
        }
        tx.execute(
            "UPDATE personal_action_approvals \
             SET state = 'revoked', outcome_code = 'connection_revoked', \
                 payload_json = NULL, updated_at = ?2 \
             WHERE action_id = ?1 AND state IN ('proposed', 'pending_approval')",
            params![row.action_id, now],
        )?;
        super::reply_drafts::sync_draft_with_action_on_tx(tx, &row.action_id, "revoked", now)?;
        append_audit_on_tx(
            tx,
            &AuditInsert {
                action_id: &row.action_id,
                effect_id: &row.effect_id,
                event_kind: "revoked",
                actor: owner,
                device_id: "desktop_owner:local-human",
                action_kind: &row.action_kind,
                connection_id,
                target_ref: &row.target_ref,
                outcome: "revoked",
                outcome_code: "connection_revoked",
                external_ref: None,
                permission_version: row.permission_version,
                now,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn reject_personal_action_for_approval_on_tx(
    tx: &Connection,
    approval_id: &str,
    actor: &str,
    now: i64,
) -> Result<(), DbError> {
    if !crate::write_sessions::table_exists_on_conn(tx, "personal_action_approvals")? {
        return Ok(());
    }
    let row: Option<(String, String, String, String, String, i64)> = tx
        .query_row(
            "SELECT action_id, effect_id, action_kind, connection_id, target_ref, permission_version \
             FROM personal_action_approvals \
             WHERE approval_id = ?1 AND state IN ('proposed', 'pending_approval')",
            [approval_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    let Some((action_id, effect_id, action_kind, connection_id, target_ref, permission_version)) =
        row
    else {
        return Ok(());
    };
    tx.execute(
        "UPDATE personal_action_approvals \
         SET state = 'rejected', outcome_code = 'operator_denied', \
             payload_json = NULL, completed_at = ?2, updated_at = ?2 \
         WHERE action_id = ?1 AND state IN ('proposed', 'pending_approval')",
        params![action_id, now],
    )?;
    super::reply_drafts::sync_draft_with_action_on_tx(tx, &action_id, "rejected", now)?;
    append_audit_on_tx(
        tx,
        &AuditInsert {
            action_id: &action_id,
            effect_id: &effect_id,
            event_kind: "rejected",
            actor,
            device_id: actor,
            action_kind: &action_kind,
            connection_id: &connection_id,
            target_ref: &target_ref,
            outcome: "rejected",
            outcome_code: "operator_denied",
            external_ref: None,
            permission_version,
            now,
        },
    )?;
    Ok(())
}

fn consume_single_use_approval_on_tx(
    tx: &Connection,
    rec: &StoredActionRow,
    approval_id: &str,
    lease_id: &str,
    boot_id: &str,
    now: i64,
) -> Result<(), DbError> {
    if rec.state != "pending_approval" || rec.lease_id.is_some() {
        return Err(DbError::Conflict {
            code: "approval_already_consumed",
            message: "Personal action approval has already been consumed".into(),
        });
    }
    let updated_bot = tx.execute(
        "UPDATE bot_approvals \
         SET status = 'consumed', consumed_at = ?2 \
         WHERE approval_id = ?1 AND status = 'approved' \
           AND payload_sha256 = ?3 AND expires_at >= ?2",
        params![approval_id, now, rec.canonical_payload_sha256],
    )?;
    if updated_bot != 1 {
        return Err(DbError::Conflict {
            code: "approval_already_consumed",
            message: "Personal action approval was already consumed or invalidated".into(),
        });
    }
    let updated_action = tx.execute(
        "UPDATE personal_action_approvals \
         SET state = 'claimed', lease_id = ?2, lease_boot_id = ?3, claimed_at = ?4, updated_at = ?4 \
         WHERE action_id = ?1 AND state = 'pending_approval' \
           AND approved_at IS NOT NULL AND lease_id IS NULL",
        params![rec.action_id, lease_id, boot_id, now],
    )?;
    if updated_action != 1 {
        return Err(DbError::Conflict {
            code: "action_already_claimed",
            message: "Personal action execution lease was already claimed".into(),
        });
    }
    Ok(())
}

impl DeskDb {
    pub fn set_personal_action_permission(
        &self,
        connection_id: &str,
        owner: &str,
        bot_id: &str,
        conversation_id: &str,
        action_kind: PersonalActionKind,
        allow: bool,
    ) -> Result<(), DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Global E-Stop is active".into(),
                });
            }
            let binding = owner_binding(tx, owner)?;
            let conn_row: Option<(String, bool)> = tx
                .query_row(
                    "SELECT COALESCE(e.kind, s.kind), \
                            EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id = c.id) \
                     FROM personal_connections c \
                     LEFT JOIN external_connectors e ON e.id = c.connector AND e.state = 'connected' \
                     LEFT JOIN personal_oauth_sources s ON s.connector = c.connector \
                          AND s.owner = c.owner AND s.binding = c.binding \
                     WHERE c.id = ?1 AND c.owner = ?2 AND c.binding = ?3 AND c.status = 'active' \
                       AND ((e.id IS NOT NULL) <> (s.instance IS NOT NULL))",
                    params![connection_id, owner, binding],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((service_kind, suspended)) = conn_row else {
                return Err(missing());
            };
            if allow && (suspended || service_kind != action_kind.service_kind()) {
                return Err(denied());
            }
            if allow {
                chat::check_conversation(tx, bot_id, conversation_id)?;
            }
            if tx.execute(
                "UPDATE personal_connections SET version = version + 1 \
                 WHERE id = ?1 AND owner = ?2 AND binding = ?3 AND status = 'active'",
                params![connection_id, owner, binding],
            )? != 1
            {
                return Err(missing());
            }
            tx.execute(
                "DELETE FROM personal_action_permissions \
                 WHERE connection_id = ?1 AND bot = ?2 AND conversation_id = ?3 AND action_kind = ?4",
                params![connection_id, bot_id, conversation_id, action_kind.as_str()],
            )?;
            if allow {
                let inserted = tx.execute(
                    "INSERT INTO personal_action_permissions \
                     (connection_id, bot, conversation_id, action_kind, policy_epoch, binding_generation) \
                     SELECT ?1, ?2, ?3, ?4, policy_epoch, binding_generation \
                     FROM bots WHERE bot_id = ?2 AND state = 'active'",
                    params![connection_id, bot_id, conversation_id, action_kind.as_str()],
                )?;
                if inserted != 1 {
                    return Err(denied());
                }
            } else {
                let mut stmt = tx.prepare(
                    "SELECT action_id, approval_id, effect_id, target_ref, permission_version \
                     FROM personal_action_approvals \
                     WHERE connection_id = ?1 AND bot_id = ?2 AND conversation_id = ?3 \
                       AND action_kind = ?4 AND state IN ('proposed', 'pending_approval')",
                )?;
                let revoked_rows: Vec<(String, Option<String>, String, String, i64)> = stmt
                    .query_map(
                        params![connection_id, bot_id, conversation_id, action_kind.as_str()],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )?
                    .collect::<Result<_, _>>()?;
                for (aid, appr_id, eff_id, target_ref, perm_ver) in revoked_rows {
                    if let Some(ref bid) = appr_id {
                        tx.execute(
                            "UPDATE bot_approvals SET status = 'void' \
                             WHERE approval_id = ?1 AND status IN ('pending', 'approved')",
                            [bid],
                        )?;
                    }
                    tx.execute(
                        "UPDATE personal_action_approvals \
                         SET state = 'revoked', outcome_code = 'permission_revoked', \
                             payload_json = NULL, updated_at = ?2 \
                         WHERE action_id = ?1 AND state IN ('proposed', 'pending_approval')",
                        params![aid, now],
                    )?;
                    append_audit_on_tx(
                        tx,
                        &AuditInsert {
                            action_id: &aid,
                            effect_id: &eff_id,
                            event_kind: "revoked",
                            actor: owner,
                            device_id: "desktop_owner:local-human",
                            action_kind: action_kind.as_str(),
                            connection_id,
                            target_ref: &target_ref,
                            outcome: "revoked",
                            outcome_code: "permission_revoked",
                            external_ref: None,
                            permission_version: perm_ver,
                            now,
                        },
                    )?;
                }
            }
            Ok(())
        })
    }

    pub fn personal_action_available(&self, server: &WorkflowServer) -> Result<bool, DbError> {
        self.with_conn(|tx| {
            current(tx, &server.0)?;
            let unresolved: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_action_approvals a \
                 JOIN personal_assist_install_owner o \
                   ON o.singleton = 1 AND o.account_id = a.owner AND o.binding_id = a.binding \
                 WHERE a.state IN ('claimed', 'outcome_uncertain'))",
                [],
                |r| r.get(0),
            )?;
            if unresolved {
                return Ok(true);
            }
            let mut query = tx.prepare(
                "SELECT p.bot, p.conversation_id \
                 FROM personal_action_permissions p \
                 JOIN bots b ON b.bot_id = p.bot AND b.state IN ('active', 'estopped') \
                      AND b.policy_epoch = p.policy_epoch \
                      AND b.binding_generation = p.binding_generation \
                 JOIN personal_connections c ON c.id = p.connection_id AND c.status = 'active' \
                 JOIN personal_assist_install_owner o \
                   ON o.singleton = 1 AND o.account_id = c.owner AND o.binding_id = c.binding \
                 LEFT JOIN external_connectors e ON e.id = c.connector AND e.state = 'connected' \
                 LEFT JOIN personal_oauth_sources s ON s.connector = c.connector \
                      AND s.owner = c.owner AND s.binding = c.binding \
                 WHERE ((e.id IS NOT NULL) <> (s.instance IS NOT NULL)) \
                   AND NOT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id = c.id)",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let bot: String = row.get(0)?;
                let conv: String = row.get(1)?;
                if chat::check_conversation(tx, &bot, &conv).is_ok() {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn propose_personal_action(
        &self,
        input: ProposePersonalActionInput,
    ) -> Result<PersonalActionSummary, DbError> {
        let device_scope = validate_device_scope(&input.device_scope)?;
        let normalized = normalize_action_payload(input.action_kind, input.raw_payload)?;
        let ttl = input
            .ttl_ms
            .unwrap_or(DEFAULT_ACTION_TTL_MS)
            .clamp(MIN_ACTION_TTL_MS, MAX_ACTION_TTL_MS);
        let now = now_millis();
        let expires_at = now + ttl;
        let action_id = format!("pa_act_{}", new_uuid());
        let effect_id = format!("pa_eff_{}", new_uuid());

        self.with_write_tx(|tx| {
            let live = check_live_action_permission(
                tx,
                &input.owner,
                &input.connection_id,
                &input.bot_id,
                &input.conversation_id,
                input.action_kind,
            )?;
            validate_provider_target_binding(
                &live,
                input.action_kind,
                &normalized.canonical_value,
            )?;
            let effect_fingerprint = compute_effect_fingerprint(
                &input.owner,
                &live.service_kind,
                &live.account_id,
                input.action_kind,
                &normalized.canonical_value,
            )?;
            check_effect_dedup_on_tx(
                tx,
                &input.owner,
                &live.service_kind,
                &live.account_id,
                &effect_fingerprint,
                None,
                input.confirm_repeat,
            )?;
            let canonical_payload_sha256 = compute_canonical_payload_sha256(&BindingHashInput {
                owner: &input.owner,
                device_scope: &device_scope,
                bot_id: &input.bot_id,
                conversation_id: &input.conversation_id,
                connection_id: &input.connection_id,
                account_id: &live.account_id,
                action_kind: input.action_kind,
                permission_version: live.permission_version,
                expires_at,
                effect_id: &effect_id,
                payload: &normalized.canonical_value,
            })?;

            tx.execute(
                "INSERT INTO personal_action_approvals \
                 (action_id, approval_id, owner, binding, device_scope, bot_id, conversation_id, \
                  connection_id, connector_id, service_kind, account_id, action_kind, state, \
                  canonical_payload_sha256, effect_fingerprint, effect_id, permission_version, \
                  policy_epoch, binding_generation, estop_epoch, expires_at, confirm_repeat, \
                  target_ref, reconcile_scope, payload_json, created_at, updated_at) \
                 VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'proposed', \
                         ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?24)",
                params![
                    action_id,
                    input.owner,
                    live.binding,
                    device_scope,
                    input.bot_id,
                    input.conversation_id,
                    input.connection_id,
                    live.connector_id,
                    live.service_kind,
                    live.account_id,
                    input.action_kind.as_str(),
                    canonical_payload_sha256,
                    effect_fingerprint,
                    effect_id,
                    live.permission_version,
                    live.policy_epoch,
                    live.binding_generation,
                    live.estop_epoch,
                    expires_at,
                    i64::from(input.confirm_repeat),
                    normalized.target_ref,
                    normalized.reconcile_scope,
                    normalized.canonical_json,
                    now,
                ],
            )?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &action_id,
                    effect_id: &effect_id,
                    event_kind: "proposed",
                    actor: &input.actor.actor,
                    device_id: &input.actor.device_id,
                    action_kind: input.action_kind.as_str(),
                    connection_id: &input.connection_id,
                    target_ref: &normalized.target_ref,
                    outcome: "proposed",
                    outcome_code: "ok",
                    external_ref: None,
                    permission_version: live.permission_version,
                    now,
                },
            )?;
            let row = load_action_row(tx, &input.owner, &action_id)?;
            Ok(row.to_summary(true))
        })
    }

    pub fn edit_personal_action(
        &self,
        input: EditPersonalActionInput,
    ) -> Result<PersonalActionSummary, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let rec = load_action_row(tx, &input.owner, &input.action_id)?;
            if !matches!(rec.state.as_str(), "proposed" | "pending_approval") {
                return Err(DbError::Conflict {
                    code: "action_not_editable",
                    message: "Only proposed or pending actions can be edited".into(),
                });
            }
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            let device_scope = match input.device_scope {
                Some(ref raw_scope) => validate_device_scope(raw_scope)?,
                None => rec.device_scope.clone(),
            };
            let next_connection_id = input
                .connection_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&rec.connection_id)
                .to_string();
            let account_switched = next_connection_id != rec.connection_id;
            let normalized = normalize_action_payload(action_kind, input.raw_payload)?;
            let live = check_live_action_permission(
                tx,
                &input.owner,
                &next_connection_id,
                &rec.bot_id,
                &rec.conversation_id,
                action_kind,
            )?;
            validate_provider_target_binding(&live, action_kind, &normalized.canonical_value)?;
            let effect_fingerprint = compute_effect_fingerprint(
                &input.owner,
                &live.service_kind,
                &live.account_id,
                action_kind,
                &normalized.canonical_value,
            )?;
            let next_confirm_repeat = input.confirm_repeat.unwrap_or(rec.confirm_repeat);
            check_effect_dedup_on_tx(
                tx,
                &input.owner,
                &live.service_kind,
                &live.account_id,
                &effect_fingerprint,
                Some(&rec.action_id),
                next_confirm_repeat,
            )?;
            let ttl = input
                .ttl_ms
                .unwrap_or(DEFAULT_ACTION_TTL_MS)
                .clamp(MIN_ACTION_TTL_MS, MAX_ACTION_TTL_MS);
            let expires_at = now + ttl;
            let new_effect_id = format!("pa_eff_{}", new_uuid());
            let canonical_payload_sha256 = compute_canonical_payload_sha256(&BindingHashInput {
                owner: &input.owner,
                device_scope: &device_scope,
                bot_id: &rec.bot_id,
                conversation_id: &rec.conversation_id,
                connection_id: &next_connection_id,
                account_id: &live.account_id,
                action_kind,
                permission_version: live.permission_version,
                expires_at,
                effect_id: &new_effect_id,
                payload: &normalized.canonical_value,
            })?;

            if let Some(ref old_appr_id) = rec.approval_id {
                tx.execute(
                    "UPDATE bot_approvals SET status = 'void' \
                     WHERE approval_id = ?1 AND status IN ('pending', 'approved')",
                    [old_appr_id],
                )?;
            }
            tx.execute(
                "UPDATE personal_action_approvals \
                 SET state = 'proposed', approval_id = NULL, device_scope = ?2, \
                     connection_id = ?3, connector_id = ?4, account_id = ?5, \
                     canonical_payload_sha256 = ?6, effect_fingerprint = ?7, effect_id = ?8, \
                     permission_version = ?9, policy_epoch = ?10, binding_generation = ?11, \
                     estop_epoch = ?12, expires_at = ?13, confirm_repeat = ?14, target_ref = ?15, \
                     reconcile_scope = ?16, payload_json = ?17, approved_at = NULL, \
                     approved_by = NULL, approved_device = NULL, updated_at = ?18 \
                 WHERE action_id = ?1 AND state IN ('proposed', 'pending_approval')",
                params![
                    rec.action_id,
                    device_scope,
                    next_connection_id,
                    live.connector_id,
                    live.account_id,
                    canonical_payload_sha256,
                    effect_fingerprint,
                    new_effect_id,
                    live.permission_version,
                    live.policy_epoch,
                    live.binding_generation,
                    live.estop_epoch,
                    expires_at,
                    i64::from(next_confirm_repeat),
                    normalized.target_ref,
                    normalized.reconcile_scope,
                    normalized.canonical_json,
                    now,
                ],
            )?;
            let outcome_code = if account_switched {
                "approval_invalidated_by_account_switch"
            } else {
                "approval_invalidated_by_edit"
            };
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &new_effect_id,
                    event_kind: "edited",
                    actor: &input.actor.actor,
                    device_id: &input.actor.device_id,
                    action_kind: action_kind.as_str(),
                    connection_id: &next_connection_id,
                    target_ref: &normalized.target_ref,
                    outcome: "proposed",
                    outcome_code,
                    external_ref: None,
                    permission_version: live.permission_version,
                    now,
                },
            )?;
            let updated = load_action_row(tx, &input.owner, &rec.action_id)?;
            Ok(updated.to_summary(true))
        })
    }

    pub fn personal_approval_device_scope(
        &self,
        approval_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT device_scope FROM personal_action_approvals WHERE approval_id = ?1",
                [approval_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn request_personal_action_approval(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        action_id: &str,
    ) -> Result<PersonalActionSummary, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let rec = load_action_row(tx, owner, action_id)?;
            if rec.state != "proposed" {
                return Err(DbError::Conflict {
                    code: "action_not_proposed",
                    message: "Only proposed actions can enter pending_approval".into(),
                });
            }
            if now >= rec.expires_at {
                tx.execute(
                    "UPDATE personal_action_approvals \
                     SET state = 'expired', outcome_code = 'approval_expired', \
                         payload_json = NULL, updated_at = ?2 \
                     WHERE action_id = ?1 AND state = 'proposed'",
                    params![rec.action_id, now],
                )?;
                super::reply_drafts::sync_draft_with_action_on_tx(
                    tx,
                    &rec.action_id,
                    "expired",
                    now,
                )?;
                append_audit_on_tx(
                    tx,
                    &AuditInsert {
                        action_id: &rec.action_id,
                        effect_id: &rec.effect_id,
                        event_kind: "expired",
                        actor: &actor.actor,
                        device_id: &actor.device_id,
                        action_kind: &rec.action_kind,
                        connection_id: &rec.connection_id,
                        target_ref: &rec.target_ref,
                        outcome: "expired",
                        outcome_code: "approval_expired",
                        external_ref: None,
                        permission_version: rec.permission_version,
                        now,
                    },
                )?;
                return Ok(Err(DbError::Conflict {
                    code: "approval_expired",
                    message: "Action proposal has expired".into(),
                }));
            }
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            let live = check_live_action_permission(
                tx,
                owner,
                &rec.connection_id,
                &rec.bot_id,
                &rec.conversation_id,
                action_kind,
            )?;
            if live.permission_version != rec.permission_version
                || live.policy_epoch != rec.policy_epoch
                || live.binding_generation != rec.binding_generation
                || live.estop_epoch != rec.estop_epoch
                || live.account_id != rec.account_id
            {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "Permission or connection changed since proposal".into(),
                });
            }
            check_effect_dedup_on_tx(
                tx,
                owner,
                &live.service_kind,
                &live.account_id,
                &rec.effect_fingerprint,
                Some(&rec.action_id),
                rec.confirm_repeat,
            )?;
            let approval_id = format!("{PERSONAL_APPROVAL_ID_PREFIX}{}", new_uuid());
            tx.execute(
                "INSERT INTO bot_approvals \
                 (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, \
                  payload_sha256, policy_epoch, status, created_at, expires_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?6, ?7, 'pending', ?8, ?9)",
                params![
                    approval_id,
                    rec.bot_id,
                    rec.conversation_id,
                    rec.action_id,
                    action_kind.bot_action_class(),
                    rec.canonical_payload_sha256,
                    live.policy_epoch.max(1),
                    now,
                    rec.expires_at,
                ],
            )?;
            let changed = tx.execute(
                "UPDATE personal_action_approvals \
                 SET state = 'pending_approval', approval_id = ?2, updated_at = ?3 \
                 WHERE action_id = ?1 AND state = 'proposed'",
                params![rec.action_id, approval_id, now],
            )?;
            if changed != 1 {
                return Err(DbError::Conflict {
                    code: "action_not_proposed",
                    message: "Action is no longer in proposed state".into(),
                });
            }
            append_event_on_conn(
                tx,
                None,
                "bot.approval.created",
                &json!({
                    "approvalId": approval_id,
                    "botId": rec.bot_id,
                    "runId": rec.conversation_id,
                    "actionId": rec.action_id,
                }),
            )?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &rec.effect_id,
                    event_kind: "approval_requested",
                    actor: &actor.actor,
                    device_id: &actor.device_id,
                    action_kind: &rec.action_kind,
                    connection_id: &rec.connection_id,
                    target_ref: &rec.target_ref,
                    outcome: "pending_approval",
                    outcome_code: "ok",
                    external_ref: None,
                    permission_version: rec.permission_version,
                    now,
                },
            )?;
            let updated = load_action_row(tx, owner, action_id)?;
            Ok(Ok(updated.to_summary(true)))
        })?
    }

    pub fn approve_personal_action(
        &self,
        input: DecidePersonalActionInput,
    ) -> Result<PersonalActionSummary, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let rec = load_action_row(tx, &input.owner, &input.action_id)?;
            if !device_scope_allows(&rec.device_scope, &input.actor) {
                return Err(DbError::Forbidden {
                    code: "device_scope_denied",
                    message: "Device is not allowed to approve this personal action".into(),
                });
            }
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Global E-Stop is active".into(),
                });
            }
            if rec.state != "pending_approval" {
                return Err(DbError::Conflict {
                    code: "approval_not_pending",
                    message: format!("Action is in state '{}', not pending_approval", rec.state),
                });
            }
            if rec.approved_at.is_some() {
                return Err(DbError::Conflict {
                    code: "approval_already_decided",
                    message: "Personal action has already been approved".into(),
                });
            }
            let Some(ref stored_appr_id) = rec.approval_id else {
                return Err(DbError::Conflict {
                    code: "approval_not_pending",
                    message: "Approval record missing".into(),
                });
            };
            if now > rec.expires_at {
                tx.execute(
                    "UPDATE bot_approvals SET status = 'expired' \
                     WHERE approval_id = ?1 AND status = 'pending'",
                    [stored_appr_id],
                )?;
                tx.execute(
                    "UPDATE personal_action_approvals \
                     SET state = 'expired', outcome_code = 'approval_expired', \
                         payload_json = NULL, updated_at = ?2 \
                     WHERE action_id = ?1 AND state = 'pending_approval'",
                    params![rec.action_id, now],
                )?;
                super::reply_drafts::sync_draft_with_action_on_tx(
                    tx,
                    &rec.action_id,
                    "expired",
                    now,
                )?;
                append_audit_on_tx(
                    tx,
                    &AuditInsert {
                        action_id: &rec.action_id,
                        effect_id: &rec.effect_id,
                        event_kind: "expired",
                        actor: &input.actor.actor,
                        device_id: &input.actor.device_id,
                        action_kind: &rec.action_kind,
                        connection_id: &rec.connection_id,
                        target_ref: &rec.target_ref,
                        outcome: "expired",
                        outcome_code: "approval_expired",
                        external_ref: None,
                        permission_version: rec.permission_version,
                        now,
                    },
                )?;
                return Ok(Err(DbError::Conflict {
                    code: "approval_expired",
                    message: "Personal action approval has expired".into(),
                }));
            }
            if stored_appr_id != &input.approval_id || rec.effect_id != input.effect_id {
                return Err(DbError::Conflict {
                    code: "approval_binding_mismatch",
                    message: "approvalId or effectId does not match".into(),
                });
            }
            if rec.permission_version != input.permission_version {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "permissionVersion does not match".into(),
                });
            }
            if !ct_eq_hex_64(
                &rec.canonical_payload_sha256,
                &input.canonical_payload_sha256,
            ) {
                return Err(DbError::Conflict {
                    code: "payload_hash_mismatch",
                    message: "canonicalPayloadSha256 does not match approved preview".into(),
                });
            }
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            let live = check_live_action_permission(
                tx,
                &input.owner,
                &rec.connection_id,
                &rec.bot_id,
                &rec.conversation_id,
                action_kind,
            )?;
            if let Some(ref raw_payload) = rec.payload_json
                && let Ok(parsed_payload) = serde_json::from_str::<Value>(raw_payload)
            {
                validate_provider_target_binding(&live, action_kind, &parsed_payload)?;
            }
            if live.permission_version != rec.permission_version
                || live.policy_epoch != rec.policy_epoch
                || live.binding_generation != rec.binding_generation
                || live.estop_epoch != rec.estop_epoch
                || live.account_id != rec.account_id
            {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "Permission or estop epoch changed since approval request".into(),
                });
            }
            check_effect_dedup_on_tx(
                tx,
                &input.owner,
                &live.service_kind,
                &live.account_id,
                &rec.effect_fingerprint,
                Some(&rec.action_id),
                rec.confirm_repeat,
            )?;
            let updated_bot = tx.execute(
                "UPDATE bot_approvals \
                 SET status = 'approved', approved_at = ?2, approved_by = ?3 \
                 WHERE approval_id = ?1 AND status = 'pending' \
                   AND payload_sha256 = ?4 AND expires_at >= ?2",
                params![
                    stored_appr_id,
                    now,
                    input.actor.actor,
                    rec.canonical_payload_sha256,
                ],
            )?;
            if updated_bot != 1 {
                return Err(DbError::Conflict {
                    code: "approval_already_decided",
                    message: "Approval is no longer pending".into(),
                });
            }
            let updated_action = tx.execute(
                "UPDATE personal_action_approvals \
                 SET approved_at = ?2, approved_by = ?3, approved_device = ?4, updated_at = ?2 \
                 WHERE action_id = ?1 AND state = 'pending_approval' AND approved_at IS NULL",
                params![rec.action_id, now, input.actor.actor, input.actor.device_id,],
            )?;
            if updated_action != 1 {
                return Err(DbError::Conflict {
                    code: "approval_already_decided",
                    message: "Personal action was already approved by another device".into(),
                });
            }
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &rec.effect_id,
                    event_kind: "approved",
                    actor: &input.actor.actor,
                    device_id: &input.actor.device_id,
                    action_kind: &rec.action_kind,
                    connection_id: &rec.connection_id,
                    target_ref: &rec.target_ref,
                    outcome: "approved",
                    outcome_code: "ok",
                    external_ref: None,
                    permission_version: rec.permission_version,
                    now,
                },
            )?;
            let updated = load_action_row(tx, &input.owner, &input.action_id)?;
            Ok(Ok(updated.to_summary(true)))
        })?
    }

    pub fn reject_personal_action(
        &self,
        input: RejectPersonalActionInput,
    ) -> Result<PersonalActionSummary, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let rec = load_action_row(tx, &input.owner, &input.action_id)?;
            if !device_scope_allows(&rec.device_scope, &input.actor) {
                return Err(DbError::Forbidden {
                    code: "device_scope_denied",
                    message: "Device is not allowed to reject this personal action".into(),
                });
            }
            if !matches!(rec.state.as_str(), "proposed" | "pending_approval") {
                return Err(DbError::Conflict {
                    code: "action_not_rejectable",
                    message: format!("Cannot reject action in state '{}'", rec.state),
                });
            }
            let outcome_code = input
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 64 && is_safe_opaque_ref(s, 64))
                .unwrap_or("owner_rejected");
            if let Some(ref appr_id) = rec.approval_id {
                tx.execute(
                    "UPDATE bot_approvals SET status = 'denied', approved_by = ?2 \
                     WHERE approval_id = ?1 AND status IN ('pending', 'approved')",
                    params![appr_id, input.actor.actor],
                )?;
            }
            tx.execute(
                "UPDATE personal_action_approvals \
                 SET state = 'rejected', outcome_code = ?2, payload_json = NULL, \
                     completed_at = ?3, updated_at = ?3 \
                 WHERE action_id = ?1 AND state IN ('proposed', 'pending_approval')",
                params![rec.action_id, outcome_code, now],
            )?;
            super::reply_drafts::sync_draft_with_action_on_tx(tx, &rec.action_id, "rejected", now)?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &rec.effect_id,
                    event_kind: "rejected",
                    actor: &input.actor.actor,
                    device_id: &input.actor.device_id,
                    action_kind: &rec.action_kind,
                    connection_id: &rec.connection_id,
                    target_ref: &rec.target_ref,
                    outcome: "rejected",
                    outcome_code,
                    external_ref: None,
                    permission_version: rec.permission_version,
                    now,
                },
            )?;
            let updated = load_action_row(tx, &input.owner, &input.action_id)?;
            Ok(updated.to_summary(false))
        })
    }

    pub fn claim_personal_action_lease(
        &self,
        input: ClaimPersonalActionInput,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<ClaimedPersonalAction, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            current(tx, &input.boot_id)?;
            recover_stale_claimed_actions_on_tx(tx, &input.boot_id, &is_lease_active)?;
            let rec = load_action_row(tx, &input.owner, &input.action_id)?;
            if !device_scope_allows(&rec.device_scope, &input.actor) {
                return Err(DbError::Forbidden {
                    code: "device_scope_denied",
                    message: "Device is not allowed to execute this personal action".into(),
                });
            }
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Global E-Stop is active".into(),
                });
            }
            match rec.state.as_str() {
                "claimed" => {
                    return Err(DbError::Conflict {
                        code: "action_already_claimed",
                        message: "Personal action execution lease is already held".into(),
                    });
                }
                "outcome_uncertain" => {
                    return Ok(Err(DbError::Conflict {
                        code: "outcome_uncertain_reconcile_required",
                        message: "External outcome is uncertain; reconcile before any new action"
                            .into(),
                    }));
                }
                "succeeded" => {
                    return Ok(Err(DbError::Conflict {
                        code: "action_already_executed",
                        message: "Personal action has already succeeded".into(),
                    }));
                }
                "failed_confirmed" => {
                    return Ok(Err(DbError::Conflict {
                        code: "action_already_closed",
                        message:
                            "Personal action failed and cannot be retried with the same approval"
                                .into(),
                    }));
                }
                "rejected" => {
                    return Err(DbError::Conflict {
                        code: "action_rejected",
                        message: "Personal action was rejected".into(),
                    });
                }
                "revoked" => {
                    return Err(DbError::Conflict {
                        code: "permission_revoked",
                        message: "Personal action permission was revoked".into(),
                    });
                }
                "expired" => {
                    return Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Personal action approval has expired".into(),
                    });
                }
                "proposed" => {
                    return Err(DbError::Forbidden {
                        code: "approval_not_approved",
                        message: "Personal action has not been approved".into(),
                    });
                }
                "pending_approval" => {}
                _ => return Err(denied()),
            }
            if rec.approved_at.is_none() {
                return Err(DbError::Forbidden {
                    code: "approval_not_approved",
                    message: "Personal action requires explicit owner approval".into(),
                });
            }
            let Some(ref stored_appr_id) = rec.approval_id else {
                return Err(DbError::Forbidden {
                    code: "approval_not_approved",
                    message: "Approval record missing".into(),
                });
            };
            if now > rec.expires_at {
                tx.execute(
                    "UPDATE bot_approvals SET status = 'expired' \
                     WHERE approval_id = ?1 AND status IN ('pending', 'approved')",
                    [stored_appr_id],
                )?;
                tx.execute(
                    "UPDATE personal_action_approvals \
                     SET state = 'expired', outcome_code = 'approval_expired', \
                         payload_json = NULL, updated_at = ?2 \
                     WHERE action_id = ?1 AND state = 'pending_approval'",
                    params![rec.action_id, now],
                )?;
                super::reply_drafts::sync_draft_with_action_on_tx(
                    tx,
                    &rec.action_id,
                    "expired",
                    now,
                )?;
                append_audit_on_tx(
                    tx,
                    &AuditInsert {
                        action_id: &rec.action_id,
                        effect_id: &rec.effect_id,
                        event_kind: "expired",
                        actor: &input.actor.actor,
                        device_id: &input.actor.device_id,
                        action_kind: &rec.action_kind,
                        connection_id: &rec.connection_id,
                        target_ref: &rec.target_ref,
                        outcome: "expired",
                        outcome_code: "approval_expired",
                        external_ref: None,
                        permission_version: rec.permission_version,
                        now,
                    },
                )?;
                return Ok(Err(DbError::Conflict {
                    code: "approval_expired",
                    message: "Personal action approval has expired".into(),
                }));
            }
            if stored_appr_id != &input.approval_id || rec.effect_id != input.effect_id {
                return Err(DbError::Conflict {
                    code: "approval_binding_mismatch",
                    message: "approvalId or effectId does not match".into(),
                });
            }
            if rec.permission_version != input.permission_version {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "permissionVersion does not match".into(),
                });
            }
            if !ct_eq_hex_64(
                &rec.canonical_payload_sha256,
                &input.canonical_payload_sha256,
            ) {
                return Err(DbError::Conflict {
                    code: "payload_hash_mismatch",
                    message: "canonicalPayloadSha256 does not match approved preview".into(),
                });
            }
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            let raw_payload = rec
                .payload_json
                .as_deref()
                .ok_or_else(|| DbError::Conflict {
                    code: "payload_unavailable",
                    message: "Canonical payload is no longer available".into(),
                })?;
            let payload_val: Value = serde_json::from_str(raw_payload)?;
            let recomputed_sha = compute_canonical_payload_sha256(&BindingHashInput {
                owner: &rec.owner,
                device_scope: &rec.device_scope,
                bot_id: &rec.bot_id,
                conversation_id: &rec.conversation_id,
                connection_id: &rec.connection_id,
                account_id: &rec.account_id,
                action_kind,
                permission_version: rec.permission_version,
                expires_at: rec.expires_at,
                effect_id: &rec.effect_id,
                payload: &payload_val,
            })?;
            if !ct_eq_hex_64(&recomputed_sha, &rec.canonical_payload_sha256) {
                return Err(DbError::Conflict {
                    code: "payload_hash_mismatch",
                    message: "Stored payload digest mismatch".into(),
                });
            }
            let live = check_live_action_permission(
                tx,
                &input.owner,
                &rec.connection_id,
                &rec.bot_id,
                &rec.conversation_id,
                action_kind,
            )?;
            validate_provider_target_binding(&live, action_kind, &payload_val)?;
            if live.permission_version != rec.permission_version
                || live.policy_epoch != rec.policy_epoch
                || live.binding_generation != rec.binding_generation
                || live.estop_epoch != rec.estop_epoch
                || live.account_id != rec.account_id
            {
                return Err(DbError::Conflict {
                    code: "permission_changed",
                    message: "Permission, connection, or estop epoch changed since approval".into(),
                });
            }
            check_effect_dedup_on_tx(
                tx,
                &rec.owner,
                &rec.service_kind,
                &rec.account_id,
                &rec.effect_fingerprint,
                Some(&rec.action_id),
                rec.confirm_repeat,
            )?;
            let lease_id = if input.lease_id.trim().is_empty() {
                format!("pa_lease_{}", new_uuid())
            } else {
                input.lease_id.clone()
            };
            consume_single_use_approval_on_tx(
                tx,
                &rec,
                stored_appr_id,
                &lease_id,
                &input.boot_id,
                now,
            )?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &rec.effect_id,
                    event_kind: "claimed",
                    actor: &input.actor.actor,
                    device_id: &input.actor.device_id,
                    action_kind: &rec.action_kind,
                    connection_id: &rec.connection_id,
                    target_ref: &rec.target_ref,
                    outcome: "claimed",
                    outcome_code: "lease_acquired",
                    external_ref: None,
                    permission_version: rec.permission_version,
                    now,
                },
            )?;
            Ok(Ok(ClaimedPersonalAction {
                action_id: rec.action_id,
                approval_id: stored_appr_id.clone(),
                lease_id,
                connection_id: rec.connection_id,
                connector_id: live.connector_id,
                is_oauth_source: live.is_oauth_source,
                service_kind: live.service_kind,
                account_id: rec.account_id,
                action_kind,
                effect_id: rec.effect_id,
                canonical_payload_sha256: rec.canonical_payload_sha256,
                permission_version: rec.permission_version,
                target_ref: rec.target_ref,
                reconcile_scope: rec.reconcile_scope,
                payload: payload_val,
            }))
        })?
    }

    pub fn revalidate_and_mark_dispatch_attempted(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        boot_id: &str,
        action_id: &str,
        lease_id: &str,
    ) -> Result<(), DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            current(tx, boot_id)?;
            let rec = load_action_row(tx, owner, action_id)?;
            if rec.state != "claimed"
                || rec.lease_id.as_deref() != Some(lease_id)
                || rec.lease_boot_id.as_deref() != Some(boot_id)
                || rec.dispatch_attempted_at.is_some()
            {
                return Err(DbError::Conflict {
                    code: "lease_invalid",
                    message: "Execution lease is no longer valid for dispatch".into(),
                });
            }
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            let failure_code: Option<(&'static str, DbError)> = if is_estop_on_conn(tx)? {
                Some((
                    "estop_active",
                    DbError::Conflict {
                        code: "estop_active",
                        message: "Global E-Stop activated before external dispatch".into(),
                    },
                ))
            } else if now > rec.expires_at {
                Some((
                    "approval_expired",
                    DbError::Conflict {
                        code: "approval_expired",
                        message: "Approval expired before external dispatch".into(),
                    },
                ))
            } else {
                match check_live_action_permission(
                    tx,
                    owner,
                    &rec.connection_id,
                    &rec.bot_id,
                    &rec.conversation_id,
                    action_kind,
                ) {
                    Ok(live)
                        if live.permission_version == rec.permission_version
                            && live.policy_epoch == rec.policy_epoch
                            && live.binding_generation == rec.binding_generation
                            && live.estop_epoch == rec.estop_epoch
                            && live.account_id == rec.account_id =>
                    {
                        None
                    }
                    Ok(_) => Some((
                        "permission_changed",
                        DbError::Conflict {
                            code: "permission_changed",
                            message: "Permission changed between claim and external dispatch"
                                .into(),
                        },
                    )),
                    Err(DbError::Conflict {
                        code: "account_suspended",
                        ..
                    }) => Some((
                        "account_suspended",
                        DbError::Conflict {
                            code: "account_suspended",
                            message: "Personal account was suspended before external dispatch"
                                .into(),
                        },
                    )),
                    Err(DbError::Conflict {
                        code: "estop_active",
                        ..
                    }) => Some((
                        "estop_active",
                        DbError::Conflict {
                            code: "estop_active",
                            message: "Global E-Stop activated before external dispatch".into(),
                        },
                    )),
                    Err(_) => Some((
                        "permission_revoked",
                        DbError::Conflict {
                            code: "permission_revoked",
                            message: "Permission revoked between claim and external dispatch"
                                .into(),
                        },
                    )),
                }
            };

            if let Some((code, err)) = failure_code {
                tx.execute(
                    "UPDATE personal_action_approvals \
                     SET state = 'failed_confirmed', outcome_code = ?2, payload_json = NULL, \
                         completed_at = ?3, updated_at = ?3 \
                     WHERE action_id = ?1 AND state = 'claimed' AND lease_id = ?4 \
                       AND dispatch_attempted_at IS NULL",
                    params![rec.action_id, code, now, lease_id],
                )?;
                append_audit_on_tx(
                    tx,
                    &AuditInsert {
                        action_id: &rec.action_id,
                        effect_id: &rec.effect_id,
                        event_kind: "failed_confirmed",
                        actor: &actor.actor,
                        device_id: &actor.device_id,
                        action_kind: &rec.action_kind,
                        connection_id: &rec.connection_id,
                        target_ref: &rec.target_ref,
                        outcome: "failed_confirmed",
                        outcome_code: code,
                        external_ref: None,
                        permission_version: rec.permission_version,
                        now,
                    },
                )?;
                return Ok(Err(err));
            }

            let marked = tx.execute(
                "UPDATE personal_action_approvals \
                 SET dispatch_attempted_at = ?3, updated_at = ?3 \
                 WHERE action_id = ?1 AND state = 'claimed' AND lease_id = ?2 \
                   AND dispatch_attempted_at IS NULL",
                params![rec.action_id, lease_id, now],
            )?;
            if marked != 1 {
                return Err(DbError::Conflict {
                    code: "lease_invalid",
                    message: "Execution lease already dispatched".into(),
                });
            }
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &rec.effect_id,
                    event_kind: "dispatch_attempted",
                    actor: &actor.actor,
                    device_id: &actor.device_id,
                    action_kind: &rec.action_kind,
                    connection_id: &rec.connection_id,
                    target_ref: &rec.target_ref,
                    outcome: "claimed",
                    outcome_code: "dispatched",
                    external_ref: None,
                    permission_version: rec.permission_version,
                    now,
                },
            )?;
            Ok(Ok(()))
        })?
    }

    pub fn finalize_personal_action_outcome(
        &self,
        input: FinalizePersonalActionInput<'_>,
    ) -> Result<PersonalActionSummary, DbError> {
        let now = now_millis();
        let next_state = input.outcome.as_state();
        let completed_at = match input.outcome {
            PersonalActionOutcome::Succeeded | PersonalActionOutcome::FailedConfirmed => Some(now),
            PersonalActionOutcome::OutcomeUncertain => None,
        };
        self.with_write_tx(|tx| {
            let rec = load_action_row(tx, input.owner, input.action_id)?;
            let updated = tx.execute(
                "UPDATE personal_action_approvals \
                 SET state = ?2, outcome_code = ?3, external_ref = COALESCE(?4, external_ref), \
                     external_link = COALESCE(?5, external_link), \
                     confirmed_start = COALESCE(?6, confirmed_start), \
                     confirmed_end = COALESCE(?7, confirmed_end), \
                     payload_json = NULL, completed_at = COALESCE(?8, completed_at), updated_at = ?9 \
                 WHERE action_id = ?1 AND state = 'claimed' AND lease_id = ?10",
                params![
                    rec.action_id,
                    next_state,
                    input.outcome_code,
                    input.external_ref,
                    input.external_link,
                    input.confirmed_start,
                    input.confirmed_end,
                    completed_at,
                    now,
                    input.lease_id,
                ],
            )?;
            if updated != 1 {
                return Err(DbError::Conflict {
                    code: "action_finalize_conflict",
                    message: "Action lease is no longer claimed".into(),
                });
            }
            super::reply_drafts::sync_draft_with_action_on_tx(
                tx,
                &rec.action_id,
                next_state,
                now,
            )?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &rec.effect_id,
                    event_kind: next_state,
                    actor: &input.actor.actor,
                    device_id: &input.actor.device_id,
                    action_kind: &rec.action_kind,
                    connection_id: &rec.connection_id,
                    target_ref: &rec.target_ref,
                    outcome: next_state,
                    outcome_code: input.outcome_code,
                    external_ref: input.external_ref,
                    permission_version: rec.permission_version,
                    now,
                },
            )?;
            let updated_row = load_action_row(tx, input.owner, input.action_id)?;
            Ok(updated_row.to_summary(false))
        })
    }

    pub fn load_personal_action_for_reconcile(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        boot_id: &str,
        action_id: &str,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<ReconcileTarget, DbError> {
        self.with_write_tx(|tx| {
            current(tx, boot_id)?;
            recover_stale_claimed_actions_on_tx(tx, boot_id, &is_lease_active)?;
            if is_estop_on_conn(tx)? {
                return Ok(Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Global E-Stop is active".into(),
                }));
            }
            let rec = load_action_row(tx, owner, action_id)?;
            if !device_scope_allows(&rec.device_scope, actor) {
                return Ok(Err(DbError::Forbidden {
                    code: "device_scope_denied",
                    message: "Device is not allowed to reconcile this personal action".into(),
                }));
            }
            if rec.state != "outcome_uncertain" {
                return Ok(Err(DbError::Conflict {
                    code: "action_not_uncertain",
                    message: format!(
                        "Action state '{}' does not require reconciliation",
                        rec.state
                    ),
                }));
            }
            let binding = owner_binding(tx, owner)?;
            let conn_row: Option<(String, String, bool)> = tx
                .query_row(
                    "SELECT c.id, c.connector, (s.instance IS NOT NULL) \
                     FROM personal_connections c \
                     LEFT JOIN external_connectors e ON e.id = c.connector AND e.state = 'connected' \
                     LEFT JOIN personal_oauth_sources s ON s.connector = c.connector \
                          AND s.owner = c.owner AND s.binding = c.binding \
                     WHERE c.owner = ?1 AND c.binding = ?2 AND c.status = 'active' \
                       AND c.account = ?3 AND COALESCE(e.kind, s.kind) = ?4 \
                       AND ((e.id IS NOT NULL) <> (s.instance IS NOT NULL)) \
                       AND NOT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id = c.id) \
                     ORDER BY (c.id = ?5) DESC, c.version DESC \
                     LIMIT 1",
                    params![
                        owner,
                        binding,
                        rec.account_id,
                        rec.service_kind,
                        rec.connection_id
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((active_conn_id, active_connector_id, is_oauth_source)) = conn_row else {
                return Ok(Err(DbError::Conflict {
                    code: "reconcile_connection_unavailable",
                    message: "Active connection required to query provider for reconciliation"
                        .into(),
                }));
            };
            let action_kind = PersonalActionKind::parse(&rec.action_kind).ok_or_else(denied)?;
            Ok(Ok(ReconcileTarget {
                action_id: rec.action_id,
                effect_id: rec.effect_id,
                connection_id: active_conn_id,
                connector_id: active_connector_id,
                is_oauth_source,
                service_kind: rec.service_kind,
                account_id: rec.account_id,
                action_kind,
                permission_version: rec.permission_version,
                target_ref: rec.target_ref,
                reconcile_scope: rec.reconcile_scope,
            }))
        })?
    }

    pub fn apply_personal_action_reconcile(
        &self,
        input: ApplyReconcilePersonalActionInput<'_>,
    ) -> Result<PersonalActionSummary, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let rec = load_action_row(tx, input.owner, input.action_id)?;
            if rec.state != "outcome_uncertain" {
                return Err(DbError::Conflict {
                    code: "action_not_uncertain",
                    message: format!("Action state '{}' cannot be reconciled", rec.state),
                });
            }
            let event_kind = match input.outcome {
                PersonalActionOutcome::Succeeded => "reconciled_succeeded",
                PersonalActionOutcome::FailedConfirmed => "reconciled_failed_confirmed",
                PersonalActionOutcome::OutcomeUncertain => "reconcile_inconclusive",
            };
            let next_state = input.outcome.as_state();
            let completed_at = match input.outcome {
                PersonalActionOutcome::Succeeded | PersonalActionOutcome::FailedConfirmed => {
                    Some(now)
                }
                PersonalActionOutcome::OutcomeUncertain => None,
            };
            tx.execute(
                "UPDATE personal_action_approvals \
                 SET state = ?2, outcome_code = ?3, external_ref = COALESCE(?4, external_ref), \
                     external_link = COALESCE(?5, external_link), \
                     confirmed_start = COALESCE(?6, confirmed_start), \
                     confirmed_end = COALESCE(?7, confirmed_end), \
                     payload_json = NULL, completed_at = COALESCE(?8, completed_at), updated_at = ?9 \
                 WHERE action_id = ?1 AND state = 'outcome_uncertain'",
                params![
                    rec.action_id,
                    next_state,
                    input.outcome_code,
                    input.external_ref,
                    input.external_link,
                    input.confirmed_start,
                    input.confirmed_end,
                    completed_at,
                    now,
                ],
            )?;
            super::reply_drafts::sync_draft_with_action_on_tx(
                tx,
                &rec.action_id,
                next_state,
                now,
            )?;
            append_audit_on_tx(
                tx,
                &AuditInsert {
                    action_id: &rec.action_id,
                    effect_id: &rec.effect_id,
                    event_kind,
                    actor: &input.actor.actor,
                    device_id: &input.actor.device_id,
                    action_kind: &rec.action_kind,
                    connection_id: &rec.connection_id,
                    target_ref: &rec.target_ref,
                    outcome: next_state,
                    outcome_code: input.outcome_code,
                    external_ref: input.external_ref,
                    permission_version: rec.permission_version,
                    now,
                },
            )?;
            let updated = load_action_row(tx, input.owner, input.action_id)?;
            Ok(updated.to_summary(false))
        })
    }

    pub fn verify_personal_action_scope_active(
        &self,
        owner: &str,
        connection_id: &str,
        bot_id: &str,
        conversation_id: &str,
        action_kind: PersonalActionKind,
    ) -> Result<String, DbError> {
        self.with_conn(|tx| {
            let live = check_live_action_permission(
                tx,
                owner,
                connection_id,
                bot_id,
                conversation_id,
                action_kind,
            )?;
            Ok(live.account_id)
        })
    }

    pub fn get_personal_action(
        &self,
        owner: &str,
        boot_id: &str,
        action_id: &str,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<PersonalActionSummary, DbError> {
        self.with_write_tx(|tx| {
            current(tx, boot_id)?;
            recover_stale_claimed_actions_on_tx(tx, boot_id, &is_lease_active)?;
            let rec = load_action_row(tx, owner, action_id)?;
            Ok(rec.to_summary(true))
        })
    }

    pub fn list_personal_actions(
        &self,
        owner: &str,
        boot_id: &str,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<Vec<PersonalActionSummary>, DbError> {
        self.with_write_tx(|tx| {
            current(tx, boot_id)?;
            recover_stale_claimed_actions_on_tx(tx, boot_id, &is_lease_active)?;
            let binding = owner_binding(tx, owner)?;
            let mut stmt = tx.prepare(
                "SELECT action_id FROM personal_action_approvals \
                 WHERE owner = ?1 AND binding = ?2 \
                 ORDER BY created_at DESC, action_id DESC LIMIT 100",
            )?;
            let ids: Vec<String> = stmt
                .query_map(params![owner, binding], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                let row = load_action_row(tx, owner, &id)?;
                out.push(row.to_summary(false));
            }
            Ok(out)
        })
    }

    pub fn list_personal_action_audit(
        &self,
        owner: &str,
        action_id: &str,
    ) -> Result<Vec<PersonalActionAuditRecord>, DbError> {
        self.with_conn(|tx| {
            let _ = load_action_row(tx, owner, action_id)?;
            let mut stmt = tx.prepare(
                "SELECT audit_id, action_id, effect_id, event_kind, actor, device_id, recorded_at, \
                        action_kind, connection_id, target_ref, outcome, outcome_code, \
                        external_ref, permission_version \
                 FROM personal_action_audit \
                 WHERE action_id = ?1 \
                 ORDER BY recorded_at ASC, rowid ASC",
            )?;
            let rows = stmt
                .query_map([action_id], |r| {
                    Ok(PersonalActionAuditRecord {
                        audit_id: r.get(0)?,
                        action_id: r.get(1)?,
                        effect_id: r.get(2)?,
                        event_kind: r.get(3)?,
                        actor: r.get(4)?,
                        device_id: r.get(5)?,
                        recorded_at: r.get(6)?,
                        action_kind: r.get(7)?,
                        connection_id: r.get(8)?,
                        target_ref: r.get(9)?,
                        outcome: r.get(10)?,
                        outcome_code: r.get(11)?,
                        external_ref: r.get(12)?,
                        permission_version: r.get(13)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }
}

pub(super) fn void_personal_action_on_tx(
    tx: &Connection,
    owner: &str,
    actor: &PersonalActionActor,
    action_id: &str,
    next_state: &str,
    outcome_code: &str,
    now: i64,
) -> Result<(), DbError> {
    let rec = match load_action_row(tx, owner, action_id) {
        Ok(r) => r,
        Err(DbError::NotFound { .. }) => return Ok(()),
        Err(err) => return Err(err),
    };
    if !matches!(rec.state.as_str(), "proposed" | "pending_approval") {
        return Ok(());
    }
    if let Some(ref appr_id) = rec.approval_id {
        let bot_status = if next_state == "rejected" {
            "denied"
        } else {
            "void"
        };
        tx.execute(
            "UPDATE bot_approvals SET status = ?2 \
             WHERE approval_id = ?1 AND status IN ('pending', 'approved')",
            params![appr_id, bot_status],
        )?;
    }
    let completed_at = if next_state == "rejected" {
        Some(now)
    } else {
        None
    };
    tx.execute(
        "UPDATE personal_action_approvals \
         SET state = ?2, outcome_code = ?3, payload_json = NULL, \
             completed_at = COALESCE(?4, completed_at), updated_at = ?5 \
         WHERE action_id = ?1 AND state IN ('proposed', 'pending_approval')",
        params![rec.action_id, next_state, outcome_code, completed_at, now],
    )?;
    append_audit_on_tx(
        tx,
        &AuditInsert {
            action_id: &rec.action_id,
            effect_id: &rec.effect_id,
            event_kind: next_state,
            actor: &actor.actor,
            device_id: &actor.device_id,
            action_kind: &rec.action_kind,
            connection_id: &rec.connection_id,
            target_ref: &rec.target_ref,
            outcome: next_state,
            outcome_code,
            external_ref: None,
            permission_version: rec.permission_version,
            now,
        },
    )?;
    Ok(())
}

pub(super) fn propose_and_request_approval_on_tx(
    tx: &Connection,
    input: ProposePersonalActionInput,
) -> Result<PersonalActionSummary, DbError> {
    let device_scope = validate_device_scope(&input.device_scope)?;
    let normalized = normalize_action_payload(input.action_kind, input.raw_payload)?;
    let ttl = input
        .ttl_ms
        .unwrap_or(DEFAULT_ACTION_TTL_MS)
        .clamp(MIN_ACTION_TTL_MS, MAX_ACTION_TTL_MS);
    let now = now_millis();
    let expires_at = now + ttl;
    let action_id = format!("pa_act_{}", new_uuid());
    let approval_id = format!("{PERSONAL_APPROVAL_ID_PREFIX}{}", new_uuid());
    let effect_id = format!("pa_eff_{}", new_uuid());

    let live = check_live_action_permission(
        tx,
        &input.owner,
        &input.connection_id,
        &input.bot_id,
        &input.conversation_id,
        input.action_kind,
    )?;
    validate_provider_target_binding(&live, input.action_kind, &normalized.canonical_value)?;
    let effect_fingerprint = compute_effect_fingerprint(
        &input.owner,
        &live.service_kind,
        &live.account_id,
        input.action_kind,
        &normalized.canonical_value,
    )?;
    check_effect_dedup_on_tx(
        tx,
        &input.owner,
        &live.service_kind,
        &live.account_id,
        &effect_fingerprint,
        None,
        input.confirm_repeat,
    )?;
    let canonical_payload_sha256 = compute_canonical_payload_sha256(&BindingHashInput {
        owner: &input.owner,
        device_scope: &device_scope,
        bot_id: &input.bot_id,
        conversation_id: &input.conversation_id,
        connection_id: &input.connection_id,
        account_id: &live.account_id,
        action_kind: input.action_kind,
        permission_version: live.permission_version,
        expires_at,
        effect_id: &effect_id,
        payload: &normalized.canonical_value,
    })?;

    tx.execute(
        "INSERT INTO bot_approvals \
         (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, \
          payload_sha256, policy_epoch, status, created_at, expires_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?6, ?7, 'pending', ?8, ?9)",
        params![
            approval_id,
            input.bot_id,
            input.conversation_id,
            action_id,
            input.action_kind.bot_action_class(),
            canonical_payload_sha256,
            live.policy_epoch.max(1),
            now,
            expires_at,
        ],
    )?;
    tx.execute(
        "INSERT INTO personal_action_approvals \
         (action_id, approval_id, owner, binding, device_scope, bot_id, conversation_id, \
          connection_id, connector_id, service_kind, account_id, action_kind, state, \
          canonical_payload_sha256, effect_fingerprint, effect_id, permission_version, \
          policy_epoch, binding_generation, estop_epoch, expires_at, confirm_repeat, \
          target_ref, reconcile_scope, payload_json, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'pending_approval', \
                 ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?25)",
        params![
            action_id,
            approval_id,
            input.owner,
            live.binding,
            device_scope,
            input.bot_id,
            input.conversation_id,
            input.connection_id,
            live.connector_id,
            live.service_kind,
            live.account_id,
            input.action_kind.as_str(),
            canonical_payload_sha256,
            effect_fingerprint,
            effect_id,
            live.permission_version,
            live.policy_epoch,
            live.binding_generation,
            live.estop_epoch,
            expires_at,
            i64::from(input.confirm_repeat),
            normalized.target_ref,
            normalized.reconcile_scope,
            normalized.canonical_json,
            now,
        ],
    )?;
    append_event_on_conn(
        tx,
        None,
        "bot.approval.created",
        &json!({
            "approvalId": approval_id,
            "botId": input.bot_id,
            "runId": input.conversation_id,
            "actionId": action_id,
        }),
    )?;
    append_audit_on_tx(
        tx,
        &AuditInsert {
            action_id: &action_id,
            effect_id: &effect_id,
            event_kind: "proposed",
            actor: &input.actor.actor,
            device_id: &input.actor.device_id,
            action_kind: input.action_kind.as_str(),
            connection_id: &input.connection_id,
            target_ref: &normalized.target_ref,
            outcome: "proposed",
            outcome_code: "ok",
            external_ref: None,
            permission_version: live.permission_version,
            now,
        },
    )?;
    append_audit_on_tx(
        tx,
        &AuditInsert {
            action_id: &action_id,
            effect_id: &effect_id,
            event_kind: "approval_requested",
            actor: &input.actor.actor,
            device_id: &input.actor.device_id,
            action_kind: input.action_kind.as_str(),
            connection_id: &input.connection_id,
            target_ref: &normalized.target_ref,
            outcome: "pending_approval",
            outcome_code: "draft_send_requested",
            external_ref: None,
            permission_version: live.permission_version,
            now,
        },
    )?;
    let row = load_action_row(tx, &input.owner, &action_id)?;
    Ok(row.to_summary(true))
}

#[cfg(test)]
mod tests {
    use super::super::ensure_schema;
    use crate::DeskDb;

    #[test]
    fn ensure_schema_omits_redundant_approval_id_index() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            ensure_schema(conn)?;
            let redundant_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'personal_action_approval_idx'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(redundant_count, 0);

            let mut stmt = conn.prepare("PRAGMA index_list('personal_action_approvals')")?;
            let indexes: Vec<(String, i64)> = stmt
                .query_map([], |r| Ok((r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            assert!(indexes.iter().any(|(name, unique)| {
                name == "personal_action_dedup_idx" && *unique == 0
            }));
            assert!(indexes.iter().any(|(name, unique)| {
                name == "personal_action_conn_state_idx" && *unique == 0
            }));
            assert!(indexes.iter().any(|(name, unique)| {
                if *unique != 1 {
                    return false;
                }
                let Ok(mut info) = conn.prepare(&format!("PRAGMA index_info('{name}')")) else {
                    return false;
                };
                let cols: Vec<String> = info
                    .query_map([], |r| r.get(2))
                    .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                    .unwrap_or_default();
                cols == ["approval_id"]
            }));

            let detail: String = conn.query_row(
                "EXPLAIN QUERY PLAN SELECT device_scope FROM personal_action_approvals WHERE approval_id = ?1",
                ["ap-1"],
                |r| r.get(3),
            )?;
            assert!(
                detail.contains("USING INDEX sqlite_autoindex_personal_action_approvals_"),
                "unexpected query plan: {detail}"
            );
            Ok(())
        })
        .expect("verify personal_action_approvals indexes");
    }
}
