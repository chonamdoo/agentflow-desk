use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::inbox::{InboxItem, InboxItemKind, InboxItemStatus};
use crate::transcript::{ItemStatus, UserQuestionItemFields};

pub const MAX_SESSION_QUESTION_ID_LEN: usize = 256;
pub const MAX_SESSION_QUESTION_COUNT: usize = 64;
pub const MAX_SESSION_QUESTION_ANSWER_VALUES: usize = 64;
pub const MAX_SESSION_QUESTION_ANSWER_BYTES: usize = 8192;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserQuestionOption {
    #[serde(default)]
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserQuestionPrompt {
    #[serde(alias = "key")]
    pub id: String,
    #[serde(default)]
    pub header: Option<String>,
    pub question: String,
    #[serde(default)]
    pub options: Vec<UserQuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
    #[serde(default, alias = "allowCustom", alias = "allowOther")]
    pub allow_free_text: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRequestRespondReceipt {
    pub ok: bool,
    pub status: InboxItemStatus,
    #[serde(default)]
    pub seq: u64,
    pub session_id: String,
    pub request_id: String,
    #[serde(default)]
    pub idempotent_replay: bool,
    #[serde(default)]
    pub settled_inbox_count: u64,
    #[serde(default)]
    pub runtime_resumed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SessionQuestionValidationError {
    #[error("자동 검증으로 관리되는 질문 항목은 직접 제출할 수 없습니다.")]
    AfManagedReadOnly,
    #[error("열려 있는 일반 세션 질문만 제출할 수 있습니다.")]
    NotOpenQuestion,
    #[error("필수 식별자({0})가 누락되었거나 형식이 올바르지 않습니다.")]
    InvalidIdentifier(&'static str),
    #[error("현재 세션과 질문 요청의 세션이 일치하지 않습니다.")]
    SessionMismatch,
    #[error("질문 요청 ID가 대화 항목과 일치하지 않습니다.")]
    RequestIdMismatch,
    #[error("질문 항목 ID가 대화 항목과 일치하지 않습니다.")]
    ItemIdMismatch,
    #[error("이미 종료된 대화 질문 항목에는 제출할 수 없습니다.")]
    TranscriptItemNotInProgress,
    #[error("질문 스키마가 올바르지 않습니다: {0}")]
    InvalidSchema(String),
    #[error("질문 '{0}'의 응답을 선택하거나 입력해 주세요.")]
    MissingAnswer(String),
    #[error("질문 '{0}'의 응답이 비어 있습니다.")]
    EmptyAnswer(String),
    #[error("질문 '{0}'은(는) 하나의 응답만 선택할 수 있습니다.")]
    MultiSelectNotAllowed(String),
    #[error("질문 '{0}'에 중복된 응답 값이 포함되어 있습니다.")]
    DuplicateAnswerValue(String),
    #[error("질문 '{0}'은(는) 등록된 선택지 ID만 제출할 수 있습니다.")]
    UnregisteredOption(String),
    #[error("정의되지 않은 질문 키 '{0}'가 포함되어 있습니다.")]
    UnknownQuestionKey(String),
    #[error("질문 '{0}'의 응답이 허용 길이를 초과했거나 잘못된 문자를 포함합니다.")]
    InvalidAnswerValue(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSessionQuestionTarget {
    pub inbox_id: String,
    pub session_id: String,
    pub request_id: String,
    pub item_id: String,
    pub questions: Vec<UserQuestionPrompt>,
}

pub fn validate_session_question_identifier<'a>(
    raw: &'a str,
    field: &'static str,
) -> Result<&'a str, SessionQuestionValidationError> {
    if raw.is_empty()
        || raw != raw.trim()
        || raw.len() > MAX_SESSION_QUESTION_ID_LEN
        || raw.chars().any(char::is_control)
    {
        return Err(SessionQuestionValidationError::InvalidIdentifier(field));
    }
    Ok(raw)
}

pub fn validate_question_schema(
    questions: &[UserQuestionPrompt],
) -> Result<(), SessionQuestionValidationError> {
    if questions.is_empty() || questions.len() > MAX_SESSION_QUESTION_COUNT {
        return Err(SessionQuestionValidationError::InvalidSchema(
            "질문 목록이 비어 있거나 허용 개수를 초과했습니다.".to_string(),
        ));
    }
    let mut seen_keys = HashSet::with_capacity(questions.len());
    for q in questions {
        let key = validate_session_question_identifier(&q.id, "question.id")?;
        if !seen_keys.insert(key) {
            return Err(SessionQuestionValidationError::InvalidSchema(format!(
                "중복된 질문 키 '{key}'"
            )));
        }
        let mut seen_opt_ids = HashSet::with_capacity(q.options.len());
        for opt in &q.options {
            let opt_id = validate_session_question_identifier(&opt.id, "option.id")?;
            if !seen_opt_ids.insert(opt_id) {
                return Err(SessionQuestionValidationError::InvalidSchema(format!(
                    "질문 '{key}'에 중복된 선택지 ID '{opt_id}'"
                )));
            }
        }
        if q.options.is_empty() && !q.allow_free_text {
            return Err(SessionQuestionValidationError::InvalidSchema(format!(
                "질문 '{key}'에 선택지와 직접 입력이 모두 없습니다."
            )));
        }
    }
    Ok(())
}

pub fn verify_session_question_target(
    inbox_item: &InboxItem,
    expected_session_id: Option<&str>,
    transcript_item: Option<&UserQuestionItemFields>,
) -> Result<VerifiedSessionQuestionTarget, SessionQuestionValidationError> {
    if inbox_item.is_af_managed() {
        return Err(SessionQuestionValidationError::AfManagedReadOnly);
    }
    if inbox_item.kind != InboxItemKind::Question || inbox_item.status != InboxItemStatus::Open {
        return Err(SessionQuestionValidationError::NotOpenQuestion);
    }
    let inbox_id = validate_session_question_identifier(&inbox_item.id, "inboxId")?;
    let session_id = inbox_item
        .session_id
        .as_deref()
        .ok_or(SessionQuestionValidationError::InvalidIdentifier(
            "sessionId",
        ))
        .and_then(|v| validate_session_question_identifier(v, "sessionId"))?;
    let request_id = inbox_item
        .request_id
        .as_deref()
        .ok_or(SessionQuestionValidationError::InvalidIdentifier(
            "requestId",
        ))
        .and_then(|v| validate_session_question_identifier(v, "requestId"))?;
    let item_id = inbox_item
        .item_id
        .as_deref()
        .ok_or(SessionQuestionValidationError::InvalidIdentifier("itemId"))
        .and_then(|v| validate_session_question_identifier(v, "itemId"))?;

    if let Some(expected_sid) = expected_session_id
        && expected_sid != session_id
    {
        return Err(SessionQuestionValidationError::SessionMismatch);
    }

    let questions = if let Some(t_item) = transcript_item {
        if t_item.id != item_id {
            return Err(SessionQuestionValidationError::ItemIdMismatch);
        }
        if t_item.request_id != request_id {
            return Err(SessionQuestionValidationError::RequestIdMismatch);
        }
        if t_item.status != ItemStatus::InProgress {
            return Err(SessionQuestionValidationError::TranscriptItemNotInProgress);
        }
        if !inbox_item.questions.is_empty() && !t_item.questions.is_empty() {
            let inbox_keys: Vec<&str> =
                inbox_item.questions.iter().map(|q| q.id.as_str()).collect();
            let transcript_keys: Vec<&str> =
                t_item.questions.iter().map(|q| q.id.as_str()).collect();
            if inbox_keys != transcript_keys {
                return Err(SessionQuestionValidationError::InvalidSchema(
                    "확인함과 대화 항목의 질문 키가 일치하지 않습니다.".to_string(),
                ));
            }
            inbox_item.questions.clone()
        } else if !inbox_item.questions.is_empty() {
            inbox_item.questions.clone()
        } else {
            t_item.questions.clone()
        }
    } else {
        inbox_item.questions.clone()
    };

    validate_question_schema(&questions)?;

    Ok(VerifiedSessionQuestionTarget {
        inbox_id: inbox_id.to_string(),
        session_id: session_id.to_string(),
        request_id: request_id.to_string(),
        item_id: item_id.to_string(),
        questions,
    })
}

pub fn validate_session_question_answers(
    questions: &[UserQuestionPrompt],
    answers: &BTreeMap<String, Vec<String>>,
) -> Result<BTreeMap<String, Vec<String>>, SessionQuestionValidationError> {
    validate_question_schema(questions)?;

    let mut expected_keys = HashSet::with_capacity(questions.len());
    let mut canonical = BTreeMap::new();

    for q in questions {
        expected_keys.insert(q.id.as_str());
        let Some(vals) = answers.get(&q.id) else {
            return Err(SessionQuestionValidationError::MissingAnswer(q.id.clone()));
        };
        if vals.is_empty() {
            return Err(SessionQuestionValidationError::EmptyAnswer(q.id.clone()));
        }
        if vals.len() > MAX_SESSION_QUESTION_ANSWER_VALUES {
            return Err(SessionQuestionValidationError::InvalidAnswerValue(
                q.id.clone(),
            ));
        }
        if !q.multi_select && vals.len() != 1 {
            return Err(SessionQuestionValidationError::MultiSelectNotAllowed(
                q.id.clone(),
            ));
        }
        let valid_option_ids: HashSet<&str> = q.options.iter().map(|o| o.id.as_str()).collect();
        let mut seen = HashSet::with_capacity(vals.len());
        let mut checked_vals = Vec::with_capacity(vals.len());
        for raw_val in vals {
            if raw_val.trim().is_empty() {
                return Err(SessionQuestionValidationError::EmptyAnswer(q.id.clone()));
            }
            if raw_val.contains('\0') || raw_val.len() > MAX_SESSION_QUESTION_ANSWER_BYTES {
                return Err(SessionQuestionValidationError::InvalidAnswerValue(
                    q.id.clone(),
                ));
            }
            if !seen.insert(raw_val.as_str()) {
                return Err(SessionQuestionValidationError::DuplicateAnswerValue(
                    q.id.clone(),
                ));
            }
            if !q.allow_free_text && !valid_option_ids.contains(raw_val.as_str()) {
                return Err(SessionQuestionValidationError::UnregisteredOption(
                    q.id.clone(),
                ));
            }
            checked_vals.push(raw_val.clone());
        }
        canonical.insert(q.id.clone(), checked_vals);
    }

    for key in answers.keys() {
        if !expected_keys.contains(key.as_str()) {
            return Err(SessionQuestionValidationError::UnknownQuestionKey(
                key.clone(),
            ));
        }
    }

    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_questions() -> Vec<UserQuestionPrompt> {
        vec![
            UserQuestionPrompt {
                id: "config_mode".to_string(),
                header: Some("설정".to_string()),
                question: "기존 설정을 유지할까요?".to_string(),
                options: vec![
                    UserQuestionOption {
                        id: "keep".to_string(),
                        label: "유지".to_string(),
                        description: Some("현재 값을 그대로 유지".to_string()),
                    },
                    UserQuestionOption {
                        id: "change".to_string(),
                        label: "변경".to_string(),
                        description: None,
                    },
                ],
                multi_select: false,
                allow_free_text: true,
            },
            UserQuestionPrompt {
                id: "rollout_scope".to_string(),
                header: None,
                question: "적용 범위는?".to_string(),
                options: vec![
                    UserQuestionOption {
                        id: "local".to_string(),
                        label: "로컬".to_string(),
                        description: None,
                    },
                    UserQuestionOption {
                        id: "all".to_string(),
                        label: "전체".to_string(),
                        description: None,
                    },
                ],
                multi_select: false,
                allow_free_text: false,
            },
        ]
    }

    fn sample_inbox_item(questions: Vec<UserQuestionPrompt>) -> InboxItem {
        let mut item: InboxItem = serde_json::from_value(json!({
            "id": "inb-q-1",
            "kind": "question",
            "status": "open",
            "priority": "high",
            "title": "설정 변경",
            "body": "기존 설정을 유지할까요?",
            "sessionId": "sess-1",
            "itemId": "item-q-1",
            "requestId": "req-q-1"
        }))
        .expect("deserialize inbox item");
        item.questions = questions;
        item
    }

    #[test]
    fn preserves_multiple_keys_and_accepts_option_ids_and_multiline_korean_free_text() {
        let questions = sample_questions();
        let answers = BTreeMap::from([
            (
                "config_mode".to_string(),
                vec!["직접 입력 첫 줄\n둘째 줄 한글".to_string()],
            ),
            ("rollout_scope".to_string(), vec!["local".to_string()]),
        ]);
        let validated =
            validate_session_question_answers(&questions, &answers).expect("valid answers");
        assert_eq!(validated, answers);
    }

    #[test]
    fn rejects_label_instead_of_option_id_when_free_text_disallowed() {
        let questions = sample_questions();
        let answers = BTreeMap::from([
            ("config_mode".to_string(), vec!["keep".to_string()]),
            ("rollout_scope".to_string(), vec!["로컬".to_string()]),
        ]);
        let err = validate_session_question_answers(&questions, &answers).unwrap_err();
        assert_eq!(
            err,
            SessionQuestionValidationError::UnregisteredOption("rollout_scope".to_string())
        );
    }

    #[test]
    fn rejects_empty_missing_and_extra_keys() {
        let questions = sample_questions();
        let missing = BTreeMap::from([("config_mode".to_string(), vec!["keep".to_string()])]);
        assert_eq!(
            validate_session_question_answers(&questions, &missing).unwrap_err(),
            SessionQuestionValidationError::MissingAnswer("rollout_scope".to_string())
        );

        let blank = BTreeMap::from([
            ("config_mode".to_string(), vec!["   \n\t ".to_string()]),
            ("rollout_scope".to_string(), vec!["local".to_string()]),
        ]);
        assert_eq!(
            validate_session_question_answers(&questions, &blank).unwrap_err(),
            SessionQuestionValidationError::EmptyAnswer("config_mode".to_string())
        );

        let extra = BTreeMap::from([
            ("config_mode".to_string(), vec!["keep".to_string()]),
            ("rollout_scope".to_string(), vec!["local".to_string()]),
            ("extra_key".to_string(), vec!["val".to_string()]),
        ]);
        assert_eq!(
            validate_session_question_answers(&questions, &extra).unwrap_err(),
            SessionQuestionValidationError::UnknownQuestionKey("extra_key".to_string())
        );
    }

    #[test]
    fn verifies_matching_ids_and_rejects_af_closed_or_mismatched_targets() {
        let item = sample_inbox_item(sample_questions());
        let t_item = UserQuestionItemFields {
            id: "item-q-1".to_string(),
            status: ItemStatus::InProgress,
            request_id: "req-q-1".to_string(),
            questions: sample_questions(),
            answers: None,
            decided_by: None,
            deferred: None,
            mcp_server: None,
        };
        let verified = verify_session_question_target(&item, Some("sess-1"), Some(&t_item))
            .expect("matching target");
        assert_eq!(verified.request_id, "req-q-1");
        assert_eq!(verified.questions.len(), 2);

        assert_eq!(
            verify_session_question_target(&item, Some("sess-other"), Some(&t_item)).unwrap_err(),
            SessionQuestionValidationError::SessionMismatch
        );

        let mut completed_t = t_item.clone();
        completed_t.status = ItemStatus::Completed;
        assert_eq!(
            verify_session_question_target(&item, Some("sess-1"), Some(&completed_t)).unwrap_err(),
            SessionQuestionValidationError::TranscriptItemNotInProgress
        );

        let mut af_item = item.clone();
        af_item.id = "af:proj:card-1".to_string();
        assert_eq!(
            verify_session_question_target(&af_item, Some("sess-1"), None).unwrap_err(),
            SessionQuestionValidationError::AfManagedReadOnly
        );

        let mut missing_item_id = item.clone();
        missing_item_id.item_id = None;
        assert_eq!(
            verify_session_question_target(&missing_item_id, Some("sess-1"), None).unwrap_err(),
            SessionQuestionValidationError::InvalidIdentifier("itemId")
        );
    }

    #[test]
    fn deserializes_allow_free_text_and_allow_custom_aliases() {
        let from_free_text: UserQuestionPrompt = serde_json::from_value(json!({
            "id": "q0",
            "question": "유지할까요?",
            "options": [{ "id": "q0_o0", "label": "유지" }],
            "multiSelect": false,
            "allowFreeText": true
        }))
        .expect("allowFreeText");
        assert!(from_free_text.allow_free_text);

        let from_custom: UserQuestionPrompt = serde_json::from_value(json!({
            "id": "q1",
            "question": "범위?",
            "options": [{ "id": "local", "label": "로컬" }],
            "allowCustom": false
        }))
        .expect("allowCustom");
        assert!(!from_custom.allow_free_text);
    }
}
