use std::collections::HashSet;
use std::fmt;

use reqwest::Url;
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use crate::client::DeskClient;
use crate::error::DeskError;

pub const SECRET_REQUEST_TEMPLATE_ID: &str = "af.secret.request";
pub const SECRET_VALUE_MAX_BYTES: usize = 16_384;
const SECRET_FIELDS_MAX: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretRequestStatus {
    Pending,
    Saved,
    Declined,
    Cancelled,
    TimedOut,
    #[serde(other)]
    Unknown,
}

const fn secret_by_default() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestField {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default = "secret_by_default")]
    pub secret: bool,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequest {
    pub request_id: String,
    pub session_id: String,
    #[serde(default)]
    pub turn_id: String,
    pub label: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub placeholder: Option<String>,
    pub fields: Vec<SecretRequestField>,
    pub status: SecretRequestStatus,
    pub template_id: String,
    #[serde(default)]
    pub close_reason: Option<String>,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub answered_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecretRequestsListResponse {
    session_id: String,
    secret_requests: Vec<Value>,
}

#[derive(Default)]
pub struct SecretRequestValues(Vec<(String, String)>);

impl SecretRequestValues {
    pub fn insert(&mut self, name: &str, value: String) {
        self.0.push((name.to_string(), value));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl fmt::Debug for SecretRequestValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretRequestValues")
            .field("fields", &self.0.len())
            .field("values", &"[redacted]")
            .finish()
    }
}

impl Serialize for SecretRequestValues {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (name, value) in &self.0 {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

impl Drop for SecretRequestValues {
    fn drop(&mut self) {
        for (_, value) in &mut self.0 {
            wipe_string(value);
        }
    }
}

pub fn wipe_string(value: &mut String) {
    let mut bytes = std::mem::take(value).into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

#[derive(Debug)]
pub enum SecretRequestAnswer {
    Save(SecretRequestValues),
    Decline,
}

impl Serialize for SecretRequestAnswer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut answer = serializer.serialize_struct("SecretRequestAnswer", 2)?;
        match self {
            Self::Save(values) => {
                answer.serialize_field("type", "save")?;
                answer.serialize_field("values", values)?;
            }
            Self::Decline => answer.serialize_field("type", "decline")?,
        }
        answer.end()
    }
}

#[derive(Debug, Serialize)]
struct SecretRequestAnswerBody<'a> {
    answer: &'a SecretRequestAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestAnswered {
    pub status: SecretRequestStatus,
    #[serde(default)]
    pub answered_at: Option<String>,
}

fn plain(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !crate::starter_issues::is_bidi_or_zero_width(*ch))
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

fn plain_option(raw: Option<String>) -> Option<String> {
    raw.map(|text| plain(&text)).filter(|text| !text.is_empty())
}

fn settings_page_url(raw: Option<String>) -> Option<String> {
    let url = Url::parse(raw?.trim()).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

impl SecretRequest {
    fn from_row(session_id: &str, row: Value) -> Option<Self> {
        let mut request: Self = serde_json::from_value(row).ok()?;
        let mut names = HashSet::new();
        if request.session_id != session_id
            || request.request_id.trim().is_empty()
            || request.template_id != SECRET_REQUEST_TEMPLATE_ID
            || request.fields.is_empty()
            || request.fields.len() > SECRET_FIELDS_MAX
            || !request
                .fields
                .iter()
                .all(|field| !field.name.is_empty() && names.insert(field.name.as_str()))
        {
            return None;
        }
        request.label = plain(&request.label);
        request.reason = plain(&request.reason);
        request.placeholder = plain_option(request.placeholder);
        request.url = settings_page_url(request.url);
        for field in &mut request.fields {
            field.label = plain(&field.label);
            field.placeholder = plain_option(field.placeholder.take());
        }
        Some(request)
    }
}

fn request_id_segment(raw: &str) -> Result<&str, DeskError> {
    if raw.is_empty()
        || raw.trim() != raw
        || matches!(raw, "." | "..")
        || raw.contains(['/', '\\', '?', '#'])
    {
        return Err(DeskError::InvalidConfig("invalid request_id".into()));
    }
    Ok(raw)
}

fn without_response_text(err: DeskError) -> DeskError {
    match err {
        DeskError::HttpStatus { status, .. } => {
            let code = err.api_error_code().filter(|code| {
                code.len() <= 64
                    && code
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
            });
            DeskError::HttpStatus {
                status,
                message: json!({ "error": { "code": code } }).to_string(),
            }
        }
        DeskError::Decode(_) => {
            DeskError::Protocol("secret request answer was not readable".into())
        }
        other => other,
    }
}

impl DeskClient {
    pub async fn list_secret_requests(
        &self,
        session_id: &str,
    ) -> Result<Vec<SecretRequest>, DeskError> {
        let url = self.session_url(session_id, "secret-requests")?;
        let listed: SecretRequestsListResponse = self.get_url_json(url).await?;
        if listed.session_id != session_id {
            return Err(DeskError::Protocol(
                "secret request list answered a different session".into(),
            ));
        }
        Ok(listed
            .secret_requests
            .into_iter()
            .filter_map(|row| SecretRequest::from_row(session_id, row))
            .collect())
    }

    pub async fn answer_secret_request(
        &self,
        session_id: &str,
        request_id: &str,
        answer: SecretRequestAnswer,
    ) -> Result<SecretRequestAnswered, DeskError> {
        let request_id = request_id_segment(request_id)?;
        let mut url = self.session_url(session_id, "secret-requests")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".into()))?
            .push(request_id)
            .push("answer");
        let expected = match &answer {
            SecretRequestAnswer::Save(_) => SecretRequestStatus::Saved,
            SecretRequestAnswer::Decline => SecretRequestStatus::Declined,
        };
        let answered: SecretRequestAnswered = self
            .post_url_json(url, &SecretRequestAnswerBody { answer: &answer })
            .await
            .map_err(without_response_text)?;
        if answered.status != expected {
            return Err(DeskError::Protocol(
                "secret request answer returned a different status".into(),
            ));
        }
        Ok(answered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realtime::{RealtimeNotice, classify_realtime_event_notices};
    use crate::types::RawEventEnvelope;

    const PLAINTEXT: &str = "plaintext-must-stay-hidden-41c7";

    fn row() -> Value {
        json!({
            "requestId": "sr-1",
            "sessionId": "session-1",
            "projectId": null,
            "turnId": "turn-1",
            "clientRequestId": null,
            "label": "스토어 배포 키\u{202e}",
            "reason": "배포에 필요해요.",
            "url": "https://store.example.com/keys",
            "placeholder": null,
            "delivery": "secretRef",
            "fields": [
                { "name": "key", "label": "API 키", "secret": true, "optional": false },
                { "name": "mail", "label": "이메일", "secret": false, "optional": true },
                { "name": "extra", "label": "추가 값" }
            ],
            "status": "pending",
            "surfaceId": "surface-1",
            "templateId": "af.secret.request",
            "card": [],
            "closeReason": null,
            "expiresAtMs": 1_800_000_000_000_i64,
            "createdAt": "2026-12-28T00:00:00Z",
            "updatedAt": "2026-12-28T00:00:00Z",
            "answeredAt": null
        })
    }

    #[test]
    fn a_server_row_is_read_and_unsafe_rows_are_dropped() {
        let request = SecretRequest::from_row("session-1", row()).expect("server row");
        assert_eq!(request.label, "스토어 배포 키");
        assert_eq!(request.status, SecretRequestStatus::Pending);
        assert_eq!(
            request
                .fields
                .iter()
                .map(|field| (field.secret, field.optional))
                .collect::<Vec<_>>(),
            [(true, false), (false, true), (true, false)]
        );

        assert!(SecretRequest::from_row("session-2", row()).is_none());
        let changes: [fn(&mut Value); 3] = [
            |row| row["templateId"] = json!("af.other"),
            |row| row["fields"] = json!([]),
            |row| row["fields"][1]["name"] = json!("key"),
        ];
        for change in changes {
            let mut changed = row();
            change(&mut changed);
            assert!(SecretRequest::from_row("session-1", changed).is_none());
        }
        for url in [
            "http://store.example.com",
            "javascript:alert(1)",
            "https://store.example.com@evil.example/keys",
        ] {
            let mut changed = row();
            changed["url"] = json!(url);
            let request = SecretRequest::from_row("session-1", changed).expect("row");
            assert_eq!(request.url, None, "{url}");
        }
        let mut later = row();
        later["status"] = json!("rotated");
        let request = SecretRequest::from_row("session-1", later).expect("row");
        assert_eq!(request.status, SecretRequestStatus::Unknown);
    }

    #[test]
    fn answers_serialize_for_the_server_and_never_print_values() {
        let mut values = SecretRequestValues::default();
        values.insert("key", PLAINTEXT.to_string());
        let answer = SecretRequestAnswer::Save(values);
        let body = SecretRequestAnswerBody { answer: &answer };
        assert_eq!(
            serde_json::to_value(&body).expect("save body"),
            json!({ "answer": { "type": "save", "values": { "key": PLAINTEXT } } })
        );
        for printed in [format!("{answer:?}"), format!("{body:#?}")] {
            assert!(!printed.contains(PLAINTEXT), "{printed}");
            assert!(printed.contains("[redacted]"), "{printed}");
        }
        assert_eq!(
            serde_json::to_value(SecretRequestAnswerBody {
                answer: &SecretRequestAnswer::Decline
            })
            .expect("decline body"),
            json!({ "answer": { "type": "decline" } })
        );
    }

    #[test]
    fn answer_errors_keep_the_code_and_drop_the_response_text() {
        let err = without_response_text(DeskError::HttpStatus {
            status: 409,
            message: json!({ "error": { "code": "agent_stopped", "message": PLAINTEXT } })
                .to_string(),
        });
        assert_eq!(err.api_error_code().as_deref(), Some("agent_stopped"));
        assert!(!format!("{err} {err:?}").contains(PLAINTEXT));

        let err = without_response_text(DeskError::HttpStatus {
            status: 502,
            message: PLAINTEXT.into(),
        });
        assert_eq!(err.api_error_code(), None);
        assert!(!format!("{err} {err:?}").contains(PLAINTEXT));
    }

    #[test]
    fn the_update_event_names_the_conversation_and_the_request() {
        let event = RawEventEnvelope {
            seq: 1,
            session_id: None,
            event_type: "session.secret_request.updated".into(),
            payload: json!({
                "sessionId": "session-1",
                "requestId": "sr-1",
                "status": "timed_out",
                "updatedAt": "2026-12-28T00:00:00Z"
            }),
            ts: String::new(),
        };
        assert_eq!(
            classify_realtime_event_notices(&event),
            [RealtimeNotice::SessionSecretRequestUpdated {
                session_id: "session-1".into(),
                request_id: Some("sr-1".into()),
                status: SecretRequestStatus::TimedOut,
            }]
        );
    }
}
