use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use url::Url;

use crate::bots::null_as_default;
use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::qa::QaRequest;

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

/// Message or handoff turn entry recorded in a group room transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMessage {
    #[serde(default, alias = "id", alias = "msgId", deserialize_with = "null_as_default")]
    pub message_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub room_id: String,
    #[serde(default, alias = "botId", alias = "senderId", alias = "authorRef")]
    pub sender_bot_id: Option<String>,
    #[serde(
        default,
        alias = "role",
        alias = "originClass",
        deserialize_with = "null_as_default"
    )]
    pub sender_role: String,
    #[serde(default, alias = "bodyText", deserialize_with = "null_as_default")]
    pub content: String,
    #[serde(default, alias = "hopIndex")]
    pub hop: Option<u32>,
    #[serde(default, alias = "seqOrder")]
    pub turn_seq: Option<i64>,
    #[serde(default)]
    pub handoff_to: Option<String>,
    #[serde(default)]
    pub handoff_summary: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub in_room_handoff: bool,
    #[serde(default)]
    pub qa_request_id: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, alias = "toolCalls", deserialize_with = "null_as_default")]
    pub tool_events: Vec<Value>,
    #[serde(default)]
    pub created_at: Option<Value>,
}

impl RoomMessage {
    /// Returns `true` when this message was sent by the user/owner.
    pub fn is_user_sender(&self) -> bool {
        matches!(
            self.sender_role.trim().to_ascii_lowercase().as_str(),
            "user" | "owner"
        )
    }
}

/// Bounded multi-bot room summary and runtime state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSummary {
    pub room_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub mode: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default)]
    pub coordinator_bot_id: Option<String>,
    #[serde(default)]
    pub turn_owner: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub turn_seq: i64,
    #[serde(default, alias = "hops", deserialize_with = "null_as_default")]
    pub hop_count: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub max_hops: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub standup_next_index: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub policy_epoch: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub taint: u32,
    #[serde(default)]
    pub starter_prompt: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub members: Vec<RoomMemberRef>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub messages: Vec<RoomMessage>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub qa_requests: Vec<QaRequest>,
    #[serde(default)]
    pub active_chain_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub interrupt_requested: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub in_room_handoff: bool,
    #[serde(default, alias = "haltedReason")]
    pub halt_reason: Option<String>,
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

    /// Returns the effective bounded hop ceiling (default 6 for pipeline rooms).
    pub fn effective_max_hops(&self) -> u32 {
        if self.max_hops == 0 {
            6
        } else {
            self.max_hops
        }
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRoomMessageRequest {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_seq: Option<i64>,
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
        #[serde(default, deserialize_with = "null_as_default")]
        messages: Vec<RoomMessage>,
    },
    Direct(RoomSummary),
}

impl RoomDetailOrEnvelope {
    fn into_detail(self) -> RoomDetail {
        match self {
            Self::Wrapped { room, messages } => {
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

fn validate_room_id(room_id: &str) -> Result<&str, DeskError> {
    let trimmed = room_id.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('/') {
        return Err(DeskError::InvalidConfig(
            "room_id must be a non-empty single path segment".to_string(),
        ));
    }
    Ok(trimmed)
}

impl DeskClient {
    fn build_room_url(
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
        let body = serde_json::to_value(req)
            .map_err(|err| DeskError::InvalidConfig(format!("invalid create_room payload: {err}")))?;
        let env: RoomOrEnvelope = self
            .send_room_request(Method::POST, None, &[], None, Some(&body))
            .await?;
        Ok(env.into_room())
    }

    /// Calls `GET /api/rooms/:roomId`.
    pub async fn get_room(&self, room_id: &str) -> Result<RoomDetail, DeskError> {
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::GET, Some(room_id), &[], None, None)
            .await?;
        Ok(env.into_detail())
    }

    /// Calls `POST /api/rooms/:roomId/messages`.
    pub async fn send_room_message(
        &self,
        room_id: &str,
        req: &SendRoomMessageRequest,
    ) -> Result<RoomDetail, DeskError> {
        if req.content.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "send_room_message requires non-empty content".to_string(),
            ));
        }
        let body = serde_json::to_value(req).map_err(|err| {
            DeskError::InvalidConfig(format!("invalid send_room_message payload: {err}"))
        })?;
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::POST, Some(room_id), &["messages"], None, Some(&body))
            .await?;
        Ok(env.into_detail())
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
        let body = match reason.map(str::trim).filter(|s| !s.is_empty()) {
            Some(r) => serde_json::json!({ "reason": r }),
            None => serde_json::json!({}),
        };
        let env: RoomDetailOrEnvelope = self
            .send_room_request(Method::POST, Some(room_id), &["halt"], None, Some(&body))
            .await?;
        Ok(env.into_detail())
    }

    /// Calls `POST /api/rooms/:roomId/archive`.
    pub async fn archive_room(&self, room_id: &str) -> Result<(), DeskError> {
        let body = serde_json::json!({});
        let _: Value = self
            .send_room_request(Method::POST, Some(room_id), &["archive"], None, Some(&body))
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
