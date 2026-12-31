use std::fmt;
use std::str::FromStr;

use af_protocol::policy::ElevationGrant;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::DbError;
use crate::handle::normalize_started_by_value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BotMessagePhase {
    Pending,
    Pass1,
    Pass2,
    Done,
    Failed,
}

impl BotMessagePhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Pass1 => "pass1",
            Self::Pass2 => "pass2",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    pub const fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }

    pub const fn rank(self) -> u8 {
        match self {
            Self::Pending => 0,
            Self::Pass1 => 1,
            Self::Pass2 => 2,
            Self::Done | Self::Failed => 3,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "pending" => Some(Self::Pending),
            "pass1" => Some(Self::Pass1),
            "pass2" => Some(Self::Pass2),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

impl fmt::Display for BotMessagePhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BotMessagePhase {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct BotConversationResumeLease {
    pub resume_token: Option<String>,
    pub resume_binding_hash: Option<String>,
    pub resume_epoch: i64,
}

impl fmt::Debug for BotConversationResumeLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BotConversationResumeLease")
            .field("has_token", &self.resume_token.is_some())
            .field("has_binding_hash", &self.resume_binding_hash.is_some())
            .field("resume_epoch", &self.resume_epoch)
            .finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct BotResumeRotation<'a> {
    pub conversation_id: &'a str,
    pub expected_epoch: i64,
    pub resume_token: &'a str,
    pub resume_binding_hash: &'a str,
}

impl fmt::Debug for BotResumeRotation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BotResumeRotation")
            .field("conversation_id", &self.conversation_id)
            .field("expected_epoch", &self.expected_epoch)
            .field("has_token", &(!self.resume_token.trim().is_empty()))
            .field(
                "has_binding_hash",
                &(!self.resume_binding_hash.trim().is_empty()),
            )
            .finish()
    }
}

pub const MATERIAL_REF_KEY: &str = "materialRef";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialRef {
    pub id: String,
    pub project_id: String,
    pub sha256: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiSelection {
    pub harness: String,
    pub model: Option<String>,
    pub account_id: Option<String>,
    pub conflict: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotRuntimeSelection {
    Unchanged,
    InstalledConflict,
    DirectApi(DirectApiSelection),
}

impl MaterialRef {
    pub fn from_payload(payload: &Value) -> Result<Option<Self>, DbError> {
        match payload.get(MATERIAL_REF_KEY) {
            None | Some(Value::Null) => Ok(None),
            Some(raw) => {
                serde_json::from_value(raw.clone())
                    .map(Some)
                    .map_err(|_| DbError::InvalidInput {
                        code: "invalid_material_ref",
                        message: "materialRef requires id, projectId, sha256 and kind.".to_string(),
                    })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitResumeReason {
    SettingOff,
    ResetUnknown,
    AttemptsExhausted,
    Stopped,
    Expired,
    AccountChanged,
    PolicyDenied,
    NotifyOnly,
    Cancelled,
}

impl LimitResumeReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SettingOff => "setting_off",
            Self::ResetUnknown => "reset_unknown",
            Self::AttemptsExhausted => "attempts_exhausted",
            Self::Stopped => "stopped",
            Self::Expired => "expired",
            Self::AccountChanged => "account_changed",
            Self::PolicyDenied => "policy_denied",
            Self::NotifyOnly => "notify_only",
            Self::Cancelled => "cancelled",
        }
    }

    pub const fn to_notification_reason(self) -> LimitNotificationReason {
        match self {
            Self::SettingOff => LimitNotificationReason::SettingOff,
            Self::ResetUnknown => LimitNotificationReason::ResetUnknown,
            Self::Cancelled => LimitNotificationReason::Cancelled,
            Self::Stopped => LimitNotificationReason::Stopped,
            Self::Expired => LimitNotificationReason::Expired,
            Self::AccountChanged => LimitNotificationReason::AccountChanged,
            Self::PolicyDenied | Self::AttemptsExhausted | Self::NotifyOnly => {
                LimitNotificationReason::PolicyDenied
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitNotificationReason {
    SettingOff,
    ResetUnknown,
    Cancelled,
    Stopped,
    Expired,
    AccountChanged,
    PolicyDenied,
    AutoResumeActive,
}

impl LimitNotificationReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SettingOff => "setting_off",
            Self::ResetUnknown => "reset_unknown",
            Self::Cancelled => "cancelled",
            Self::Stopped => "stopped",
            Self::Expired => "expired",
            Self::AccountChanged => "account_changed",
            Self::PolicyDenied => "policy_denied",
            Self::AutoResumeActive => "auto_resume_active",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitResumeMode {
    Manual,
    Notify,
    AutoResume,
}

impl LimitResumeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Notify => "notify",
            Self::AutoResume => "auto_resume",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "manual" => Some(Self::Manual),
            "notify" => Some(Self::Notify),
            "auto_resume" => Some(Self::AutoResume),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitReservationTargetMode {
    Notify,
    AutoResume,
}

impl LimitReservationTargetMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Notify => "notify",
            Self::AutoResume => "auto_resume",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitPolicyAccess {
    Mode(LimitResumeMode),
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UsageInitiatorKind {
    Owner,
    OwnerRoutine,
    Automation,
    Agent,
    NonOwner,
    #[default]
    Unknown,
}

impl UsageInitiatorKind {
    pub const ALL: [Self; 6] = [
        Self::Owner,
        Self::OwnerRoutine,
        Self::Automation,
        Self::Agent,
        Self::NonOwner,
        Self::Unknown,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::OwnerRoutine => "owner_routine",
            Self::Automation => "automation",
            Self::Agent => "agent",
            Self::NonOwner => "non_owner",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == trimmed)
            .unwrap_or(Self::Unknown)
    }

    pub const fn from_grant(grant: ElevationGrant) -> Self {
        match grant {
            ElevationGrant::Owner => Self::Owner,
            ElevationGrant::MobileStandard
            | ElevationGrant::BotOrSessionToken
            | ElevationGrant::RequestBody => Self::NonOwner,
            ElevationGrant::Absent => Self::Unknown,
        }
    }

    pub fn for_session_start(
        started_by: &Value,
        grant: Option<ElevationGrant>,
        automation_linked: bool,
    ) -> Self {
        if automation_linked {
            return Self::Automation;
        }
        match grant {
            Some(ElevationGrant::Absent) => return Self::Unknown,
            Some(
                ElevationGrant::MobileStandard
                | ElevationGrant::BotOrSessionToken
                | ElevationGrant::RequestBody,
            ) => return Self::NonOwner,
            Some(ElevationGrant::Owner) | None => {}
        }
        let normalized = normalize_started_by_value(started_by);
        match normalized.get("kind").and_then(Value::as_str) {
            Some("orchestrator" | "pm" | "automation") => Self::Agent,
            Some("user") if grant == Some(ElevationGrant::Owner) => Self::Owner,
            _ => Self::Unknown,
        }
    }
}
