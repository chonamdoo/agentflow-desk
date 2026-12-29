use std::collections::BTreeMap;

use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use url::Url;

use crate::bots::null_as_default;
use crate::client::{DeskClient, decode_json_response};
use crate::decision_evidence::{
    CardEvidence, CardTriangulation, EvidenceClaim, OptionClaims, normalize_stored_decision,
    parse_card_evidence_from_container, parse_claims_lossy,
};
use crate::error::DeskError;
use crate::qa::QaRequest;
use crate::sessions::MessageAttachment;

/// Bounded execution mode for a multi-bot group room (`ADR-0005`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RoomMode {
    #[default]
    Pipeline,
    Standup,
    Coordinator,
    Unknown(String),
}

impl RoomMode {
    /// Wire mode string sent to the Desk server without coercing unknown values.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Pipeline => "pipeline",
            Self::Standup => "standup",
            Self::Coordinator => "coordinator",
            Self::Unknown(raw) => raw.as_str(),
        }
    }

    /// Parses a wire mode string into [`RoomMode`], preserving unknown mode strings verbatim.
    pub fn from_wire(raw: &str) -> Self {
        let trimmed = raw.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "pipeline" => Self::Pipeline,
            "standup" => Self::Standup,
            "coordinator" => Self::Coordinator,
            _ => Self::Unknown(trimmed.to_string()),
        }
    }

    /// Canonical Korean + protocol mode label for UI pickers and headers.
    pub fn display_label(&self) -> &'static str {
        match self {
            Self::Pipeline => "이어달리기 · pipeline",
            Self::Standup => "현황 모으기 · standup",
            Self::Coordinator => "조정 · coordinator",
            Self::Unknown(_) => "그룹 대화",
        }
    }
}

impl Serialize for RoomMode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RoomMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_wire(&raw))
    }
}

/// Room member reference supporting both bare bot ID strings and `{ botId, ordinal }` objects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RoomMemberRef {
    Id(String),
    Obj {
        #[serde(rename = "botId")]
        bot_id: String,
        #[serde(default)]
        ordinal: u32,
    },
}

impl RoomMemberRef {
    /// Returns the member's bot ID regardless of wire representation.
    pub fn bot_id(&self) -> &str {
        match self {
            Self::Id(id) => id.as_str(),
            Self::Obj { bot_id, .. } => bot_id.as_str(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMessage {
    #[serde(skip)]
    pub held_client_message_id: Option<String>,
    pub message_id: String,
    pub room_id: String,
    pub sender_bot_id: Option<String>,
    pub sender_role: String,
    pub content: String,
    pub hop: Option<u32>,
    pub turn_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq_order: Option<i64>,
    pub handoff_to: Option<String>,
    pub handoff_summary: Option<String>,
    pub in_room_handoff: bool,
    pub qa_request_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub status: Option<String>,
    pub tool_events: Vec<Value>,
    pub created_at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_output_blob_id: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoomMessageWire {
    #[serde(default)]
    execution_hold: Value,
    #[serde(default)]
    message_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    msg_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    room_id: String,
    #[serde(default)]
    sender_bot_id: Option<String>,
    #[serde(default)]
    bot_id: Option<String>,
    #[serde(default)]
    sender_id: Option<String>,
    #[serde(default)]
    author_ref: Option<String>,
    #[serde(default)]
    sender_role: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    origin_class: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    body_text: Option<String>,
    #[serde(default)]
    hop: Option<u32>,
    #[serde(default)]
    hop_index: Option<u32>,
    #[serde(default)]
    turn_seq: Option<i64>,
    #[serde(default)]
    seq_order: Option<i64>,
    #[serde(default)]
    handoff_to: Option<String>,
    #[serde(default)]
    handoff_summary: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    in_room_handoff: bool,
    #[serde(default)]
    qa_request_id: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    tool_events: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    tool_calls: Vec<Value>,
    #[serde(default)]
    created_at: Option<Value>,
    #[serde(default, alias = "blobRef")]
    tool_output_blob_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    truncated: bool,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default, rename = "elapsedMs")]
    elapsed_ms: Option<u64>,
    #[serde(default, rename = "duration_ms")]
    duration_ms_snake: Option<u64>,
    #[serde(default, rename = "elapsed_ms")]
    elapsed_ms_snake: Option<u64>,
}

impl<'de> Deserialize<'de> for RoomMessage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RoomMessageWire::deserialize(deserializer)?;
        let message_id = raw.message_id.or(raw.id).or(raw.msg_id).unwrap_or_default();
        let sender_bot_id = raw
            .sender_bot_id
            .or(raw.bot_id)
            .or(raw.sender_id)
            .or(raw.author_ref);
        let sender_role = raw
            .sender_role
            .or(raw.role)
            .or(raw.origin_class)
            .unwrap_or_default();
        let content = raw.content.or(raw.body_text).unwrap_or_default();
        let tool_events = if !raw.tool_events.is_empty() {
            raw.tool_events
        } else {
            raw.tool_calls
        };
        let held_client_message_id = raw.execution_hold["clientMessageId"]
            .as_str()
            .filter(|id| {
                raw.execution_hold["reason"] == "sender_corrected"
                    && !id.trim().is_empty()
                    && id.len() <= 256
            })
            .map(str::to_owned);
        Ok(Self {
            held_client_message_id,
            message_id,
            room_id: raw.room_id,
            sender_bot_id,
            sender_role,
            content,
            hop: raw.hop.or(raw.hop_index),
            turn_seq: raw.turn_seq.or(raw.seq_order),
            seq_order: raw.seq_order,
            handoff_to: raw.handoff_to,
            handoff_summary: raw.handoff_summary,
            in_room_handoff: raw.in_room_handoff,
            qa_request_id: raw.qa_request_id,
            provider: raw.provider,
            model: raw.model,
            status: raw.status,
            tool_events,
            created_at: raw.created_at,
            tool_output_blob_id: raw.tool_output_blob_id,
            truncated: raw.truncated,
            duration_ms: raw
                .duration_ms
                .or(raw.elapsed_ms)
                .or(raw.duration_ms_snake)
                .or(raw.elapsed_ms_snake),
        })
    }
}

impl RoomMessage {
    /// Returns the canonical message ordering sequence (`seqOrder`, falling back to `turnSeq`).
    pub fn effective_seq_order(&self) -> Option<i64> {
        self.seq_order.or(self.turn_seq)
    }
    /// Returns `true` when this message was sent by the user/owner.
    pub fn is_user_sender(&self) -> bool {
        matches!(
            self.sender_role.trim().to_ascii_lowercase().as_str(),
            "user" | "owner"
        )
    }

    pub fn is_pass(&self) -> bool {
        self.status
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("passed"))
            || self.content.trim_start().starts_with("(pass)")
    }

    pub fn is_chain_summary(&self) -> bool {
        self.sender_role.trim().eq_ignore_ascii_case("summary")
            || self
                .status
                .as_deref()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("summary"))
            || self.content.trim_start().starts_with("[이전 체인 요약]")
    }
}

/// Lifecycle status of a room owner card (`ask_owner`, `halted_*`, `action_proposal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoomOwnerCardStatus {
    #[default]
    Pending,
    Committed,
    Dismissed,
    Expired,
}

impl RoomOwnerCardStatus {
    /// Parses a wire status string into [`RoomOwnerCardStatus`].
    pub fn from_wire(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("committed") => Self::Committed,
            Some("dismissed") => Self::Dismissed,
            Some("expired") => Self::Expired,
            _ => Self::Pending,
        }
    }

    /// Canonical wire string for this status.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Committed => "committed",
            Self::Dismissed => "dismissed",
            Self::Expired => "expired",
        }
    }
}

/// Allowed host-owned next-action kinds for group room `action_proposal` owner cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomActionKind {
    SaveResearchArtifact,
    GenerateWireframePreview,
    StartCodingNewBranch,
    CreateNewProject,
    ContinueWithBot,
    Dismiss,
}

impl RoomActionKind {
    /// Parses a wire `actionKind` string into a supported [`RoomActionKind`].
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "save_research_artifact" => Some(Self::SaveResearchArtifact),
            "generate_wireframe_preview" => Some(Self::GenerateWireframePreview),
            "start_coding_new_branch" => Some(Self::StartCodingNewBranch),
            "create_new_project" => Some(Self::CreateNewProject),
            "continue_with_bot" => Some(Self::ContinueWithBot),
            "dismiss" => Some(Self::Dismiss),
            _ => None,
        }
    }

    /// Canonical wire `actionKind` string sent to `POST /bots/rooms/:id/cards/:cardId/commit`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SaveResearchArtifact => "save_research_artifact",
            Self::GenerateWireframePreview => "generate_wireframe_preview",
            Self::StartCodingNewBranch => "start_coding_new_branch",
            Self::CreateNewProject => "create_new_project",
            Self::ContinueWithBot => "continue_with_bot",
            Self::Dismiss => "dismiss",
        }
    }

    /// Canonical Korean button label for this next-action kind.
    pub fn display_label(&self) -> &'static str {
        match self {
            Self::SaveResearchArtifact => "시장조사 문서 저장",
            Self::GenerateWireframePreview => "와이어프레임 프리뷰 생성",
            Self::StartCodingNewBranch => "기존 프로젝트 새 브랜치로 코딩 시작",
            Self::CreateNewProject => "새 프로젝트 만들기",
            Self::ContinueWithBot => "담당 봇 1:1로 이어가기",
            Self::Dismiss => "닫기",
        }
    }
}

/// Normalized option inside an `action_proposal` room owner card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomActionProposalOption {
    pub option_id: String,
    pub action_kind: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Room action proposal option paired with its `Stored`-validated evidence claims.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomActionProposalOptionWithClaims {
    #[serde(flatten)]
    pub option: RoomActionProposalOption,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impact: Vec<EvidenceClaim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pros: Vec<EvidenceClaim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cons: Vec<EvidenceClaim>,
}

/// Evidence presence classification for room owner cards distinguishing legacy `NULL` from Q3 `"{}"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomCardEvidenceState {
    Legacy,
    MissingEvidence,
    Present,
}

/// Host-persisted owner decision, clarification, or halt card on a multi-bot room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomOwnerCard {
    #[serde(default, deserialize_with = "null_as_default")]
    pub card_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub room_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub chain_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub reason: String,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub options_json: Option<Value>,
    #[serde(default)]
    pub evidence_json: Option<Value>,
    #[serde(default)]
    pub expires_at: Option<Value>,
    #[serde(default)]
    pub committed_action: Option<String>,
    #[serde(default)]
    pub committed_ref: Option<String>,
    #[serde(default)]
    pub created_at: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub seq_order: i64,
}

impl RoomOwnerCard {
    /// Returns the parsed lifecycle status, defaulting to [`RoomOwnerCardStatus::Pending`].
    pub fn effective_status(&self) -> RoomOwnerCardStatus {
        RoomOwnerCardStatus::from_wire(self.status.as_deref())
    }

    /// Returns `true` when this card is still actionable (`pending`).
    pub fn is_pending(&self) -> bool {
        self.effective_status() == RoomOwnerCardStatus::Pending
    }

    /// Returns expiration timestamp in epoch milliseconds when present and parseable.
    pub fn expires_at_ms(&self) -> Option<i64> {
        match self.expires_at.as_ref()? {
            Value::Number(num) => num.as_i64(),
            Value::String(raw) => raw.trim().parse::<i64>().ok(),
            _ => None,
        }
    }

    /// Returns `true` if the card status is expired or its `expiresAt` timestamp has passed.
    pub fn is_expired_at(&self, now_ms: i64) -> bool {
        self.effective_status() == RoomOwnerCardStatus::Expired
            || self
                .expires_at_ms()
                .is_some_and(|exp| exp > 0 && now_ms >= exp)
    }

    /// Parses structured next-action options from `optionsJson` (either JSON string or value).
    pub fn parsed_action_options(&self) -> Vec<RoomActionProposalOption> {
        self.raw_options_and_claims()
            .into_iter()
            .map(|(opt, _)| opt)
            .collect()
    }

    /// Returns `true` when `evidenceJson` is present and non-null (distinguishing Q3 `"{}"` from legacy `NULL`).
    pub fn has_evidence_envelope(&self) -> bool {
        let Some(raw) = self.evidence_json.as_ref() else {
            return false;
        };
        let decoded = match raw {
            Value::Null => return false,
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return false;
                }
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(val) => val,
                    Err(_) => return false,
                }
            }
            other => other.clone(),
        };
        let Some(map) = decoded.as_object() else {
            return false;
        };
        if map.is_empty() {
            return true;
        }
        if map.contains_key("recommendation")
            || map.contains_key("unverified")
            || map.contains_key("unverifiedOverflow")
            || map.contains_key("groundingSkipped")
        {
            return true;
        }
        if map.contains_key("triangulation") {
            return parse_card_evidence_from_container(map).has_renderable_triangulation();
        }
        false
    }

    /// Parses structured next-action options paired with `Stored`-validated option claims.
    pub fn parsed_action_options_with_claims(&self) -> Vec<RoomActionProposalOptionWithClaims> {
        let raw_pairs = self.raw_options_and_claims();
        let entries: Vec<(String, OptionClaims)> = raw_pairs
            .iter()
            .map(|(opt, claims)| (opt.option_id.clone(), claims.clone()))
            .collect();
        let (guarded_options, _, _) =
            normalize_stored_decision(&entries, &OptionClaims::default(), self.raw_card_evidence());
        raw_pairs
            .into_iter()
            .zip(guarded_options)
            .map(
                |((option, _), (_, claims))| RoomActionProposalOptionWithClaims {
                    option,
                    impact: claims.impact,
                    pros: claims.pros,
                    cons: claims.cons,
                },
            )
            .collect()
    }

    /// Parses `Stored`-validated per-option claims keyed by `optionId`.
    pub fn parsed_option_claims(&self) -> BTreeMap<String, OptionClaims> {
        let mut map = BTreeMap::new();
        for entry in self.parsed_action_options_with_claims() {
            map.entry(entry.option.option_id).or_insert(OptionClaims {
                impact: entry.impact,
                pros: entry.pros,
                cons: entry.cons,
            });
        }
        map
    }

    /// Parses card-level `evidenceJson` and applies the `Stored` render guard across option claims and evidence.
    pub fn parsed_evidence(&self) -> CardEvidence {
        let raw_pairs = self.raw_options_and_claims();
        let entries: Vec<(String, OptionClaims)> = raw_pairs
            .iter()
            .map(|(opt, claims)| (opt.option_id.clone(), claims.clone()))
            .collect();
        let (_, _, guarded_evidence) =
            normalize_stored_decision(&entries, &OptionClaims::default(), self.raw_card_evidence());
        guarded_evidence
    }

    /// Classifies whether this room card is a legacy card (`NULL`), a new card without evidence (`"{}"`), or carries evidence.
    pub fn evidence_state(&self) -> RoomCardEvidenceState {
        let options = self.parsed_action_options_with_claims();
        let has_option_claims = options
            .iter()
            .any(|o| !o.impact.is_empty() || !o.pros.is_empty() || !o.cons.is_empty());
        let ev = self.parsed_evidence();
        if has_option_claims || !ev.is_empty() {
            RoomCardEvidenceState::Present
        } else if self.has_evidence_envelope() {
            RoomCardEvidenceState::MissingEvidence
        } else {
            RoomCardEvidenceState::Legacy
        }
    }

    fn raw_card_evidence(&self) -> CardEvidence {
        let Some(raw) = self.evidence_json.as_ref() else {
            return CardEvidence::default();
        };
        let decoded = match raw {
            Value::Null => return CardEvidence::default(),
            Value::String(s) => match serde_json::from_str::<Value>(s) {
                Ok(val) => val,
                Err(_) => return CardEvidence::default(),
            },
            other => other.clone(),
        };
        decoded
            .as_object()
            .map(parse_card_evidence_from_container)
            .unwrap_or_default()
    }

    fn raw_options_and_claims(&self) -> Vec<(RoomActionProposalOption, OptionClaims)> {
        let Some(raw) = self.options_json.as_ref() else {
            return Vec::new();
        };
        let decoded = match raw {
            Value::String(s) => match serde_json::from_str::<Value>(s) {
                Ok(val) => val,
                Err(_) => return Vec::new(),
            },
            other => other.clone(),
        };
        let arr = match decoded {
            Value::Array(items) => items,
            Value::Object(mut map) => match map.remove("options") {
                Some(Value::Array(items)) => items,
                _ => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        arr.into_iter()
            .enumerate()
            .filter_map(|(ix, item)| {
                let claims = item
                    .as_object()
                    .map(|obj| OptionClaims {
                        impact: parse_claims_lossy(obj.get("impact")),
                        pros: parse_claims_lossy(obj.get("pros")),
                        cons: parse_claims_lossy(obj.get("cons")),
                    })
                    .unwrap_or_default();
                parse_action_proposal_option(ix, item).map(|opt| (opt, claims))
            })
            .collect()
    }
}

fn parse_action_proposal_option(index: usize, item: Value) -> Option<RoomActionProposalOption> {
    let obj = item.as_object()?;
    let action_kind = obj
        .get("actionKind")
        .or_else(|| obj.get("action_kind"))
        .or_else(|| obj.get("action"))
        .or_else(|| obj.get("kind"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let canonical = RoomActionKind::from_wire(action_kind)?;
    let option_id = obj
        .get("optionId")
        .or_else(|| obj.get("option_id"))
        .or_else(|| obj.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("opt-{}-{index}", canonical.as_str()));
    let label = obj
        .get("label")
        .or_else(|| obj.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| canonical.display_label().to_string());
    let description = obj
        .get("description")
        .or_else(|| obj.get("subtitle"))
        .or_else(|| obj.get("detail"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let params = obj.get("params").cloned().filter(|v| !v.is_null());
    Some(RoomActionProposalOption {
        option_id,
        action_kind: canonical.as_str().to_string(),
        label,
        description,
        params,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum RoomReplyTarget {
    #[serde(rename = "bot")]
    Bot {
        #[serde(rename = "botId")]
        bot_id: String,
    },
    #[serde(rename = "all")]
    All,
}

/// Delivery mode when sending an owner message to a group room while a turn is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomSendMode {
    Steer,
    StopAndSend,
    Queue,
}

impl RoomSendMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Steer => "steer",
            Self::StopAndSend => "stop_and_send",
            Self::Queue => "queue",
        }
    }
}

pub(crate) fn deserialize_opt_cursor_string<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(Value::Number(num)) => {
            if let Some(u) = num.as_u64() {
                Ok(Some(u.to_string()))
            } else if let Some(i) = num.as_i64() {
                if i >= 0 {
                    Ok(Some(i.to_string()))
                } else {
                    Ok(None)
                }
            } else {
                Ok(None)
            }
        }
        Some(_) => Ok(None),
    }
}

pub(crate) fn validate_decimal_cursor(raw: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DeskError::InvalidConfig(format!(
            "beforeSeq cursor must be a non-empty decimal integer: {raw}"
        )));
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoomMessagesPageWire {
    #[serde(default)]
    messages: Option<Vec<RoomMessage>>,
    #[serde(default)]
    items: Option<Vec<RoomMessage>>,
    #[serde(default)]
    has_more: Option<bool>,
    #[serde(default)]
    has_more_before: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_cursor_string")]
    next_before_seq: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_cursor_string")]
    oldest_seq: Option<String>,
    #[serde(default)]
    total_count: Option<u64>,
}

/// Paginated response from `GET /api/bots/rooms/:id/messages`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "RoomMessagesPageWire")]
pub struct RoomMessagesPage {
    pub messages: Vec<RoomMessage>,
    pub has_more: bool,
    pub next_before_seq: Option<String>,
    pub total_count: Option<u64>,
}

impl From<RoomMessagesPageWire> for RoomMessagesPage {
    fn from(wire: RoomMessagesPageWire) -> Self {
        let messages = match (wire.messages, wire.items) {
            (Some(msgs), Some(items)) => {
                if !msgs.is_empty() || items.is_empty() {
                    msgs
                } else {
                    items
                }
            }
            (Some(msgs), None) => msgs,
            (None, Some(items)) => items,
            (None, None) => Vec::new(),
        };
        Self {
            messages,
            has_more: wire.has_more.or(wire.has_more_before).unwrap_or(false),
            next_before_seq: wire.next_before_seq.or(wire.oldest_seq),
            total_count: wire.total_count,
        }
    }
}

fn room_message_sort_key(msg: &RoomMessage) -> (bool, i64, bool, i64, &str) {
    (
        msg.seq_order.is_none(),
        msg.seq_order.unwrap_or(i64::MAX),
        msg.turn_seq.is_none(),
        msg.turn_seq.unwrap_or(i64::MAX),
        msg.message_id.as_str(),
    )
}

/// Merges a room messages page into existing messages in chronological order without duplicates.
/// Returns `(merged_messages, prepended_count)` for scroll-anchor-preserving `ListState::splice`.
pub fn merge_room_messages_page(
    existing: &[RoomMessage],
    incoming: &[RoomMessage],
) -> (Vec<RoomMessage>, usize) {
    let first_existing_seq = existing.iter().filter_map(|m| m.seq_order).min();
    let mut by_id: std::collections::HashMap<String, RoomMessage> =
        std::collections::HashMap::with_capacity(existing.len() + incoming.len());
    let mut existing_ids: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(existing.len());

    for msg in existing {
        existing_ids.insert(msg.message_id.clone());
        by_id.insert(msg.message_id.clone(), msg.clone());
    }

    let mut prepended_count = 0usize;
    for msg in incoming {
        let is_new =
            !existing_ids.contains(&msg.message_id) && !by_id.contains_key(&msg.message_id);
        if is_new
            && let (Some(in_seq), Some(first_seq)) = (msg.seq_order, first_existing_seq)
            && in_seq < first_seq
        {
            prepended_count += 1;
        }
        if let Some(prev) = by_id.get_mut(&msg.message_id) {
            let keep_prev_content =
                msg.content.trim().is_empty() && !prev.content.trim().is_empty();
            let mut next = msg.clone();
            if keep_prev_content {
                next.content = prev.content.clone();
            }
            if next.seq_order.is_none() {
                next.seq_order = prev.seq_order;
            }
            if next.tool_output_blob_id.is_none() {
                next.tool_output_blob_id = prev.tool_output_blob_id.clone();
            }
            if next.duration_ms.is_none() {
                next.duration_ms = prev.duration_ms;
            }
            next.truncated = next.truncated || prev.truncated;
            *prev = next;
        } else {
            by_id.insert(msg.message_id.clone(), msg.clone());
        }
    }

    let mut merged: Vec<RoomMessage> = by_id.into_values().collect();
    merged.sort_by(|a, b| room_message_sort_key(a).cmp(&room_message_sort_key(b)));
    (merged, prepended_count)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomQueueItem {
    #[serde(default, alias = "queueId")]
    pub id: String,
    #[serde(default)]
    pub sender_id: Option<String>,
    #[serde(default)]
    pub sender_label: Option<String>,
    #[serde(default)]
    pub target_bot_id: Option<String>,
    #[serde(default)]
    pub deep_drill: bool,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomChainSummaryResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub previous_chain_id: Option<String>,
    #[serde(default, alias = "newChainId")]
    pub active_chain_id: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub trigger_message_id: Option<String>,
    #[serde(default)]
    pub room: Option<RoomSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoomReplyPair {
    pub origin_message_id: String,
    pub recipient_id: String,
    pub executed: bool,
    pub handed_off: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    pub reply_message_id: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub retry_after: Option<String>,
    #[serde(default)]
    pub resolved_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoomReplyProgress {
    pub chain_id: String,
    pub complete: bool,
    pub pairs: Vec<RoomReplyPair>,
    #[serde(default)]
    pub settled: Option<bool>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub answered_count: Option<u64>,
    #[serde(default)]
    pub skipped_count: Option<u64>,
}

impl RoomReplyProgress {
    fn from_detail(detail: &Value, active: Option<&str>) -> Option<Self> {
        let progress: Self = serde_json::from_value(detail.get("replyProgress")?.clone()).ok()?;
        let valid = |id: &str| {
            !id.is_empty()
                && id.trim() == id
                && id != "."
                && id != ".."
                && id.encode_utf16().count() <= 200
        };
        if !valid(&progress.chain_id)
            || active.is_some_and(|id| id != progress.chain_id)
            || progress.pairs.is_empty()
        {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let mut replies = std::collections::HashSet::new();
        for pair in &progress.pairs {
            if !valid(&pair.origin_message_id)
                || !valid(&pair.recipient_id)
                || !seen.insert((&pair.origin_message_id, &pair.recipient_id))
            {
                return None;
            }
            match &pair.reply_message_id {
                Some(id)
                    if !valid(id)
                        || id == &pair.origin_message_id
                        || !pair.executed
                        || !replies.insert(id) =>
                {
                    return None;
                }
                None if progress.complete => return None,
                _ => {}
            }
        }
        Some(progress)
    }

    fn optional_read(result: Result<Option<Self>, DeskError>) -> Result<Option<Self>, DeskError> {
        match result {
            Err(
                error @ (DeskError::HttpStatus { status: 401, .. } | DeskError::SessionRevoked),
            ) => Err(error),
            Err(_) => Ok(None),
            ok => ok,
        }
    }

    fn from_chain(result: &Value, expected: &str) -> Option<Self> {
        if result.get("chainId")?.as_str()? != expected {
            return None;
        }
        Self::from_detail(result, Some(expected))
    }

    pub fn confirmed(&self) -> usize {
        self.pairs
            .iter()
            .filter(|p| p.reply_message_id.is_some())
            .count()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSummary {
    pub room_id: String,
    #[serde(skip)]
    pub room_send_scope: Option<String>,
    pub name: String,
    pub mode: String,
    pub state: String,
    pub coordinator_bot_id: Option<String>,
    pub turn_owner: Option<String>,
    pub turn_seq: i64,
    pub hop_count: u32,
    pub max_hops: u32,
    pub standup_next_index: u32,
    pub policy_epoch: u64,
    pub taint: u32,
    pub starter_prompt: Option<String>,
    pub members: Vec<RoomMemberRef>,
    pub messages: Vec<RoomMessage>,
    pub owner_cards: Vec<RoomOwnerCard>,
    pub qa_requests: Vec<QaRequest>,
    pub active_chain_id: Option<String>,
    pub active_chain_tokens_used: Option<u64>,
    pub active_chain_token_budget: Option<u64>,
    pub interrupt_requested: bool,
    pub in_room_handoff: bool,
    pub halt_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_more_before: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_label: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued_messages: Vec<RoomQueueItem>,
    #[serde(default)]
    pub queued_count: usize,
    #[serde(default)]
    pub pass_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoomSummaryWire {
    room_id: String,
    room_send_scope: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    mode: String,
    #[serde(default, deserialize_with = "null_as_default")]
    state: String,
    #[serde(default)]
    coordinator_bot_id: Option<String>,
    #[serde(default)]
    turn_owner: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    turn_seq: i64,
    #[serde(default)]
    hop_count: Option<u32>,
    #[serde(default)]
    hops: Option<u32>,
    #[serde(default, deserialize_with = "null_as_default")]
    max_hops: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    standup_next_index: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    policy_epoch: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    taint: u32,
    #[serde(default)]
    starter_prompt: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    members: Vec<RoomMemberRef>,
    #[serde(default, deserialize_with = "null_as_default")]
    messages: Vec<RoomMessage>,
    #[serde(default, deserialize_with = "null_as_default")]
    owner_cards: Vec<RoomOwnerCard>,
    #[serde(default, deserialize_with = "null_as_default")]
    qa_requests: Vec<QaRequest>,
    #[serde(default)]
    active_chain_id: Option<String>,
    #[serde(default)]
    active_chain_tokens_used: Option<u64>,
    #[serde(default)]
    active_chain_token_budget: Option<u64>,
    #[serde(default, deserialize_with = "null_as_default")]
    interrupt_requested: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    in_room_handoff: bool,
    #[serde(default)]
    halt_reason: Option<String>,
    #[serde(default)]
    halted_reason: Option<String>,
    #[serde(default, alias = "hasMore")]
    has_more_before: Option<bool>,
    #[serde(default, alias = "workspace_path")]
    workspace_path: Option<String>,
    #[serde(default, alias = "workspace_label")]
    workspace_label: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    queued_messages: Vec<RoomQueueItem>,
    #[serde(default, deserialize_with = "null_as_default")]
    queued_count: usize,
    #[serde(default, deserialize_with = "null_as_default")]
    pass_count: usize,
}

impl<'de> Deserialize<'de> for RoomSummary {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RoomSummaryWire::deserialize(deserializer)?;
        Ok(Self {
            room_id: raw.room_id,
            room_send_scope: raw.room_send_scope,
            name: raw.name,
            mode: raw.mode,
            state: raw.state,
            coordinator_bot_id: raw.coordinator_bot_id,
            turn_owner: raw.turn_owner,
            turn_seq: raw.turn_seq,
            hop_count: raw.hop_count.or(raw.hops).unwrap_or(0),
            max_hops: raw.max_hops,
            standup_next_index: raw.standup_next_index,
            policy_epoch: raw.policy_epoch,
            taint: raw.taint,
            starter_prompt: raw.starter_prompt,
            members: raw.members,
            messages: raw.messages,
            owner_cards: raw.owner_cards,
            qa_requests: raw.qa_requests,
            active_chain_id: raw.active_chain_id,
            active_chain_tokens_used: raw.active_chain_tokens_used,
            active_chain_token_budget: raw.active_chain_token_budget,
            interrupt_requested: raw.interrupt_requested,
            in_room_handoff: raw.in_room_handoff,
            halt_reason: raw.halt_reason.or(raw.halted_reason),
            has_more_before: raw.has_more_before,
            workspace_path: raw.workspace_path,
            workspace_label: raw.workspace_label,
            queued_messages: raw.queued_messages,
            queued_count: raw.queued_count,
            pass_count: raw.pass_count,
        })
    }
}

impl RoomSummary {
    /// Returns the parsed [`RoomMode`] for this room.
    pub fn mode_kind(&self) -> RoomMode {
        RoomMode::from_wire(&self.mode)
    }

    /// Returns ordered member bot IDs.
    pub fn member_bot_ids(&self) -> Vec<String> {
        self.members
            .iter()
            .map(|m| m.bot_id().to_string())
            .filter(|id| !id.trim().is_empty())
            .collect()
    }

    /// Returns `true` when loop protection halted the room (`HALTED_LOOP`).
    pub fn is_halted_loop(&self) -> bool {
        self.state.trim().eq_ignore_ascii_case("HALTED_LOOP")
    }

    /// Returns `true` when token budget protection halted the room (`HALTED_BUDGET`).
    pub fn is_halted_budget(&self) -> bool {
        self.state.trim().eq_ignore_ascii_case("HALTED_BUDGET")
    }

    /// Returns `true` when the room is waiting on owner clarification (`AWAITING_OWNER`).
    pub fn is_awaiting_owner(&self) -> bool {
        self.state.trim().eq_ignore_ascii_case("AWAITING_OWNER")
    }

    /// Returns `true` when the room halted on loop or budget limits and can be resumed.
    pub fn is_halted_resumable(&self) -> bool {
        self.is_halted_loop() || self.is_halted_budget()
    }

    /// Returns the effective bounded hop ceiling (default 6 for pipeline rooms).
    pub fn effective_max_hops(&self) -> u32 {
        if self.max_hops == 0 { 6 } else { self.max_hops }
    }

    pub fn effective_workspace_label(&self) -> Option<String> {
        if let Some(label) = self
            .workspace_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(label.to_string());
        }
        self.workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
    }
}

/// Full room detail including transcript messages.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomDetail {
    pub room: RoomSummary,
    #[serde(default, deserialize_with = "null_as_default")]
    pub messages: Vec<RoomMessage>,
}

/// Request payload for `POST /api/rooms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRoomRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<String>,
    pub name: String,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinator_bot_id: Option<String>,
    pub member_bot_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_hops: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starter_prompt: Option<String>,
}

/// Request payload for `POST /api/rooms/:id/messages`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRoomMessageRequest {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_mode: Option<RoomSendMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_drill: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_target: Option<RoomReplyTarget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MessageAttachment>,
}

/// Request payload for `POST /bots/rooms/:id/cards/:cardId/commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRoomCardRequest {
    pub action_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RoomCardTriangulateResult {
    pub room_id: String,
    pub card_id: String,
    pub card: Option<RoomOwnerCard>,
    pub triangulation: Option<CardTriangulation>,
}

/// Decoded response from `POST /bots/rooms/:id/cards/:cardId/commit`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomCardCommitResult {
    pub detail: Option<RoomDetail>,
    pub card: Option<RoomOwnerCard>,
    pub committed_action: Option<String>,
    pub committed_ref: Option<String>,
    pub delegated: Option<bool>,
    pub af_run_id: Option<String>,
    pub message: Option<String>,
    pub prefill: Option<Value>,
    pub raw: Value,
}

impl RoomCardCommitResult {
    /// Parses a flexible JSON commit response (including server `execution` envelope and room snapshot).
    pub fn from_value(raw: Value) -> Self {
        let obj = raw.as_object();
        let execution = obj
            .and_then(|m| m.get("execution"))
            .and_then(Value::as_object);
        let card = obj
            .and_then(|m| m.get("card"))
            .and_then(|v| serde_json::from_value::<RoomOwnerCard>(v.clone()).ok());
        let committed_action = card
            .as_ref()
            .and_then(|c| c.committed_action.clone())
            .or_else(|| {
                obj.and_then(|m| m.get("committedAction"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| {
                execution
                    .and_then(|e| e.get("actionKind"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| {
                obj.and_then(|m| m.get("actionKind"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        let delegated = execution
            .and_then(|e| e.get("delegated"))
            .or_else(|| obj.and_then(|m| m.get("delegated")))
            .and_then(Value::as_bool);
        let af_run_id = execution
            .and_then(|e| e.get("afRunId").or_else(|| e.get("af_run_id")))
            .or_else(|| obj.and_then(|m| m.get("afRunId").or_else(|| m.get("af_run_id"))))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let message = execution
            .and_then(|e| {
                e.get("message")
                    .or_else(|| e.get("reason"))
                    .or_else(|| e.get("fallbackReason"))
            })
            .or_else(|| {
                obj.and_then(|m| {
                    m.get("message")
                        .or_else(|| m.get("reason"))
                        .or_else(|| m.get("fallbackReason"))
                })
            })
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let committed_ref = card
            .as_ref()
            .and_then(|c| c.committed_ref.clone())
            .or_else(|| {
                obj.and_then(|m| m.get("committedRef"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| {
                execution
                    .and_then(|e| {
                        e.get("artifactPath")
                            .or_else(|| e.get("previewPath"))
                            .or_else(|| e.get("committedRef"))
                            .or_else(|| e.get("targetRef"))
                            .or_else(|| e.get("afRunId"))
                    })
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| {
                obj.and_then(|m| {
                    m.get("targetRef")
                        .or_else(|| m.get("artifactPath"))
                        .or_else(|| m.get("afRunId"))
                })
                .and_then(Value::as_str)
                .map(str::to_string)
            });
        let prefill = execution
            .and_then(|e| e.get("prefill"))
            .or_else(|| obj.and_then(|m| m.get("prefill").or_else(|| m.get("target"))))
            .cloned()
            .filter(|v| !v.is_null())
            .or_else(|| {
                execution
                    .filter(|e| {
                        e.contains_key("projectId")
                            || e.contains_key("botId")
                            || e.contains_key("localPath")
                            || e.contains_key("name")
                            || e.contains_key("slug")
                            || e.contains_key("task")
                            || e.contains_key("branchName")
                            || e.contains_key("prompt")
                            || e.contains_key("summary")
                            || e.contains_key("starterPrompt")
                    })
                    .map(|e| Value::Object(e.clone()))
            });
        let detail = serde_json::from_value::<RoomDetailOrEnvelope>(raw.clone())
            .ok()
            .map(RoomDetailOrEnvelope::into_detail);
        Self {
            detail,
            card,
            committed_action,
            committed_ref,
            delegated,
            af_run_id,
            message,
            prefill,
            raw,
        }
    }
}

/// Request payload for `POST /api/rooms/:id/advance`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvanceRoomRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_to_bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

/// Request payload for `PATCH /api/rooms/:id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRoomRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_bot_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_hops: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinator_bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_seq: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoomsListEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    rooms: Vec<RoomSummary>,
    #[serde(default, deserialize_with = "null_as_default")]
    items: Vec<RoomSummary>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RoomOrEnvelope {
    Wrapped { room: RoomSummary },
    Direct(RoomSummary),
}

impl RoomOrEnvelope {
    fn into_room(self) -> RoomSummary {
        match self {
            Self::Wrapped { room } => room,
            Self::Direct(room) => room,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RoomDetailOrEnvelope {
    Wrapped {
        room: RoomSummary,
        #[serde(rename = "roomSendScope")]
        scope: Option<String>,
        #[serde(default, deserialize_with = "null_as_default")]
        messages: Vec<RoomMessage>,
        #[serde(default, rename = "ownerCards", deserialize_with = "null_as_default")]
        owner_cards: Vec<RoomOwnerCard>,
        #[serde(default, rename = "workspacePath", alias = "workspace_path")]
        workspace_path: Option<String>,
        #[serde(default, rename = "workspaceLabel", alias = "workspace_label")]
        workspace_label: Option<String>,
    },
    Direct(RoomSummary),
}

impl RoomDetailOrEnvelope {
    fn into_detail(self) -> RoomDetail {
        match self {
            Self::Wrapped {
                mut room,
                scope,
                messages,
                owner_cards,
                workspace_path,
                workspace_label,
            } => {
                room.room_send_scope = scope.or(room.room_send_scope);
                if room.owner_cards.is_empty() && !owner_cards.is_empty() {
                    room.owner_cards = owner_cards;
                }
                if room.workspace_path.is_none() {
                    room.workspace_path = workspace_path;
                }
                if room.workspace_label.is_none() {
                    room.workspace_label = workspace_label;
                }
                let resolved_messages = if messages.is_empty() {
                    room.messages.clone()
                } else {
                    messages
                };
                RoomDetail {
                    room,
                    messages: resolved_messages,
                }
            }
            Self::Direct(room) => {
                let messages = room.messages.clone();
                RoomDetail { room, messages }
            }
        }
    }
}

fn validate_path_segment<'a>(segment: &'a str, field_name: &str) -> Result<&'a str, DeskError> {
    let trimmed = segment.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('/') {
        return Err(DeskError::InvalidConfig(format!(
            "{field_name} must be a non-empty single path segment"
        )));
    }
    Ok(trimmed)
}

fn validate_room_id(room_id: &str) -> Result<&str, DeskError> {
    validate_path_segment(room_id, "room_id")
}

#[derive(PartialEq, Eq)]
pub enum RoomExecutionStatus {
    Accepted,
    Resumable(String),
    Reserved,
    Unknown,
}

impl RoomExecutionStatus {
    fn parse(value: Value, resume: bool) -> Result<Self, DeskError> {
        match value["status"].as_str() {
            Some("accepted") => Ok(Self::Accepted),
            _ if resume => Ok(Self::Unknown),
            Some("reserved") => Ok(Self::Reserved),
            Some("resumable") => value["resumeToken"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(|s| Self::Resumable(s.to_owned()))
                .ok_or_else(|| DeskError::Protocol("실행 정보가 누락됐어요.".into())),
            _ => Ok(Self::Unknown),
        }
    }
}

impl DeskClient {
    pub(crate) fn build_room_url(
        &self,
        prefix: &str,
        room_id: Option<&str>,
        tail: &[&str],
    ) -> Result<Url, DeskError> {
        let mut url = self.config().http_url(prefix)?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?;
            if let Some(id) = room_id {
                segs.push(validate_room_id(id)?);
            }
            for part in tail {
                segs.push(part);
            }
        }
        Ok(url)
    }

    async fn send_room_request<T: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        room_id: Option<&str>,
        tail: &[&str],
        bot_id_query: Option<&str>,
        body: Option<&Value>,
    ) -> Result<T, DeskError> {
        for (ix, prefix) in ["api/rooms", "api/bots/rooms"].into_iter().enumerate() {
            let mut url = self.build_room_url(prefix, room_id, tail)?;
            if let Some(bid) = bot_id_query.map(str::trim).filter(|s| !s.is_empty()) {
                url.query_pairs_mut().append_pair("botId", bid);
            }
            let mut builder = self.authorized_request(method.clone(), url)?;
            if let Some(payload) = body {
                builder = builder.json(payload);
            }
            let response = builder
                .send()
                .await
                .map_err(|err| DeskError::Transport(err.to_string()))?;
            if response.status().as_u16() == 404 && ix == 0 {
                continue;
            }
            return decode_json_response(response).await;
        }
        unreachable!("loop returns on final fallback attempt")
    }

    /// Calls `GET /api/rooms` (falling back to `/api/bots/rooms` on 404).
    pub async fn list_rooms(&self, bot_id: Option<&str>) -> Result<Vec<RoomSummary>, DeskError> {
        let env: RoomsListEnvelope = self
            .send_room_request(Method::GET, None, &[], bot_id, None)
            .await?;
        if !env.rooms.is_empty() {
            Ok(env.rooms)
        } else {
            Ok(env.items)
        }
    }

    /// Calls `POST /api/rooms` to create a bounded multi-bot room.
    pub async fn create_room(&self, req: &CreateRoomRequest) -> Result<RoomSummary, DeskError> {
        if req.name.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "create_room requires a non-empty room name".to_string(),
            ));
        }
        let body = serde_json::to_value(req).map_err(|err| {
            DeskError::InvalidConfig(format!("invalid create_room payload: {err}"))
        })?;
        let env: RoomOrEnvelope = self
            .send_room_request(Method::POST, None, &[], None, Some(&body))
            .await?;
        Ok(env.into_room())
    }

    pub async fn get_room_with_progress(
        &self,
        room_id: &str,
    ) -> Result<(RoomDetail, Option<RoomReplyProgress>), DeskError> {
        let raw: Value = self
            .send_room_request(Method::GET, Some(room_id), &[], None, None)
            .await?;
        let detail = serde_json::from_value::<RoomDetailOrEnvelope>(raw.clone())?.into_detail();
        if detail.room.room_id != room_id {
            return Err(DeskError::Protocol("room id mismatch".into()));
        }
        let Some(current) = RoomReplyProgress::from_detail(
            raw.get("room").unwrap_or(&raw),
            detail.room.active_chain_id.as_deref(),
        ) else {
            return Ok((detail, None));
        };
        let chain = &current.chain_id;
        let progress =
            RoomReplyProgress::optional_read(self.read_room_reply_progress(room_id, chain).await)?;
        Ok((detail, progress))
    }

    async fn read_room_reply_progress(
        &self,
        room_id: &str,
        chain: &str,
    ) -> Result<Option<RoomReplyProgress>, DeskError> {
        let url = self.build_room_url(
            "api/bots/rooms",
            Some(room_id),
            &["chains", chain, "reply-progress"],
        )?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let value: Value = decode_json_response(response).await?;
        Ok(RoomReplyProgress::from_chain(&value, chain))
    }

    /// Calls `GET /api/rooms/:roomId`.
    pub async fn get_room(&self, room_id: &str) -> Result<RoomDetail, DeskError> {
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::GET, Some(room_id), &[], None, None)
            .await?;
        Ok(env.into_detail())
    }

    /// Calls `GET /api/bots/rooms/:roomId/messages?limit=&beforeSeq=` (falling back to `/api/rooms` on 404).
    pub async fn list_room_messages_page(
        &self,
        room_id: &str,
        before_seq: Option<&str>,
        limit: usize,
    ) -> Result<RoomMessagesPage, DeskError> {
        let clamped_limit = if limit == 0 { 40 } else { limit.clamp(1, 100) };
        let validated_cursor = match before_seq.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(validate_decimal_cursor(raw)?),
            None => None,
        };
        let limit_str = clamped_limit.to_string();
        for (ix, prefix) in ["api/bots/rooms", "api/rooms"].into_iter().enumerate() {
            let mut url = self.build_room_url(prefix, Some(room_id), &["messages"])?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair("limit", &limit_str);
                if let Some(cursor) = validated_cursor.as_deref() {
                    pairs.append_pair("beforeSeq", cursor);
                }
            }
            let response = self
                .authorized_request(Method::GET, url)?
                .send()
                .await
                .map_err(|err| DeskError::Transport(err.to_string()))?;
            if response.status().as_u16() == 404 && ix == 0 {
                continue;
            }
            return decode_json_response(response).await;
        }
        unreachable!("loop returns on final fallback attempt")
    }

    /// Calls `POST /api/rooms/:roomId/messages`.
    pub async fn send_room_message(
        &self,
        room_id: &str,
        req: &SendRoomMessageRequest,
        client_message_id: &str,
        room_send_scope: &str,
    ) -> Result<RoomDetail, DeskError> {
        if client_message_id.is_empty() || room_send_scope.is_empty() {
            return Err(DeskError::InvalidConfig(
                "그룹 전송 식별자가 없습니다.".to_string(),
            ));
        }
        if req.content.trim().is_empty() && req.attachments.is_empty() {
            return Err(DeskError::InvalidConfig(
                "send_room_message requires non-empty content or attachments".to_string(),
            ));
        }
        let mut body = serde_json::to_value(req).map_err(|err| {
            DeskError::InvalidConfig(format!("invalid send_room_message payload: {err}"))
        })?;
        body["clientMessageId"] = Value::String(client_message_id.to_owned());
        body["roomSendScope"] = Value::String(room_send_scope.to_owned());
        let env: RoomDetailOrEnvelope = self
            .send_room_request(
                Method::POST,
                Some(room_id),
                &["messages"],
                None,
                Some(&body),
            )
            .await?;
        let mut detail = env.into_detail();
        if detail.room.room_id != room_id {
            return Err(DeskError::Protocol(
                "그룹 전송 응답의 대화방이 다릅니다.".to_string(),
            ));
        }
        detail.room.room_send_scope = Some(room_send_scope.to_owned());
        Ok(detail)
    }

    pub async fn room_execution_status(
        &self,
        room_id: &str,
        scope: &str,
        client_message_id: &str,
        resume_token: Option<&str>,
    ) -> Result<RoomExecutionStatus, DeskError> {
        if scope.trim().is_empty()
            || room_id.trim().is_empty()
            || client_message_id.trim().is_empty()
            || client_message_id.len() > 256
            || resume_token.is_some_and(|s| s.trim().is_empty())
        {
            return Err(DeskError::InvalidConfig(
                "그룹 실행 정보가 없습니다.".into(),
            ));
        }
        let mut body =
            serde_json::json!({"roomSendScope":scope, "clientMessageId":client_message_id});
        let action = if let Some(token) = resume_token {
            body["resumeToken"] = Value::String(token.to_owned());
            "resume-delivery"
        } else {
            "delivery-status"
        };
        let url = self.build_room_url("api/bots/rooms", Some(room_id), &[action])?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|e| DeskError::Transport(e.to_string()))?;
        RoomExecutionStatus::parse(
            decode_json_response(response).await?,
            resume_token.is_some(),
        )
    }

    /// Calls `POST /api/rooms/:roomId/advance`.
    pub async fn advance_room(
        &self,
        room_id: &str,
        req: &AdvanceRoomRequest,
    ) -> Result<RoomDetail, DeskError> {
        let body = serde_json::to_value(req).map_err(|err| {
            DeskError::InvalidConfig(format!("invalid advance_room payload: {err}"))
        })?;
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::POST, Some(room_id), &["advance"], None, Some(&body))
            .await?;
        Ok(env.into_detail())
    }

    /// Calls `PATCH /api/rooms/:roomId`.
    pub async fn update_room(
        &self,
        room_id: &str,
        req: &UpdateRoomRequest,
    ) -> Result<RoomDetail, DeskError> {
        let body = serde_json::to_value(req).map_err(|err| {
            DeskError::InvalidConfig(format!("invalid update_room payload: {err}"))
        })?;
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::PATCH, Some(room_id), &[], None, Some(&body))
            .await?;
        Ok(env.into_detail())
    }

    /// Calls `POST /api/rooms/:roomId/stop`.
    pub async fn stop_room(
        &self,
        room_id: &str,
        reason: Option<&str>,
    ) -> Result<RoomDetail, DeskError> {
        let body = match reason.map(str::trim).filter(|s| !s.is_empty()) {
            Some(r) => serde_json::json!({ "reason": r }),
            None => serde_json::json!({}),
        };
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::POST, Some(room_id), &["stop"], None, Some(&body))
            .await?;
        Ok(env.into_detail())
    }

    /// Calls `POST /api/rooms/:roomId/halt`.
    pub async fn halt_room(
        &self,
        room_id: &str,
        reason: Option<&str>,
    ) -> Result<RoomDetail, DeskError> {
        self.halt_room_target(room_id, reason, None).await
    }

    /// Calls `POST /api/rooms/:roomId/halt` with optional `reason` and per-bot `botId`.
    pub async fn halt_room_target(
        &self,
        room_id: &str,
        reason: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<RoomDetail, DeskError> {
        let mut payload = serde_json::Map::new();
        if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("reason".to_string(), Value::String(r.to_string()));
        }
        if let Some(bid) = bot_id.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("botId".to_string(), Value::String(bid.to_string()));
        }
        let body = Value::Object(payload);
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::POST, Some(room_id), &["halt"], None, Some(&body))
            .await?;
        Ok(env.into_detail())
    }

    /// Calls `POST /bots/rooms/:roomId/cards/:cardId/commit` to commit or dismiss an owner card.
    pub async fn commit_room_card(
        &self,
        room_id: &str,
        card_id: &str,
        req: &CommitRoomCardRequest,
    ) -> Result<RoomCardCommitResult, DeskError> {
        let safe_card_id = validate_path_segment(card_id, "card_id")?;
        if RoomActionKind::from_wire(&req.action_kind).is_none() {
            return Err(DeskError::InvalidConfig(format!(
                "unsupported room card action_kind: {}",
                req.action_kind
            )));
        }
        let body = serde_json::to_value(req).map_err(|err| {
            DeskError::InvalidConfig(format!("invalid commit_room_card payload: {err}"))
        })?;
        let raw: Value = self
            .send_room_request(
                Method::POST,
                Some(room_id),
                &["cards", safe_card_id, "commit"],
                None,
                Some(&body),
            )
            .await?;
        Ok(RoomCardCommitResult::from_value(raw))
    }

    pub async fn triangulate_room_card(
        &self,
        room_id: &str,
        card_id: &str,
    ) -> Result<RoomCardTriangulateResult, DeskError> {
        let safe_card_id = validate_path_segment(card_id, "card_id")?;
        let body = serde_json::json!({});
        self.send_room_request(
            Method::POST,
            Some(room_id),
            &["cards", safe_card_id, "triangulate"],
            None,
            Some(&body),
        )
        .await
    }

    /// Calls `POST /api/rooms/:roomId/archive`.
    pub async fn archive_room(&self, room_id: &str) -> Result<(), DeskError> {
        let body = serde_json::json!({});
        let _: Value = self
            .send_room_request(Method::POST, Some(room_id), &["archive"], None, Some(&body))
            .await?;
        Ok(())
    }

    pub async fn summarize_room_chain(
        &self,
        room_id: &str,
        stop_active: bool,
        note: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<RoomChainSummaryResponse, DeskError> {
        let mut body = serde_json::Map::new();
        body.insert("stopActive".to_string(), serde_json::json!(stop_active));
        if let Some(n) = note.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("note".to_string(), serde_json::json!(n));
        }
        if let Some(p) = prompt.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("prompt".to_string(), serde_json::json!(p));
        }
        self.send_room_request(
            Method::POST,
            Some(room_id),
            &["chains"],
            None,
            Some(&Value::Object(body)),
        )
        .await
    }

    pub async fn delete_room_queue_item(
        &self,
        room_id: &str,
        queue_id: &str,
    ) -> Result<Vec<RoomQueueItem>, DeskError> {
        let safe_qid = validate_path_segment(queue_id, "queue_id")?;
        let val: Value = self
            .send_room_request(
                Method::DELETE,
                Some(room_id),
                &["queue", safe_qid],
                None,
                None,
            )
            .await?;
        let items = val
            .get("queue")
            .or_else(|| val.get("items"))
            .cloned()
            .unwrap_or_else(|| serde_json::json!([]));
        serde_json::from_value(items).map_err(DeskError::Decode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_reply_progress_propagates_session_loss_but_keeps_readable_detail_on_missing_evidence() {
        let failure = |status| {
            RoomReplyProgress::optional_read(Err(DeskError::HttpStatus {
                status,
                message: String::new(),
            }))
        };
        assert!(matches!(
            failure(401),
            Err(DeskError::HttpStatus { status: 401, .. })
        ));
        assert!(matches!(
            RoomReplyProgress::optional_read(Err(DeskError::SessionRevoked)),
            Err(DeskError::SessionRevoked)
        ));
        assert!(failure(404).unwrap().is_none());
    }

    #[test]
    fn room_reply_progress_requires_unique_confirmed_pairs_and_matching_chain() {
        use serde_json::json;
        let pair = |question: &str, bot: &str, reply: Option<&str>| {
            json!({
                "originMessageId":question,"recipientId":bot,"executed":true,
                "handedOff":true,"replyMessageId":reply
            })
        };
        let mut response = json!({"chainId":"one","replyProgress":{
            "chainId":"one","complete":false,
            "pairs":[pair("Q1","A",Some("R2")),pair("Q1","B",None),
                     pair("Q2","A",Some("R1")),pair("Q2","B",None)]
        }});
        let parse = |value: &Value| RoomReplyProgress::from_chain(value, "one");
        let partial = parse(&response).unwrap();
        assert_eq!(
            (partial.confirmed(), partial.pairs.len(), partial.complete),
            (2, 4, false)
        );
        assert!(parse(&json!({"chainId":"one"})).is_none());
        for (path, value) in [
            ("/chainId", json!("two")),
            ("/replyProgress/chainId", json!("two")),
            ("/replyProgress/unexpected", json!(true)),
            ("/replyProgress/pairs/0/unexpected", json!(true)),
            ("/replyProgress/pairs/0/recipientId", json!(" B")),
            ("/replyProgress/pairs/0/originMessageId", json!("..")),
            ("/replyProgress/complete", json!(true)),
            ("/replyProgress/pairs/2/originMessageId", json!("Q1")),
            ("/replyProgress/pairs/2/replyMessageId", json!("R2")),
            ("/replyProgress/pairs/2/executed", json!(false)),
        ] {
            let mut invalid = response.clone();
            let (parent, field) = path.rsplit_once('/').unwrap();
            invalid.pointer_mut(parent).unwrap()[field] = value;
            assert!(parse(&invalid).is_none(), "{path}");
        }
        let mut missing = response.clone();
        missing["replyProgress"]["pairs"][1]
            .as_object_mut()
            .unwrap()
            .remove("replyMessageId");
        assert!(parse(&missing).is_none());
        response["replyProgress"]["pairs"][1]["replyMessageId"] = json!("R3");
        response["replyProgress"]["pairs"][3]["replyMessageId"] = json!("R4");
        assert!(!parse(&response).unwrap().complete);
        response["replyProgress"]["complete"] = json!(true);
        let full = parse(&response).unwrap();
        assert_eq!((full.confirmed(), full.complete), (4, true));
        let mut degraded = json!({"chainId":"one","replyProgress":{
            "chainId":"one","complete":false,"settled":true,"result":"partial",
            "answeredCount":1,"skippedCount":1,
            "pairs":[
                {"originMessageId":"Q1","recipientId":"A","outcome":"answered","executed":true,"handedOff":false,"replyMessageId":"R1","resolvedAt":1700000000000_i64},
                {"originMessageId":"Q1","recipientId":"B","outcome":"skipped_quota","executed":false,"handedOff":false,"replyMessageId":null,"retryAfter":"2026-12-30T00:00:00Z","resolvedAt":1700000000100_i64}
            ]
        }});
        let parsed_degraded = parse(&degraded).unwrap();
        assert_eq!(parsed_degraded.settled, Some(true));
        assert_eq!(parsed_degraded.result.as_deref(), Some("partial"));
        assert_eq!(parsed_degraded.answered_count, Some(1));
        assert_eq!(parsed_degraded.skipped_count, Some(1));
        assert_eq!(
            parsed_degraded.pairs[1].outcome.as_deref(),
            Some("skipped_quota")
        );
        assert_eq!(
            parsed_degraded.pairs[1].retry_after.as_deref(),
            Some("2026-12-30T00:00:00Z")
        );
        assert_eq!(parsed_degraded.pairs[1].resolved_at, Some(1700000000100));
        degraded["replyProgress"]["extra"] = json!(1);
        assert!(parse(&degraded).is_none());
    }

    #[test]
    fn room_summary_and_detail_deserialize_both_member_shapes() {
        let raw_flat = r#"{
            "roomId": "room-1",
            "name": "주간 리뷰",
            "mode": "pipeline",
            "state": "HALTED_LOOP",
            "turnOwner": "bot-coder",
            "turnSeq": 4,
            "hopCount": 3,
            "maxHops": 6,
            "members": ["bot-chief", "bot-coder"],
            "messages": [{
                "messageId": "m-1",
                "roomId": "room-1",
                "senderBotId": "bot-chief",
                "senderRole": "assistant",
                "content": "QA 확인 부탁합니다.",
                "hop": 1,
                "handoffTo": "bot-coder",
                "handoffSummary": "코드 변경 확인 요청",
                "inRoomHandoff": true,
                "provider": "codex",
                "model": "gpt-5.4",
                "status": "done"
            }]
        }"#;
        let detail_flat: RoomDetailOrEnvelope =
            serde_json::from_str(raw_flat).expect("parse flat room detail");
        let d = detail_flat.into_detail();
        assert_eq!(d.room.room_id, "room-1");
        assert_eq!(d.room.mode_kind(), RoomMode::Pipeline);
        assert!(d.room.is_halted_loop());
        assert_eq!(d.room.member_bot_ids(), vec!["bot-chief", "bot-coder"]);
        assert_eq!(d.messages.len(), 1);
        assert_eq!(d.messages[0].handoff_to.as_deref(), Some("bot-coder"));
        assert_eq!(
            d.messages[0].handoff_summary.as_deref(),
            Some("코드 변경 확인 요청")
        );
        assert_eq!(d.messages[0].provider.as_deref(), Some("codex"));
        assert_eq!(d.messages[0].model.as_deref(), Some("gpt-5.4"));
        assert_eq!(d.messages[0].status.as_deref(), Some("done"));

        let raw_wrapped = r#"{
            "room": {
                "roomId": "room-2",
                "name": "스탠드업",
                "mode": "standup",
                "state": "ACTIVE",
                "members": [{"botId": "bot-a", "ordinal": 0}, {"botId": "bot-b", "ordinal": 1}],
                "standupNextIndex": 1
            },
            "messages": []
        }"#;
        let detail_wrapped: RoomDetailOrEnvelope =
            serde_json::from_str(raw_wrapped).expect("parse wrapped room detail");
        let w = detail_wrapped.into_detail();
        assert_eq!(w.room.mode_kind(), RoomMode::Standup);
        assert_eq!(w.room.member_bot_ids(), vec!["bot-a", "bot-b"]);
        assert_eq!(w.room.standup_next_index, 1);
    }

    #[test]
    fn unknown_room_mode_is_preserved_without_coercion() {
        let parsed = RoomMode::from_wire("debate_ring");
        assert_eq!(parsed, RoomMode::Unknown("debate_ring".to_string()));
        assert_eq!(parsed.as_str(), "debate_ring");

        let json_val = serde_json::to_value(&parsed).expect("serialize unknown mode");
        assert_eq!(json_val, serde_json::json!("debate_ring"));
        let roundtrip: RoomMode =
            serde_json::from_value(json_val).expect("deserialize unknown mode");
        assert_eq!(roundtrip, parsed);
    }

    #[test]
    fn room_message_and_summary_accept_canonical_and_legacy_wire_aliases() {
        let raw = r#"{
            "roomId": "room-legacy",
            "name": "호환성",
            "mode": "coordinator",
            "state": "HALTED_LOOP",
            "haltedReason": "duplicate edge",
            "starterPrompt": "초기 안건",
            "members": ["bot-1"],
            "messages": [{
                "msgId": "m-legacy-1",
                "roomId": "room-legacy",
                "originClass": "owner",
                "authorRef": "owner",
                "bodyText": "안녕하세요",
                "seqOrder": 2,
                "toolEvents": [{"kind": "tool", "name": "Read", "detail": "src/main.rs"}]
            }]
        }"#;
        let detail: RoomDetailOrEnvelope = serde_json::from_str(raw).expect("parse legacy aliases");
        let d = detail.into_detail();
        assert_eq!(d.room.halt_reason.as_deref(), Some("duplicate edge"));
        assert_eq!(d.room.starter_prompt.as_deref(), Some("초기 안건"));
        assert_eq!(d.messages[0].message_id, "m-legacy-1");
        assert_eq!(d.messages[0].content, "안녕하세요");
        assert_eq!(d.messages[0].turn_seq, Some(2));
        assert_eq!(d.messages[0].tool_events.len(), 1);
        assert!(d.messages[0].is_user_sender());
    }

    #[test]
    fn room_detail_accepts_simultaneous_canonical_and_legacy_keys() {
        let raw = r#"{
            "room": {
                "roomId": "room-dual",
                "name": "Dual Keys",
                "mode": "standup",
                "state": "COMPLETED",
                "hopCount": 2,
                "hops": 2,
                "maxHops": 6,
                "standupNextIndex": 3,
                "haltReason": null,
                "haltedReason": null,
                "members": ["bot-1", "bot-2"],
                "messages": [{
                    "messageId": "m-1",
                    "msgId": "m-1",
                    "roomId": "room-dual",
                    "senderRole": "user",
                    "originClass": "owner",
                    "senderBotId": null,
                    "authorRef": "owner",
                    "content": "hello",
                    "bodyText": "hello",
                    "hop": null,
                    "turnSeq": 1,
                    "seqOrder": 1,
                    "status": null,
                    "toolEvents": []
                }]
            }
        }"#;
        let detail: RoomDetailOrEnvelope =
            serde_json::from_str(raw).expect("parse dual canonical+legacy keys");
        let d = detail.into_detail();
        assert_eq!(d.room.room_id, "room-dual");
        assert_eq!(d.room.hop_count, 2);
        assert_eq!(d.messages.len(), 1);
        assert_eq!(d.messages[0].message_id, "m-1");
        assert_eq!(d.messages[0].content, "hello");
        assert!(d.messages[0].is_user_sender());
    }

    #[test]
    fn room_owner_cards_and_token_budget_decode_with_backward_compatibility() {
        let raw = r#"{
            "roomId": "room-ux-1",
            "name": "신사업 검토",
            "mode": "pipeline",
            "state": "AWAITING_OWNER",
            "hopCount": 2,
            "maxHops": 6,
            "activeChainTokensUsed": 14200,
            "activeChainTokenBudget": 40000,
            "members": ["bot-research", "bot-pm"],
            "ownerCards": [
                {
                    "cardId": "card-ask-1",
                    "kind": "ask_owner",
                    "roomId": "room-ux-1",
                    "chainId": "chain-1",
                    "reason": "owner_clarification",
                    "botId": "bot-research",
                    "prompt": "국내 B2B와 글로벌 중 어느 시장부터 조사할까요?",
                    "createdAt": 1764680000000,
                    "seqOrder": 1
                },
                {
                    "cardId": "card-act-2",
                    "kind": "action_proposal",
                    "roomId": "room-ux-1",
                    "chainId": "chain-1",
                    "reason": "next_step",
                    "botId": "bot-pm",
                    "prompt": "조사 결과를 바탕으로 다음 작업을 선택하세요.",
                    "status": "pending",
                    "optionsJson": "[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"시장조사 문서 저장\",\"description\":\"마크다운 보고서 저장\"},{\"optionId\":\"opt-2\",\"actionKind\":\"start_coding_new_branch\",\"params\":{\"branch\":\"feat/mvp\"}},{\"optionId\":\"opt-3\",\"actionKind\":\"unknown_spoofed_action\",\"label\":\"위험\"}]",
                    "expiresAt": 1764690000000,
                    "createdAt": 1764680005000,
                    "seqOrder": 2
                },
                {
                    "cardId": "card-act-3",
                    "kind": "action_proposal",
                    "roomId": "room-ux-1",
                    "chainId": "chain-1",
                    "reason": "next_step",
                    "botId": "bot-pm",
                    "prompt": "완료된 제안",
                    "status": "committed",
                    "committedAction": "save_research_artifact",
                    "committedRef": "docs/research/mvp.md",
                    "seqOrder": 3
                }
            ],
            "messages": []
        }"#;
        let detail: RoomDetailOrEnvelope =
            serde_json::from_str(raw).expect("parse room with ownerCards");
        let d = detail.into_detail();
        assert!(d.room.is_awaiting_owner());
        assert_eq!(d.room.active_chain_tokens_used, Some(14200));
        assert_eq!(d.room.active_chain_token_budget, Some(40000));
        assert_eq!(d.room.owner_cards.len(), 3);

        let ask = &d.room.owner_cards[0];
        assert_eq!(ask.kind, "ask_owner");
        assert_eq!(ask.effective_status(), RoomOwnerCardStatus::Pending);
        assert!(ask.is_pending());

        let proposal = &d.room.owner_cards[1];
        assert_eq!(proposal.kind, "action_proposal");
        assert!(!proposal.is_expired_at(1764685000000));
        assert!(proposal.is_expired_at(1764690000000));
        let opts = proposal.parsed_action_options();
        assert_eq!(opts.len(), 2);
        assert_eq!(opts[0].action_kind, "save_research_artifact");
        assert_eq!(opts[0].label, "시장조사 문서 저장");
        assert_eq!(opts[1].action_kind, "start_coding_new_branch");
        assert_eq!(opts[1].label, "기존 프로젝트 새 브랜치로 코딩 시작");

        let committed = &d.room.owner_cards[2];
        assert_eq!(committed.effective_status(), RoomOwnerCardStatus::Committed);
        assert!(!committed.is_pending());
        assert_eq!(
            committed.committed_ref.as_deref(),
            Some("docs/research/mvp.md")
        );
    }

    #[test]
    fn send_room_message_serializes_send_mode_and_resume_only_when_present() {
        let minimal = SendRoomMessageRequest {
            content: "계속 진행".to_string(),
            ..Default::default()
        };
        let min_val = serde_json::to_value(&minimal).expect("serialize minimal");
        assert!(min_val.get("sendMode").is_none());
        assert!(min_val.get("resume").is_none());

        let full = SendRoomMessageRequest {
            content: "새 방향으로".to_string(),
            sender_bot_id: None,
            turn_seq: Some(3),
            send_mode: Some(RoomSendMode::StopAndSend),
            resume: Some(true),
            deep_drill: Some(true),
            reply_target: Some(RoomReplyTarget::Bot {
                bot_id: "bot-coder".to_string(),
            }),
            attachments: Vec::new(),
        };
        let full_val = serde_json::to_value(&full).expect("serialize full");
        assert_eq!(full_val["sendMode"], "stop_and_send");
        assert_eq!(full_val["resume"], true);
        assert_eq!(full_val["turnSeq"], 3);
        assert_eq!(full_val["deepDrill"], true);
        assert_eq!(
            full_val["replyTarget"],
            serde_json::json!({ "mode": "bot", "botId": "bot-coder" })
        );
        assert!(full_val.get("attachments").is_none());

        let steer = SendRoomMessageRequest {
            content: "이 점도 반영".to_string(),
            sender_bot_id: None,
            turn_seq: None,
            send_mode: Some(RoomSendMode::Steer),
            resume: None,
            deep_drill: None,
            reply_target: Some(RoomReplyTarget::All),
            attachments: vec![MessageAttachment::Image {
                media_type: "image/png".to_string(),
                source: crate::sessions::ImageAttachmentSource::Base64 {
                    data: "iVBORw0KGgo=".to_string(),
                },
                name: Some("clip.png".to_string()),
            }],
        };
        assert!(min_val.get("deepDrill").is_none());
        assert!(min_val.get("replyTarget").is_none());
        let steer_val = serde_json::to_value(&steer).expect("steer");
        assert_eq!(steer_val["sendMode"], "steer");
        assert_eq!(
            steer_val["replyTarget"],
            serde_json::json!({ "mode": "all" })
        );
        assert_eq!(steer_val["attachments"][0]["type"], "image");
        assert_eq!(steer_val["attachments"][0]["mediaType"], "image/png");
        assert_eq!(
            steer_val["attachments"][0]["source"]["data"],
            "iVBORw0KGgo="
        );
    }

    #[test]
    fn commit_room_card_result_decodes_card_ref_and_room_detail() {
        let raw = serde_json::json!({
            "committedAction": "start_coding_new_branch",
            "committedRef": "feat/room-ux",
            "prefill": { "projectId": "proj-1", "branch": "feat/room-ux" },
            "card": {
                "cardId": "card-1",
                "kind": "action_proposal",
                "roomId": "room-1",
                "chainId": "chain-1",
                "reason": "next_step",
                "status": "committed",
                "committedAction": "start_coding_new_branch",
                "committedRef": "feat/room-ux",
                "seqOrder": 1
            },
            "room": {
                "roomId": "room-1",
                "name": "기능 위원회",
                "mode": "pipeline",
                "state": "COMPLETED",
                "members": ["bot-1"],
                "messages": []
            }
        });
        let parsed = RoomCardCommitResult::from_value(raw);
        assert_eq!(
            parsed.committed_action.as_deref(),
            Some("start_coding_new_branch")
        );
        assert_eq!(parsed.committed_ref.as_deref(), Some("feat/room-ux"));
        assert!(parsed.prefill.is_some());
        assert_eq!(
            parsed.card.as_ref().map(|c| c.effective_status()),
            Some(RoomOwnerCardStatus::Committed)
        );
        assert_eq!(
            parsed.detail.as_ref().map(|d| d.room.room_id.as_str()),
            Some("room-1")
        );

        let server_envelope = serde_json::json!({
            "ok": true,
            "provenance": "user",
            "card": {
                "cardId": "card-2",
                "kind": "action_proposal",
                "roomId": "room-1",
                "chainId": "chain-1",
                "reason": "next_step",
                "status": "committed",
                "committedAction": "continue_with_bot",
                "committedRef": "bot:bot-research",
                "seqOrder": 2
            },
            "room": {
                "roomId": "room-1",
                "name": "기능 위원회",
                "mode": "pipeline",
                "state": "COMPLETED",
                "members": ["bot-research"],
                "messages": []
            },
            "execution": {
                "actionKind": "continue_with_bot",
                "provenance": "user",
                "prefill": {
                    "botId": "bot-research",
                    "prompt": "후속 분석 진행"
                }
            }
        });
        let server_parsed = RoomCardCommitResult::from_value(server_envelope);
        assert_eq!(
            server_parsed.committed_action.as_deref(),
            Some("continue_with_bot")
        );
        assert_eq!(
            server_parsed.committed_ref.as_deref(),
            Some("bot:bot-research")
        );
        assert_eq!(
            server_parsed
                .prefill
                .as_ref()
                .and_then(|p| p.get("botId"))
                .and_then(Value::as_str),
            Some("bot-research")
        );

        let artifact_envelope = serde_json::json!({
            "ok": true,
            "provenance": "user",
            "execution": {
                "actionKind": "save_research_artifact",
                "provenance": "user",
                "artifactPath": "docs/research/q4.md"
            }
        });
        let artifact_parsed = RoomCardCommitResult::from_value(artifact_envelope);
        assert_eq!(
            artifact_parsed.committed_action.as_deref(),
            Some("save_research_artifact")
        );
        assert_eq!(
            artifact_parsed.committed_ref.as_deref(),
            Some("docs/research/q4.md")
        );
    }

    #[test]
    fn decodes_room_messages_page_string_and_integer_cursors_and_merges_prepended_rows() {
        let page_str: RoomMessagesPage = serde_json::from_value(serde_json::json!({
            "messages": [
                { "messageId": "m-1", "roomId": "r1", "senderRole": "user", "content": "첫 질문", "seqOrder": 1 },
                { "messageId": "m-2", "roomId": "r1", "senderRole": "assistant", "content": "응답", "seqOrder": 2 }
            ],
            "hasMore": true,
            "nextBeforeSeq": "1",
            "totalCount": 52
        }))
        .expect("decode string cursor page");
        assert!(page_str.has_more);
        assert_eq!(page_str.next_before_seq.as_deref(), Some("1"));
        assert_eq!(page_str.total_count, Some(52));

        let page_int: RoomMessagesPage = serde_json::from_value(serde_json::json!({
            "items": [],
            "hasMoreBefore": true,
            "oldestSeq": 42
        }))
        .expect("decode integer cursor page");
        assert!(page_int.has_more);
        assert_eq!(page_int.next_before_seq.as_deref(), Some("42"));

        let existing = vec![
            RoomMessage {
                message_id: "m-3".to_string(),
                room_id: "r1".to_string(),
                sender_role: "user".to_string(),
                content: "세 번째".to_string(),
                seq_order: Some(3),
                ..Default::default()
            },
            RoomMessage {
                message_id: "m-4".to_string(),
                room_id: "r1".to_string(),
                sender_role: "assistant".to_string(),
                content: "네 번째".to_string(),
                seq_order: Some(4),
                ..Default::default()
            },
        ];
        let (merged, prepended) = merge_room_messages_page(&existing, &page_str.messages);
        assert_eq!(prepended, 2);
        let ids: Vec<&str> = merged.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(ids, vec!["m-1", "m-2", "m-3", "m-4"]);

        let (deduped, prepended_again) = merge_room_messages_page(&merged, &page_str.messages);
        assert_eq!(prepended_again, 0);
        assert_eq!(deduped.len(), 4);

        let optimistic = RoomMessage {
            message_id: "m-optimistic".to_string(),
            room_id: "r1".to_string(),
            sender_role: "user".to_string(),
            content: "전송 중".to_string(),
            seq_order: None,
            turn_seq: None,
            ..Default::default()
        };
        let (with_opt, opt_prepended) = merge_room_messages_page(&merged, &[optimistic]);
        assert_eq!(opt_prepended, 0);
        assert_eq!(
            with_opt.last().map(|m| m.message_id.as_str()),
            Some("m-optimistic")
        );
    }

    #[test]
    fn room_workspace_and_message_duration_decode_with_backward_compatibility() {
        let with_meta = r#"{
            "room": {
                "roomId": "room-ws-1",
                "name": "테스트 룸",
                "mode": "pipeline",
                "state": "IDLE",
                "workspacePath": "/tmp/desk-workspaces/rooms/room-ws-1",
                "workspaceLabel": "테스트",
                "members": ["bot-1", "bot-2"]
            },
            "messages": [
                {
                    "messageId": "m-dur-1",
                    "roomId": "room-ws-1",
                    "senderBotId": "bot-1",
                    "senderRole": "assistant",
                    "content": "검토 완료",
                    "durationMs": 3420
                },
                {
                    "messageId": "m-dur-2",
                    "roomId": "room-ws-1",
                    "senderBotId": "bot-2",
                    "senderRole": "assistant",
                    "content": "이전 서버 응답"
                }
            ]
        }"#;
        let parsed: RoomDetailOrEnvelope =
            serde_json::from_str(with_meta).expect("parse room workspace and duration");
        let detail = parsed.into_detail();
        assert_eq!(
            detail.room.workspace_path.as_deref(),
            Some("/tmp/desk-workspaces/rooms/room-ws-1")
        );
        assert_eq!(detail.room.workspace_label.as_deref(), Some("테스트"));
        assert_eq!(
            detail.room.effective_workspace_label().as_deref(),
            Some("테스트")
        );
        assert_eq!(detail.messages[0].duration_ms, Some(3420));
        assert_eq!(detail.messages[1].duration_ms, None);

        let path_only = r#"{
            "roomId": "room-ws-2",
            "name": "경로만 있음",
            "mode": "pipeline",
            "state": "IDLE",
            "workspacePath": "/Users/dev/workspaces/rooms/design-sprint",
            "members": ["bot-1"]
        }"#;
        let summary: RoomSummary =
            serde_json::from_str(path_only).expect("parse path-only summary");
        assert_eq!(summary.workspace_label, None);
        assert_eq!(
            summary.effective_workspace_label().as_deref(),
            Some("design-sprint")
        );

        let legacy_no_ws = r#"{
            "roomId": "room-ws-3",
            "name": "레거시",
            "mode": "pipeline",
            "state": "IDLE",
            "members": ["bot-1"]
        }"#;
        let legacy: RoomSummary = serde_json::from_str(legacy_no_ws).expect("parse legacy summary");
        assert_eq!(legacy.workspace_path, None);
        assert_eq!(legacy.workspace_label, None);
        assert_eq!(legacy.effective_workspace_label(), None);
    }

    #[test]
    fn commit_room_card_result_decodes_af_delegation_and_prefill_fallback() {
        let delegated_raw = serde_json::json!({
            "ok": true,
            "delegated": true,
            "afRunId": "run-abc-123",
            "execution": {
                "actionKind": "start_coding_new_branch",
                "delegated": true,
                "afRunId": "run-abc-123",
                "prefill": {
                    "projectId": "proj-1",
                    "branchName": "feat/room-card",
                    "task": "그룹 룸 카드 연결"
                }
            }
        });
        let delegated = RoomCardCommitResult::from_value(delegated_raw);
        assert_eq!(delegated.delegated, Some(true));
        assert_eq!(delegated.af_run_id.as_deref(), Some("run-abc-123"));
        assert_eq!(
            delegated.committed_action.as_deref(),
            Some("start_coding_new_branch")
        );

        let fallback_raw = serde_json::json!({
            "ok": true,
            "execution": {
                "actionKind": "start_coding_new_branch",
                "delegated": false,
                "reason": "af 바이너리를 찾을 수 없어 초안으로 전환했습니다.",
                "prefill": {
                    "projectId": "proj-1",
                    "branchName": "feat/fallback-branch",
                    "task": "브랜치 작업 초안"
                }
            }
        });
        let fallback = RoomCardCommitResult::from_value(fallback_raw);
        assert_eq!(fallback.delegated, Some(false));
        assert_eq!(fallback.af_run_id, None);
        assert_eq!(
            fallback.message.as_deref(),
            Some("af 바이너리를 찾을 수 없어 초안으로 전환했습니다.")
        );
        assert_eq!(
            fallback
                .prefill
                .as_ref()
                .and_then(|v| v.get("branchName"))
                .and_then(Value::as_str),
            Some("feat/fallback-branch")
        );
    }

    #[test]
    fn duplicate_option_ids_preserve_first_wins_and_envelope_classifies_legacy_cases() {
        let dup_card: RoomOwnerCard = serde_json::from_value(serde_json::json!({
            "cardId": "card-dup",
            "kind": "action_proposal",
            "roomId": "room-1",
            "reason": "dup",
            "status": "pending",
            "optionsJson": serde_json::to_string(&serde_json::json!([
                {
                    "optionId": "dup",
                    "actionKind": "start_coding_new_branch",
                    "label": "첫째",
                    "pros": [{ "text": "첫째 장점", "evidence": [{ "kind": "file_line", "path": "src/a.rs", "line": 1 }] }]
                },
                {
                    "optionId": "dup",
                    "actionKind": "save_research_artifact",
                    "label": "둘째",
                    "cons": [{ "text": "둘째 단점", "evidence": [{ "kind": "file_line", "path": "src/b.rs", "line": 2 }] }]
                }
            ])).expect("opts"),
            "evidenceJson": "{}"
        }))
        .expect("dup card");
        let claims = dup_card.parsed_option_claims();
        assert_eq!(claims["dup"].pros.len(), 1);
        assert_eq!(claims["dup"].pros[0].text, "첫째 장점");
        assert!(claims["dup"].cons.is_empty());

        let mk_env = |ev_json: Value| -> RoomCardEvidenceState {
            let card: RoomOwnerCard = serde_json::from_value(serde_json::json!({
                "cardId": "card-env",
                "kind": "action_proposal",
                "roomId": "room-1",
                "reason": "env",
                "status": "pending",
                "optionsJson": r#"[{"optionId":"opt-1","actionKind":"dismiss","label":"닫기"}]"#,
                "evidenceJson": ev_json
            }))
            .expect("env card");
            card.evidence_state()
        };
        assert_eq!(
            mk_env(serde_json::json!("{}")),
            RoomCardEvidenceState::MissingEvidence
        );
        assert_eq!(mk_env(Value::Null), RoomCardEvidenceState::Legacy);
        assert_eq!(
            mk_env(serde_json::json!("   ")),
            RoomCardEvidenceState::Legacy
        );
        assert_eq!(
            mk_env(serde_json::json!("{broken")),
            RoomCardEvidenceState::Legacy
        );
        assert_eq!(
            mk_env(serde_json::json!(r#"{"futureFeature":true}"#)),
            RoomCardEvidenceState::Legacy
        );
        assert_eq!(
            mk_env(serde_json::json!(
                r#"{"triangulation":{"mode":"off","outcome":"agree"}}"#
            )),
            RoomCardEvidenceState::Legacy
        );
        assert_eq!(
            mk_env(serde_json::json!(
                r#"{"triangulation":{"mode":"AUTO","outcome":"agree"}}"#
            )),
            RoomCardEvidenceState::Legacy
        );
        assert_eq!(
            mk_env(serde_json::json!(
                r#"{"triangulation":{"mode":"auto","outcome":" agree "}}"#
            )),
            RoomCardEvidenceState::Legacy
        );
        assert_eq!(
            mk_env(serde_json::json!(
                r#"{"triangulation":{"mode":"auto","outcome":"agree"}}"#
            )),
            RoomCardEvidenceState::Present
        );
    }

    #[test]
    fn room_summary_queue_and_pass_deserialize_roundtrip() {
        assert_eq!(RoomSendMode::Queue.as_str(), "queue");
        let summary: RoomSummary = serde_json::from_value(serde_json::json!({
            "roomId": "room-q-1",
            "name": "Queue Test",
            "mode": "pipeline",
            "state": "TURN_ACTIVE",
            "passCount": 2,
            "queuedCount": 1,
            "queuedMessages": [{
                "queueId": "rq_1",
                "content": "Next topic",
                "deepDrill": true,
                "createdAt": 12345
            }],
            "messages": [
                {
                    "messageId": "m-pass",
                    "roomId": "room-q-1",
                    "senderBotId": "bot-a",
                    "senderRole": "assistant",
                    "content": "covered",
                    "status": "passed"
                },
                {
                    "messageId": "m-sum",
                    "roomId": "room-q-1",
                    "senderRole": "summary",
                    "content": "[이전 체인 요약]",
                    "status": "summary"
                }
            ]
        }))
        .expect("deserialize room summary with queue and pass");
        assert_eq!(summary.pass_count, 2);
        assert_eq!(summary.queued_count, 1);
        assert_eq!(summary.queued_messages.len(), 1);
        assert_eq!(summary.queued_messages[0].id, "rq_1");
        assert!(summary.queued_messages[0].deep_drill);
        assert!(summary.messages[0].is_pass());
        assert!(summary.messages[1].is_chain_summary());

        let chain_resp: RoomChainSummaryResponse = serde_json::from_value(serde_json::json!({
            "ok": true,
            "previousChainId": "chain_old",
            "newChainId": "chain_new",
            "summary": "요약 내용"
        }))
        .expect("deserialize chain summary response");
        assert!(chain_resp.ok);
        assert_eq!(chain_resp.active_chain_id, "chain_new");
        assert_eq!(chain_resp.previous_chain_id.as_deref(), Some("chain_old"));
    }

    #[test]
    fn room_message_decodes_simultaneous_duration_ms_and_elapsed_ms_fields() {
        let envelope_json = serde_json::json!({
            "room": {
                "roomId": "room-dual-ms",
                "name": "Dual Duration Test",
                "mode": "pipeline",
                "state": "IDLE",
                "activeChainId": "chain-1",
                "passCount": 0,
                "queuedCount": 0,
                "queuedMessages": [],
                "messages": []
            },
            "messages": [
                {
                    "messageId": "msg-bot-1",
                    "roomId": "room-dual-ms",
                    "senderBotId": "bot-a",
                    "senderRole": "assistant",
                    "content": "FRESH_CHAIN_STARTED_OK",
                    "durationMs": 20,
                    "elapsedMs": 20
                },
                {
                    "messageId": "msg-bot-2",
                    "roomId": "room-dual-ms",
                    "senderBotId": "bot-b",
                    "senderRole": "assistant",
                    "content": "fallback elapsedMs only",
                    "elapsedMs": 45
                },
                {
                    "messageId": "msg-bot-3",
                    "roomId": "room-dual-ms",
                    "senderBotId": "bot-c",
                    "senderRole": "assistant",
                    "content": "snake dual fields",
                    "duration_ms": 77,
                    "elapsed_ms": 77
                }
            ]
        });

        let parsed: RoomDetailOrEnvelope = serde_json::from_value(envelope_json)
            .expect("decode envelope with both durationMs and elapsedMs");
        let detail = parsed.into_detail();
        assert_eq!(detail.messages.len(), 3);
        assert_eq!(detail.messages[0].duration_ms, Some(20));
        assert_eq!(detail.messages[1].duration_ms, Some(45));
        assert_eq!(detail.messages[2].duration_ms, Some(77));
    }
}

#[cfg(test)]
mod held_message_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_sender_correction_can_show_the_execution_action() {
        for (reason, id, expected) in [
            ("sender_corrected", "m", Some("m")),
            ("sender_corrected", " ", None),
            ("other", "m", None),
        ] {
            let msg: RoomMessage = serde_json::from_value(json!({
                "executionHold":{"reason":reason, "clientMessageId":id}
            }))
            .unwrap();
            assert_eq!(msg.held_client_message_id.as_deref(), expected);
            assert!(
                serde_json::to_value(msg)
                    .unwrap()
                    .get("executionHold")
                    .is_none()
            );
        }
    }

    #[test]
    fn resume_requires_both_status_and_a_nonempty_token() {
        for status in ["resumable", "reserved", "unknown"] {
            assert!(matches!(
                RoomExecutionStatus::parse(json!({"status":status,"resumeToken":"new"}), true),
                Ok(RoomExecutionStatus::Unknown)
            ));
        }
        assert!(matches!(
            RoomExecutionStatus::parse(json!({"status":"unknown"}), false),
            Ok(RoomExecutionStatus::Unknown)
        ));
        for token in [json!(null), json!(""), json!(" ")] {
            assert!(
                RoomExecutionStatus::parse(
                    json!({"status":"resumable","resumeToken":token}),
                    false
                )
                .is_err()
            );
        }
        assert!(
            matches!(RoomExecutionStatus::parse(json!({"status":"resumable","resumeToken":"t"}), false), Ok(RoomExecutionStatus::Resumable(t)) if t=="t")
        );
        assert!(matches!(
            RoomExecutionStatus::parse(json!({"status":"reserved","resumeToken":"t"}), false),
            Ok(RoomExecutionStatus::Reserved)
        ));
        assert!(matches!(
            RoomExecutionStatus::parse(json!({"status":"accepted"}), false),
            Ok(RoomExecutionStatus::Accepted)
        ));
    }
}
