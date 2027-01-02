use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::orchestration::swarm_batches::validate_swarm_action_key;
use desk_protocol::{
    DeskError, InboxItem, InboxItemKind, InboxItemStatus, ItemStatus, RuntimeResponse,
    SessionQuestionValidationError, SessionRequestRespondReceipt, UserQuestionItemFields,
    UserQuestionPrompt, validate_question_schema, validate_session_question_answers,
    validate_session_question_identifier,
};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, Div, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, FontWeight, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent, LayoutId, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, RenderOnce, ScrollHandle, ShapedLine,
    SharedString, Styled, UTF16Selection, Window, div, point, prelude::*, px, relative, rgb, rgba,
    size,
};

use crate::composer::{ComposerBuffer, build_composer_text_runs};
use crate::swarm_batches::LinkedSliceQuestion;
use crate::theme::{
    ThemePalette, amber_rimmed_card, border, danger_pill_colors, is_primary_shortcut_modifier,
    primary_action_style, radius, space, type_scale,
};

#[derive(Debug, Clone)]
pub(crate) enum QuestionCardOrigin {
    Session {
        expected_session_id: Option<String>,
        transcript_item: Option<UserQuestionItemFields>,
    },
    SwarmDecision {
        expected_run_id: Option<String>,
        transcript_item: Option<UserQuestionItemFields>,
    },
    WorkTaskQuestion {
        expected_session_id: Option<String>,
    },
}

impl QuestionCardOrigin {
    fn forces_free_text_open(&self, question: &UserQuestionPrompt) -> bool {
        matches!(
            self,
            Self::SwarmDecision { .. } | Self::WorkTaskQuestion { .. }
        ) && question.allow_free_text
            && question.options.is_empty()
    }

    #[cfg(test)]
    fn allows_cancel(&self) -> bool {
        matches!(self, Self::Session { .. })
    }
}

pub type SessionQuestionRespondHandler =
    Arc<dyn Fn(String, String, String, RuntimeResponse) -> Result<(), String> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionQuestionMeta {
    pub inbox_id: String,
    pub session_id: String,
    pub request_id: String,
    pub item_id: String,
    pub title: String,
    pub body: String,
    pub questions: Vec<UserQuestionPrompt>,
}

impl SessionQuestionMeta {
    pub fn from_inbox_item(item: &InboxItem) -> Option<Self> {
        if item.is_af_managed()
            || item.kind != InboxItemKind::Question
            || item.status != InboxItemStatus::Open
        {
            return None;
        }
        let inbox_id = validate_session_question_identifier(&item.id, "inboxId").ok()?;
        let session_id = item
            .session_id
            .as_deref()
            .and_then(|v| validate_session_question_identifier(v, "sessionId").ok())?;
        let request_id = item
            .request_id
            .as_deref()
            .and_then(|v| validate_session_question_identifier(v, "requestId").ok())?;
        let item_id = item
            .item_id
            .as_deref()
            .and_then(|v| validate_session_question_identifier(v, "itemId").ok())?;
        validate_question_schema(&item.questions).ok()?;
        Some(Self {
            inbox_id: inbox_id.to_string(),
            session_id: session_id.to_string(),
            request_id: request_id.to_string(),
            item_id: item_id.to_string(),
            title: item.title.clone(),
            body: item.body.clone().unwrap_or_default(),
            questions: item.questions.clone(),
        })
    }

    pub fn verify_for_surface(
        &self,
        expected_session_id: Option<&str>,
        transcript_item: Option<&UserQuestionItemFields>,
    ) -> Result<(), SessionQuestionValidationError> {
        if self.inbox_id.starts_with("af:") {
            return Err(SessionQuestionValidationError::AfManagedReadOnly);
        }
        validate_session_question_identifier(&self.inbox_id, "inboxId")?;
        validate_session_question_identifier(&self.session_id, "sessionId")?;
        validate_session_question_identifier(&self.request_id, "requestId")?;
        validate_session_question_identifier(&self.item_id, "itemId")?;
        if let Some(expected_sid) = expected_session_id
            && expected_sid != self.session_id
        {
            return Err(SessionQuestionValidationError::SessionMismatch);
        }
        if let Some(t_item) = transcript_item {
            if t_item.id != self.item_id {
                return Err(SessionQuestionValidationError::ItemIdMismatch);
            }
            if t_item.request_id != self.request_id {
                return Err(SessionQuestionValidationError::RequestIdMismatch);
            }
            if t_item.status != ItemStatus::InProgress {
                return Err(SessionQuestionValidationError::TranscriptItemNotInProgress);
            }
            if !t_item.questions.is_empty() {
                let meta_keys: Vec<&str> = self.questions.iter().map(|q| q.id.as_str()).collect();
                let t_keys: Vec<&str> = t_item.questions.iter().map(|q| q.id.as_str()).collect();
                if meta_keys != t_keys {
                    return Err(SessionQuestionValidationError::InvalidSchema(
                        "확인함과 대화 항목의 질문 키가 일치하지 않습니다.".to_string(),
                    ));
                }
            }
        }
        validate_question_schema(&self.questions)
    }

    fn verify_for_origin(
        &self,
        origin: &QuestionCardOrigin,
    ) -> Result<(), SessionQuestionValidationError> {
        match origin {
            QuestionCardOrigin::Session {
                expected_session_id,
                transcript_item,
            } => self.verify_for_surface(expected_session_id.as_deref(), transcript_item.as_ref()),
            QuestionCardOrigin::SwarmDecision {
                expected_run_id,
                transcript_item,
            } => {
                self.verify_for_swarm_decision(expected_run_id.as_deref(), transcript_item.as_ref())
            }
            QuestionCardOrigin::WorkTaskQuestion {
                expected_session_id,
            } => self.verify_for_work_task_question(expected_session_id.as_deref()),
        }
    }

    fn verify_for_work_task_question(
        &self,
        expected_session_id: Option<&str>,
    ) -> Result<(), SessionQuestionValidationError> {
        if !self
            .inbox_id
            .strip_prefix("wreq-")
            .is_some_and(|rest| !rest.is_empty())
        {
            return Err(SessionQuestionValidationError::InvalidIdentifier("inboxId"));
        }
        validate_session_question_identifier(&self.inbox_id, "inboxId")?;
        validate_session_question_identifier(&self.session_id, "sessionId")?;
        validate_session_question_identifier(&self.request_id, "requestId")?;
        if self.inbox_id != self.request_id {
            return Err(SessionQuestionValidationError::RequestIdMismatch);
        }
        if let Some(expected_sid) = expected_session_id
            && expected_sid != self.session_id
        {
            return Err(SessionQuestionValidationError::SessionMismatch);
        }
        validate_question_schema(&self.questions)
    }

    fn verify_for_swarm_decision(
        &self,
        expected_run_id: Option<&str>,
        transcript_item: Option<&UserQuestionItemFields>,
    ) -> Result<(), SessionQuestionValidationError> {
        if !self
            .inbox_id
            .strip_prefix("af:")
            .is_some_and(|rest| !rest.is_empty())
        {
            return Err(SessionQuestionValidationError::InvalidIdentifier("inboxId"));
        }
        validate_session_question_identifier(&self.inbox_id, "inboxId")?;
        validate_session_question_identifier(&self.session_id, "sessionId")?;
        if let Some(expected_run_id) = expected_run_id
            && expected_run_id != self.session_id
        {
            return Err(SessionQuestionValidationError::SessionMismatch);
        }
        validate_swarm_action_key(&self.request_id).ok_or(
            SessionQuestionValidationError::InvalidIdentifier("requestId"),
        )?;
        validate_swarm_action_key(&self.item_id)
            .ok_or(SessionQuestionValidationError::InvalidIdentifier("itemId"))?;
        if self.request_id != self.item_id {
            return Err(SessionQuestionValidationError::ItemIdMismatch);
        }
        if transcript_item.is_some() {
            return Err(SessionQuestionValidationError::InvalidSchema(
                "묶음 작업 결정 질문에는 대화 항목을 연결할 수 없습니다.".to_string(),
            ));
        }
        if self.questions.len() != 1 || self.questions[0].id != "decision" {
            return Err(SessionQuestionValidationError::InvalidSchema(
                "묶음 작업 결정 질문은 단일 decision 프롬프트만 허용합니다.".to_string(),
            ));
        }
        if self.questions[0].multi_select {
            return Err(SessionQuestionValidationError::MultiSelectNotAllowed(
                self.questions[0].id.clone(),
            ));
        }
        validate_question_schema(&self.questions)
    }

    pub fn draft_key(&self) -> SessionQuestionDraftKey {
        SessionQuestionDraftKey {
            session_id: self.session_id.clone(),
            request_id: self.request_id.clone(),
            item_id: self.item_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionQuestionDraftKey {
    pub session_id: String,
    pub request_id: String,
    pub item_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionQuestionRespondError {
    pub message: String,
    pub should_refresh: bool,
    pub is_already_settled: bool,
    pub is_turn_not_active: bool,
    pub is_not_found: bool,
    pub is_forbidden: bool,
    pub is_uncertain: bool,
}

impl SessionQuestionRespondError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            should_refresh: false,
            is_already_settled: false,
            is_turn_not_active: false,
            is_not_found: false,
            is_forbidden: false,
            is_uncertain: false,
        }
    }

    pub fn from_desk_error(err: &DeskError) -> Self {
        if err.is_request_already_settled() {
            Self {
                message: "이미 다른 응답으로 처리된 질문입니다. 최신 상태를 다시 불러옵니다."
                    .to_string(),
                should_refresh: true,
                is_already_settled: true,
                is_turn_not_active: false,
                is_not_found: false,
                is_forbidden: false,
                is_uncertain: false,
            }
        } else if err.is_turn_not_active() {
            Self {
                message: "진행 중인 턴이 없어 질문이 닫혔습니다. 최신 상태를 다시 불러옵니다."
                    .to_string(),
                should_refresh: true,
                is_already_settled: false,
                is_turn_not_active: true,
                is_not_found: false,
                is_forbidden: false,
                is_uncertain: false,
            }
        } else if err.is_request_not_found() {
            Self {
                message: "해당 질문 요청을 찾을 수 없습니다. 최신 상태를 다시 불러옵니다."
                    .to_string(),
                should_refresh: true,
                is_already_settled: false,
                is_turn_not_active: false,
                is_not_found: true,
                is_forbidden: false,
                is_uncertain: false,
            }
        } else if err.is_forbidden() || err.is_read_only_device() {
            Self {
                message: "읽기 전용 권한에서는 질문에 응답할 수 없습니다.".to_string(),
                should_refresh: false,
                is_already_settled: false,
                is_turn_not_active: false,
                is_not_found: false,
                is_forbidden: true,
                is_uncertain: false,
            }
        } else if err.is_af_inbox_read_only() {
            Self {
                message: "자동 검증으로 관리되는 항목은 직접 응답할 수 없습니다.".to_string(),
                should_refresh: true,
                is_already_settled: false,
                is_turn_not_active: false,
                is_not_found: false,
                is_forbidden: true,
                is_uncertain: false,
            }
        } else if err.is_invalid_question_answer() {
            Self {
                message: "선택한 응답 형식이 질문 제약과 일치하지 않습니다. 입력을 확인해 주세요."
                    .to_string(),
                should_refresh: false,
                is_already_settled: false,
                is_turn_not_active: false,
                is_not_found: false,
                is_forbidden: false,
                is_uncertain: false,
            }
        } else if err.is_host_boot_hold() {
            Self::plain(
                "호스트가 시작 대기 상태여서 응답을 저장하지 못했습니다. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
            )
        } else {
            match err {
                DeskError::HttpStatus { status: 401, .. } | DeskError::SessionRevoked => {
                    Self::plain(
                        "인증이 만료되었거나 유효하지 않습니다. 다시 연결한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
                    )
                }
                DeskError::HttpStatus { status: 409, .. } => Self::plain(
                    "질문 상태가 변경되어 응답을 저장하지 못했습니다. 최신 상태를 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
                ),
                DeskError::HttpStatus { status: 404, .. } => Self::plain(
                    "질문 응답 경로를 찾지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
                ),
                DeskError::HttpStatus {
                    status: 400 | 422, ..
                } => Self::plain(
                    "응답 형식을 처리하지 못했습니다. 입력을 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
                ),
                DeskError::HttpStatus { status: 429, .. } => Self::plain(
                    "요청이 많아 응답을 저장하지 못했습니다. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
                ),
                DeskError::HttpStatus { status: 408, .. } => {
                    let mut out = Self::plain(
                        "응답 저장 요청 시간이 초과되었습니다. 다시 보내기 전에 상태를 먼저 확인해 주세요. 초안은 유지됩니다.",
                    );
                    out.is_uncertain = true;
                    out
                }
                DeskError::HttpStatus {
                    status: 500..=599, ..
                } => {
                    let mut out = Self::plain(
                        "서버 오류로 응답을 저장하지 못했습니다. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
                    );
                    out.is_uncertain = true;
                    out
                }
                DeskError::HttpStatus { .. } => Self::plain(
                    "응답 저장 요청이 완료되지 않았습니다. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
                ),
                DeskError::Transport(_) | DeskError::Io(_) => {
                    let mut out = Self::plain(
                        "서버와 연결하지 못해 응답을 저장하지 못했습니다. 네트워크 연결을 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
                    );
                    out.is_uncertain = true;
                    out
                }
                DeskError::Decode(_)
                | DeskError::Protocol(_)
                | DeskError::InstanceMismatch { .. } => {
                    let mut out = Self::plain(
                        "서버 응답을 확인하지 못했습니다. 연결을 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
                    );
                    out.is_uncertain = true;
                    out
                }
                DeskError::InvalidConfig(_) | DeskError::PtyAttachFailed { .. } => Self::plain(
                    "연결 설정 문제로 응답을 저장하지 못했습니다. 연결을 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
                ),
            }
        }
    }

    pub(crate) fn fallback_pane_error(&self, has_matching_card: bool) -> Option<String> {
        if has_matching_card
            && !self.should_refresh
            && !self.is_already_settled
            && !self.is_turn_not_active
            && !self.is_not_found
        {
            None
        } else {
            Some(self.message.clone())
        }
    }
}

pub fn format_question_receipt_notice(receipt: &SessionRequestRespondReceipt) -> String {
    if receipt.idempotent_replay {
        if receipt.status == InboxItemStatus::Dismissed {
            "이미 취소로 저장된 요청입니다 (작업 재개 대기)".to_string()
        } else {
            "이미 저장된 동일 응답입니다 (작업 재개 대기)".to_string()
        }
    } else if receipt.status == InboxItemStatus::Dismissed {
        "질문 취소가 저장되었습니다 (작업 재개 대기)".to_string()
    } else if receipt.runtime_resumed {
        "응답이 저장되었고 작업이 재개되었습니다.".to_string()
    } else {
        "응답이 저장되었습니다 (작업 재개 대기)".to_string()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestionKeyDraft {
    pub selected_option_ids: Vec<String>,
    pub custom_open: bool,
    pub custom_text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionQuestionDraft {
    pub per_question: BTreeMap<String, QuestionKeyDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum QuestionControlFocusKey {
    Option(SessionQuestionDraftKey, usize, usize),
    CustomToggle(SessionQuestionDraftKey, usize),
    CustomInput(SessionQuestionDraftKey, String),
    Cancel(SessionQuestionDraftKey),
    Submit(SessionQuestionDraftKey),
}

impl QuestionControlFocusKey {
    fn draft_key(&self) -> &SessionQuestionDraftKey {
        match self {
            Self::Option(key, _, _)
            | Self::CustomToggle(key, _)
            | Self::CustomInput(key, _)
            | Self::Cancel(key)
            | Self::Submit(key) => key,
        }
    }
}

type RevealFocusSlot = Rc<RefCell<Option<FocusHandle>>>;

#[derive(Default)]
pub struct SessionQuestionDraftStore {
    drafts: HashMap<SessionQuestionDraftKey, SessionQuestionDraft>,
    custom_input_focus: HashMap<(SessionQuestionDraftKey, String), FocusHandle>,
    control_focus: RefCell<HashMap<QuestionControlFocusKey, FocusHandle>>,
    body_scroll: RefCell<HashMap<SessionQuestionDraftKey, ScrollHandle>>,
    last_revealed_focus: RefCell<HashMap<SessionQuestionDraftKey, RevealFocusSlot>>,
    in_flight: Arc<Mutex<HashSet<(String, String)>>>,
    inline_errors: HashMap<(String, String), String>,
    pub status_notice: Option<String>,
}

impl std::fmt::Debug for SessionQuestionDraftStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let in_flight = self
            .in_flight
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        f.debug_struct("SessionQuestionDraftStore")
            .field("drafts", &self.drafts)
            .field("custom_input_focus_count", &self.custom_input_focus.len())
            .field("control_focus_count", &self.control_focus.borrow().len())
            .field("body_scroll_count", &self.body_scroll.borrow().len())
            .field("in_flight", &in_flight)
            .field("inline_errors", &self.inline_errors)
            .field("status_notice", &self.status_notice)
            .finish()
    }
}

impl SessionQuestionDraftStore {
    pub fn with_shared_in_flight(in_flight: Arc<Mutex<HashSet<(String, String)>>>) -> Self {
        Self {
            in_flight,
            ..Self::default()
        }
    }

    pub fn draft_for(&self, key: &SessionQuestionDraftKey) -> Option<&SessionQuestionDraft> {
        self.drafts.get(key)
    }

    pub fn custom_input_focus_handle(
        &self,
        key: &SessionQuestionDraftKey,
        question_id: &str,
    ) -> Option<&FocusHandle> {
        self.custom_input_focus
            .get(&(key.clone(), question_id.to_string()))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn option_focus_handle(
        &self,
        key: &SessionQuestionDraftKey,
        question_index: usize,
        option_index: usize,
    ) -> Option<FocusHandle> {
        self.control_focus
            .borrow()
            .get(&QuestionControlFocusKey::Option(
                key.clone(),
                question_index,
                option_index,
            ))
            .cloned()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn custom_toggle_focus_handle(
        &self,
        key: &SessionQuestionDraftKey,
        question_index: usize,
    ) -> Option<FocusHandle> {
        self.control_focus
            .borrow()
            .get(&QuestionControlFocusKey::CustomToggle(
                key.clone(),
                question_index,
            ))
            .cloned()
    }

    pub fn cancel_focus_handle(&self, key: &SessionQuestionDraftKey) -> Option<FocusHandle> {
        self.control_focus
            .borrow()
            .get(&QuestionControlFocusKey::Cancel(key.clone()))
            .cloned()
    }

    pub fn submit_focus_handle(&self, key: &SessionQuestionDraftKey) -> Option<FocusHandle> {
        self.control_focus
            .borrow()
            .get(&QuestionControlFocusKey::Submit(key.clone()))
            .cloned()
    }

    fn ensure_control_focus<V: 'static>(
        &self,
        key: QuestionControlFocusKey,
        cx: &mut Context<V>,
    ) -> FocusHandle {
        self.control_focus
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    fn ensure_body_scroll(&self, key: &SessionQuestionDraftKey) -> ScrollHandle {
        self.body_scroll
            .borrow_mut()
            .entry(key.clone())
            .or_default()
            .clone()
    }

    fn ensure_last_revealed_focus(&self, key: &SessionQuestionDraftKey) -> RevealFocusSlot {
        self.last_revealed_focus
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| Rc::new(RefCell::new(None)))
            .clone()
    }

    fn register_custom_input_focus(
        &mut self,
        key: &SessionQuestionDraftKey,
        question_id: &str,
        focus_handle: FocusHandle,
    ) {
        self.custom_input_focus
            .insert((key.clone(), question_id.to_string()), focus_handle);
    }

    pub fn is_in_flight(&self, session_id: &str, request_id: &str) -> bool {
        self.in_flight
            .lock()
            .expect("question_in_flight")
            .contains(&(session_id.to_string(), request_id.to_string()))
    }

    pub fn inline_error(&self, session_id: &str, request_id: &str) -> Option<&str> {
        self.inline_errors
            .get(&(session_id.to_string(), request_id.to_string()))
            .map(String::as_str)
    }

    pub fn toggle_option(
        &mut self,
        key: &SessionQuestionDraftKey,
        question: &UserQuestionPrompt,
        option_id: &str,
    ) {
        if !question.options.iter().any(|o| o.id == option_id) {
            return;
        }
        let draft = self.drafts.entry(key.clone()).or_default();
        let entry = draft.per_question.entry(question.id.clone()).or_default();
        if question.multi_select {
            if let Some(pos) = entry
                .selected_option_ids
                .iter()
                .position(|existing| existing == option_id)
            {
                entry.selected_option_ids.remove(pos);
            } else {
                entry.selected_option_ids.push(option_id.to_string());
            }
        } else {
            entry.selected_option_ids.clear();
            entry.selected_option_ids.push(option_id.to_string());
            entry.custom_open = false;
            self.custom_input_focus
                .remove(&(key.clone(), question.id.clone()));
        }
        self.inline_errors
            .remove(&(key.session_id.clone(), key.request_id.clone()));
    }

    pub fn toggle_custom(&mut self, key: &SessionQuestionDraftKey, question: &UserQuestionPrompt) {
        if !question.allow_free_text {
            return;
        }
        let draft = self.drafts.entry(key.clone()).or_default();
        let entry = draft.per_question.entry(question.id.clone()).or_default();
        entry.custom_open = !entry.custom_open;
        if entry.custom_open && !question.multi_select {
            entry.selected_option_ids.clear();
        }
        if !entry.custom_open {
            self.custom_input_focus
                .remove(&(key.clone(), question.id.clone()));
        }
        self.inline_errors
            .remove(&(key.session_id.clone(), key.request_id.clone()));
    }

    pub fn set_custom_text(
        &mut self,
        key: &SessionQuestionDraftKey,
        question: &UserQuestionPrompt,
        text: String,
    ) {
        if !question.allow_free_text {
            return;
        }
        let draft = self.drafts.entry(key.clone()).or_default();
        let entry = draft.per_question.entry(question.id.clone()).or_default();
        entry.custom_open = true;
        if !question.multi_select {
            entry.selected_option_ids.clear();
        }
        entry.custom_text = text;
        self.inline_errors
            .remove(&(key.session_id.clone(), key.request_id.clone()));
    }

    fn apply_option_arrow_key(
        &mut self,
        key: &SessionQuestionDraftKey,
        question: &UserQuestionPrompt,
        current_ix: usize,
        arrow_key: &str,
    ) -> Option<usize> {
        let target_ix = option_arrow_target_index(question.options.len(), current_ix, arrow_key)?;
        if !question.multi_select {
            self.toggle_option(key, question, &question.options[target_ix].id);
        }
        Some(target_ix)
    }

    fn collect_validated_answer(
        &self,
        meta: &SessionQuestionMeta,
        force_open_text_only: bool,
    ) -> Result<RuntimeResponse, SessionQuestionValidationError> {
        let key = meta.draft_key();
        let draft = self.drafts.get(&key);
        let mut raw_answers = BTreeMap::new();
        for q in &meta.questions {
            let mut vals = Vec::new();
            let force_open = force_open_text_only && q.allow_free_text && q.options.is_empty();
            if let Some(q_draft) = draft.and_then(|d| d.per_question.get(&q.id)) {
                for opt_id in &q_draft.selected_option_ids {
                    if q.options.iter().any(|o| &o.id == opt_id) && !vals.contains(opt_id) {
                        vals.push(opt_id.clone());
                    }
                }
                if q.allow_free_text && (q_draft.custom_open || force_open) {
                    if q_draft.custom_text.trim().is_empty() {
                        if vals.is_empty() {
                            return Err(SessionQuestionValidationError::EmptyAnswer(q.id.clone()));
                        }
                    } else if !vals.contains(&q_draft.custom_text) {
                        vals.push(q_draft.custom_text.clone());
                    }
                }
            }
            if vals.is_empty() {
                return Err(SessionQuestionValidationError::MissingAnswer(q.id.clone()));
            }
            raw_answers.insert(q.id.clone(), vals);
        }
        let validated = validate_session_question_answers(&meta.questions, &raw_answers)?;
        Ok(RuntimeResponse::Answer { answers: validated })
    }

    pub fn build_validated_answer(
        &self,
        meta: &SessionQuestionMeta,
        expected_session_id: Option<&str>,
        transcript_item: Option<&UserQuestionItemFields>,
    ) -> Result<RuntimeResponse, SessionQuestionValidationError> {
        meta.verify_for_surface(expected_session_id, transcript_item)?;
        self.collect_validated_answer(meta, false)
    }

    pub(crate) fn build_validated_answer_for_origin(
        &self,
        meta: &SessionQuestionMeta,
        origin: &QuestionCardOrigin,
    ) -> Result<RuntimeResponse, SessionQuestionValidationError> {
        match origin {
            QuestionCardOrigin::Session {
                expected_session_id,
                transcript_item,
            } => self.build_validated_answer(
                meta,
                expected_session_id.as_deref(),
                transcript_item.as_ref(),
            ),
            QuestionCardOrigin::SwarmDecision {
                expected_run_id,
                transcript_item,
            } => {
                meta.verify_for_swarm_decision(
                    expected_run_id.as_deref(),
                    transcript_item.as_ref(),
                )?;
                self.collect_validated_answer(meta, true)
            }
            QuestionCardOrigin::WorkTaskQuestion {
                expected_session_id,
            } => {
                meta.verify_for_work_task_question(expected_session_id.as_deref())?;
                self.collect_validated_answer(meta, true)
            }
        }
    }

    fn begin_submit_inner(
        &mut self,
        meta: &SessionQuestionMeta,
        gate_blocked: bool,
        validate: impl FnOnce(&Self) -> Result<RuntimeResponse, SessionQuestionValidationError>,
    ) -> Result<RuntimeResponse, String> {
        if gate_blocked {
            let msg = "읽기 전용 또는 잠금 상태에서는 질문에 응답할 수 없습니다.".to_string();
            self.inline_errors.insert(
                (meta.session_id.clone(), meta.request_id.clone()),
                msg.clone(),
            );
            return Err(msg);
        }
        let flight_key = (meta.session_id.clone(), meta.request_id.clone());
        if self.is_in_flight(&meta.session_id, &meta.request_id) {
            return Err("이미 응답을 저장하는 중입니다.".to_string());
        }
        match validate(self) {
            Ok(response) => {
                let mut in_flight = self.in_flight.lock().expect("question_in_flight");
                if !in_flight.insert(flight_key.clone()) {
                    return Err("이미 응답을 저장하는 중입니다.".to_string());
                }
                drop(in_flight);
                self.inline_errors.remove(&flight_key);
                Ok(response)
            }
            Err(err) => {
                let msg = err.to_string();
                self.inline_errors.insert(flight_key, msg.clone());
                Err(msg)
            }
        }
    }

    pub fn begin_submit(
        &mut self,
        meta: &SessionQuestionMeta,
        expected_session_id: Option<&str>,
        transcript_item: Option<&UserQuestionItemFields>,
        gate_blocked: bool,
    ) -> Result<RuntimeResponse, String> {
        self.begin_submit_inner(meta, gate_blocked, |store| {
            store.build_validated_answer(meta, expected_session_id, transcript_item)
        })
    }

    pub(crate) fn begin_submit_for_origin(
        &mut self,
        meta: &SessionQuestionMeta,
        origin: &QuestionCardOrigin,
        gate_blocked: bool,
    ) -> Result<RuntimeResponse, String> {
        match origin {
            QuestionCardOrigin::Session {
                expected_session_id,
                transcript_item,
            } => self.begin_submit(
                meta,
                expected_session_id.as_deref(),
                transcript_item.as_ref(),
                gate_blocked,
            ),
            QuestionCardOrigin::SwarmDecision { .. }
            | QuestionCardOrigin::WorkTaskQuestion { .. } => {
                self.begin_submit_inner(meta, gate_blocked, |store| {
                    store.build_validated_answer_for_origin(meta, origin)
                })
            }
        }
    }

    pub fn begin_cancel(
        &mut self,
        meta: &SessionQuestionMeta,
        expected_session_id: Option<&str>,
        transcript_item: Option<&UserQuestionItemFields>,
        gate_blocked: bool,
    ) -> Result<RuntimeResponse, String> {
        if gate_blocked {
            let msg = "읽기 전용 또는 잠금 상태에서는 질문을 취소할 수 없습니다.".to_string();
            self.inline_errors.insert(
                (meta.session_id.clone(), meta.request_id.clone()),
                msg.clone(),
            );
            return Err(msg);
        }
        if let Err(err) = meta.verify_for_surface(expected_session_id, transcript_item) {
            let msg = err.to_string();
            self.inline_errors.insert(
                (meta.session_id.clone(), meta.request_id.clone()),
                msg.clone(),
            );
            return Err(msg);
        }
        let flight_key = (meta.session_id.clone(), meta.request_id.clone());
        let mut in_flight = self.in_flight.lock().expect("question_in_flight");
        if !in_flight.insert(flight_key.clone()) {
            return Err("이미 응답을 저장하는 중입니다.".to_string());
        }
        drop(in_flight);
        self.inline_errors.remove(&flight_key);
        Ok(RuntimeResponse::Cancel)
    }

    pub fn abort_in_flight(&mut self, session_id: &str, request_id: &str, error_message: String) {
        let flight_key = (session_id.to_string(), request_id.to_string());
        self.in_flight
            .lock()
            .expect("question_in_flight")
            .remove(&flight_key);
        self.status_notice = None;
        self.inline_errors.insert(flight_key, error_message);
    }

    pub(crate) fn finish_work_task_request(
        &mut self,
        session_id: &str,
        request_id: &str,
        error_message: Option<String>,
    ) {
        match error_message {
            Some(msg) => self.abort_in_flight(session_id, request_id, msg),
            None => {
                let flight_key = (session_id.to_string(), request_id.to_string());
                self.in_flight
                    .lock()
                    .expect("question_in_flight")
                    .remove(&flight_key);
                self.clear_request_draft(session_id, request_id);
            }
        }
    }

    pub(crate) fn clear_request_draft(&mut self, session_id: &str, request_id: &str) {
        self.drafts
            .retain(|k, _| !(k.session_id == session_id && k.request_id == request_id));
        self.custom_input_focus
            .retain(|(k, _), _| !(k.session_id == session_id && k.request_id == request_id));
        self.control_focus.borrow_mut().retain(|ck, _| {
            let k = ck.draft_key();
            !(k.session_id == session_id && k.request_id == request_id)
        });
        self.body_scroll
            .borrow_mut()
            .retain(|k, _| !(k.session_id == session_id && k.request_id == request_id));
        self.last_revealed_focus
            .borrow_mut()
            .retain(|k, _| !(k.session_id == session_id && k.request_id == request_id));
        self.inline_errors
            .retain(|(sid, req_id), _| !(sid == session_id && req_id == request_id));
    }

    pub fn finish_respond(
        &mut self,
        session_id: &str,
        request_id: &str,
        result: &Result<SessionRequestRespondReceipt, SessionQuestionRespondError>,
    ) {
        let flight_key = (session_id.to_string(), request_id.to_string());
        self.in_flight
            .lock()
            .expect("question_in_flight")
            .remove(&flight_key);
        match result {
            Ok(receipt) => {
                self.clear_request_draft(session_id, request_id);
                self.status_notice = Some(format_question_receipt_notice(receipt));
            }
            Err(err) => {
                self.status_notice = None;
                if err.is_already_settled || err.is_turn_not_active || err.is_not_found {
                    self.clear_request_draft(session_id, request_id);
                }
                self.inline_errors.insert(flight_key, err.message.clone());
            }
        }
    }

    pub fn retain_open(&mut self, open_metas: &[&SessionQuestionMeta]) {
        let in_flight = self.in_flight.lock().expect("question_in_flight").clone();
        let open_keys: HashSet<SessionQuestionDraftKey> =
            open_metas.iter().map(|m| m.draft_key()).collect();
        self.drafts.retain(|k, _| {
            open_keys.contains(k)
                || in_flight.contains(&(k.session_id.clone(), k.request_id.clone()))
        });
        self.custom_input_focus.retain(|(k, _), _| {
            open_keys.contains(k)
                || in_flight.contains(&(k.session_id.clone(), k.request_id.clone()))
        });
        self.control_focus.borrow_mut().retain(|ck, _| {
            let k = ck.draft_key();
            open_keys.contains(k)
                || in_flight.contains(&(k.session_id.clone(), k.request_id.clone()))
        });
        self.body_scroll.borrow_mut().retain(|k, _| {
            open_keys.contains(k)
                || in_flight.contains(&(k.session_id.clone(), k.request_id.clone()))
        });
        self.last_revealed_focus.borrow_mut().retain(|k, _| {
            open_keys.contains(k)
                || in_flight.contains(&(k.session_id.clone(), k.request_id.clone()))
        });
        let open_pairs: HashSet<(String, String)> = open_metas
            .iter()
            .map(|m| (m.session_id.clone(), m.request_id.clone()))
            .collect();
        self.inline_errors
            .retain(|pair, _| open_pairs.contains(pair) || in_flight.contains(pair));
    }
}

pub fn session_question_card_id(surface: &str, request_id: &str) -> ElementId {
    ElementId::Name(format!("session-question-card-{surface}-{request_id}").into())
}

pub fn session_question_option_id(
    surface: &str,
    request_id: &str,
    question_id: &str,
    option_id: &str,
) -> ElementId {
    ElementId::Name(
        format!("session-question-opt-{surface}-{request_id}-{question_id}-{option_id}").into(),
    )
}

pub fn session_question_custom_toggle_id(
    surface: &str,
    request_id: &str,
    question_id: &str,
) -> ElementId {
    ElementId::Name(
        format!("session-question-custom-toggle-{surface}-{request_id}-{question_id}").into(),
    )
}

pub fn session_question_custom_input_id(
    surface: &str,
    request_id: &str,
    question_id: &str,
) -> ElementId {
    ElementId::Name(
        format!("session-question-custom-input-{surface}-{request_id}-{question_id}").into(),
    )
}

pub fn session_question_submit_id(surface: &str, request_id: &str) -> ElementId {
    ElementId::Name(format!("session-question-submit-{surface}-{request_id}").into())
}

pub fn session_question_cancel_id(surface: &str, request_id: &str) -> ElementId {
    ElementId::Name(format!("session-question-cancel-{surface}-{request_id}").into())
}

pub fn session_question_error_id(surface: &str, request_id: &str) -> ElementId {
    ElementId::Name(format!("session-question-error-{surface}-{request_id}").into())
}

fn session_question_body_id(surface: &str, request_id: &str) -> ElementId {
    ElementId::Name(format!("session-question-body-{surface}-{request_id}").into())
}

type TextChangeCallback = Arc<dyn Fn(String, &mut App) + Send + Sync>;
type TextSubmitCallback = Arc<dyn Fn(&mut App) + Send + Sync>;
type FocusRegisterCallback = Arc<dyn Fn(FocusHandle, &mut App) + Send + Sync>;

struct ShapedLogicalLine {
    byte_start: usize,
    byte_end: usize,
    shaped: ShapedLine,
}

struct SessionQuestionTextInputModel {
    focus_handle: FocusHandle,
    buffer: ComposerBuffer,
    on_change: TextChangeCallback,
    on_submit: TextSubmitCallback,
    lines: Vec<ShapedLogicalLine>,
    bounds: Bounds<Pixels>,
}

impl SessionQuestionTextInputModel {
    fn new(
        focus_handle: FocusHandle,
        initial_value: &str,
        on_change: TextChangeCallback,
        on_submit: TextSubmitCallback,
    ) -> Self {
        let mut buffer = ComposerBuffer::new();
        if !initial_value.is_empty() {
            buffer.replace_text_in_range(None, initial_value);
        }
        Self {
            focus_handle,
            buffer,
            on_change,
            on_submit,
            lines: Vec::new(),
            bounds: Bounds::default(),
        }
    }

    fn sync_external(
        &mut self,
        external_value: &str,
        focus_handle: FocusHandle,
        on_change: TextChangeCallback,
        on_submit: TextSubmitCallback,
        window: &Window,
    ) {
        self.focus_handle = focus_handle;
        self.on_change = on_change;
        self.on_submit = on_submit;
        if !self.focus_handle.is_focused(window)
            && !self.buffer.is_composing()
            && self.buffer.text() != external_value
        {
            self.buffer.select_all();
            self.buffer.replace_text_in_range(None, external_value);
        }
    }

    fn emit_change(&self, cx: &mut Context<Self>) {
        let current = self.buffer.text().to_string();
        (self.on_change)(current, &mut *cx);
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.buffer.is_composing() {
            return false;
        }
        let ks = &event.keystroke;
        if is_primary_shortcut_modifier(&ks.modifiers) {
            match ks.key.as_str() {
                "enter" if !event.is_held => {
                    (self.on_submit)(&mut *cx);
                    return true;
                }
                "a" => {
                    self.buffer.select_all();
                    cx.notify();
                    return true;
                }
                "c" => {
                    if let Some(text) = self.buffer.selected_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    return true;
                }
                "x" => {
                    if let Some(text) = self.buffer.cut_selected() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        self.emit_change(cx);
                        cx.notify();
                    }
                    return true;
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
                        self.replace_text_in_range(None, &normalized, window, cx);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        match ks.key.as_str() {
            "tab" if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform => {
                if ks.modifiers.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
                true
            }
            "enter" if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform => {
                self.buffer.insert_newline();
                self.emit_change(cx);
                cx.notify();
                true
            }
            "escape" => {
                window.blur();
                true
            }
            "backspace" => {
                if self.buffer.backspace() {
                    self.emit_change(cx);
                    cx.notify();
                }
                true
            }
            "delete" => {
                if self.buffer.delete() {
                    self.emit_change(cx);
                    cx.notify();
                }
                true
            }
            "left" => {
                self.buffer.move_left_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "right" => {
                self.buffer.move_right_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "up" => {
                self.buffer.move_up_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "down" => {
                self.buffer.move_down_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "home" => {
                self.buffer.move_line_start_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "end" => {
                self.buffer.move_line_end_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn caret_point(&self, byte_offset: usize) -> Point<Pixels> {
        let pad_x = px(space::S2_5U);
        let pad_y = px(space::S2U);
        let line_h = px(type_scale::LH_BODY);
        for (idx, line) in self.lines.iter().enumerate() {
            if byte_offset >= line.byte_start && byte_offset <= line.byte_end {
                let rel = byte_offset - line.byte_start;
                let x = self.bounds.left() + pad_x + line.shaped.x_for_index(rel);
                let y = self.bounds.top() + pad_y + line_h * (idx as f32);
                return point(x, y);
            }
        }
        point(self.bounds.left() + pad_x, self.bounds.top() + pad_y)
    }

    fn move_cursor_to_point(&mut self, pt: Point<Pixels>) {
        if self.buffer.text().is_empty() || self.lines.is_empty() {
            return;
        }
        let pad_x = px(space::S2_5U);
        let pad_y = px(space::S2U);
        let line_h = px(type_scale::LH_BODY);
        let rel_y = (pt.y - (self.bounds.top() + pad_y)).max(Pixels::ZERO);
        let line_idx = ((rel_y / line_h).floor() as usize).min(self.lines.len() - 1);
        let line = &self.lines[line_idx];
        let local_x = (pt.x - (self.bounds.left() + pad_x)).max(Pixels::ZERO);
        let utf8_ix = line.byte_start + line.shaped.closest_index_for_x(local_x);
        self.buffer.set_cursor_utf8(utf8_ix);
    }
}

impl Focusable for SessionQuestionTextInputModel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for SessionQuestionTextInputModel {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.buffer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.selected_text_range_utf16(),
            reversed: self.buffer.is_selection_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.buffer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.unmark_text();
        cx.notify();
        window.refresh();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        self.buffer.replace_text_in_range(range_utf16, &normalized);
        self.emit_change(cx);
        cx.notify();
        window.refresh();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized = new_text.replace("\r\n", "\n").replace('\r', "\n");
        self.buffer
            .replace_and_mark_text_in_range(range_utf16, &normalized, new_selected_range);
        self.emit_change(cx);
        cx.notify();
        window.refresh();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let utf8_ix = self.buffer.range_from_utf16(&range_utf16).end;
        let pt = if self.bounds.size.height > Pixels::ZERO {
            self.caret_point(utf8_ix)
        } else {
            point(
                element_bounds.left() + px(space::S2_5U),
                element_bounds.top() + px(space::S2U),
            )
        };
        Some(Bounds::new(
            pt,
            size(px(space::S3U), px(type_scale::LH_BODY)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.lines.is_empty() {
            return Some(0);
        }
        let pad_x = px(space::S2_5U);
        let pad_y = px(space::S2U);
        let line_h = px(type_scale::LH_BODY);
        let rel_y = (pt.y - (self.bounds.top() + pad_y)).max(Pixels::ZERO);
        let line_idx = ((rel_y / line_h).floor() as usize).min(self.lines.len() - 1);
        let line = &self.lines[line_idx];
        let local_x = (pt.x - (self.bounds.left() + pad_x)).max(Pixels::ZERO);
        let utf8_ix = line.byte_start + line.shaped.closest_index_for_x(local_x);
        Some(self.buffer.utf8_to_utf16_offset(utf8_ix))
    }
}

#[derive(IntoElement)]
struct SessionQuestionTextInput {
    id: ElementId,
    state_id: ElementId,
    focus_handle: FocusHandle,
    external_value: String,
    placeholder: String,
    palette: &'static ThemePalette,
    on_change: TextChangeCallback,
    on_submit: TextSubmitCallback,
    on_focus_ready: FocusRegisterCallback,
}

impl RenderOnce for SessionQuestionTextInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let initial_value = self.external_value.clone();
        let init_focus = self.focus_handle.clone();
        let init_on_change = self.on_change.clone();
        let init_on_submit = self.on_submit.clone();
        let model = window.use_keyed_state(self.state_id, cx, |_, _| {
            SessionQuestionTextInputModel::new(
                init_focus,
                &initial_value,
                init_on_change,
                init_on_submit,
            )
        });
        model.update(cx, |state, _| {
            state.sync_external(
                &self.external_value,
                self.focus_handle.clone(),
                self.on_change,
                self.on_submit,
                window,
            );
        });
        let (focus_handle, line_count) = {
            let state = model.read(cx);
            let lines = state
                .buffer
                .text()
                .split('\n')
                .count()
                .max(self.external_value.split('\n').count())
                .clamp(2, 6) as f32;
            (state.focus_handle.clone(), lines)
        };
        (self.on_focus_ready)(focus_handle.clone(), cx);
        let height = px(type_scale::LH_BODY * line_count + space::S4U);
        let is_focused = focus_handle.is_focused(window);
        let border_color = if is_focused {
            self.palette.active_border()
        } else {
            rgba(self.palette.line)
        };
        let click_focus = focus_handle.clone();
        let click_model = model.clone();
        let key_model = model.clone();

        div()
            .id(self.id)
            .track_focus(&focus_handle)
            .tab_stop(true)
            .tab_index(0)
            .w_full()
            .min_h(height)
            .h(height)
            .rounded(px(radius::legacy::R6))
            .bg(rgb(self.palette.sunk))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(border_color)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    click_focus.focus(window);
                    click_model.update(cx, |state, _| {
                        state.move_cursor_to_point(event.position);
                    });
                    cx.stop_propagation();
                    window.refresh();
                },
            )
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let handled =
                    key_model.update(cx, |state, cx| state.on_key_down(event, window, cx));
                if handled {
                    cx.stop_propagation();
                    window.refresh();
                }
            })
            .child(SessionQuestionTextInputCanvas {
                model,
                focus_handle,
                placeholder: self.placeholder,
                palette: self.palette,
            })
    }
}

struct SessionQuestionTextInputCanvas {
    model: Entity<SessionQuestionTextInputModel>,
    focus_handle: FocusHandle,
    placeholder: String,
    palette: &'static ThemePalette,
}

struct SessionQuestionTextInputPrepaint {
    lines: Vec<ShapedLogicalLine>,
    selection: Range<usize>,
    is_focused: bool,
    is_placeholder: bool,
}

impl IntoElement for SessionQuestionTextInputCanvas {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SessionQuestionTextInputCanvas {
    type RequestLayoutState = ();
    type PrepaintState = SessionQuestionTextInputPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let is_focused = self.focus_handle.is_focused(window);
        let (text, selection, marked) = {
            let state = self.model.read(cx);
            (
                state.buffer.text().to_string(),
                state.buffer.selected_range(),
                state.buffer.marked_range(),
            )
        };
        let is_placeholder = text.is_empty();
        let mut lines = Vec::new();
        if is_placeholder {
            let display: SharedString = self.placeholder.clone().into();
            let runs = build_composer_text_runs(display.len(), true, None, self.palette, false);
            let shaped =
                window
                    .text_system()
                    .shape_line(display, px(type_scale::BODY), &runs, None);
            lines.push(ShapedLogicalLine {
                byte_start: 0,
                byte_end: 0,
                shaped,
            });
        } else {
            let mut offset = 0usize;
            for raw_line in text.split('\n') {
                let byte_start = offset;
                let byte_end = byte_start + raw_line.len();
                let line_marked = marked.as_ref().and_then(|m| {
                    let s = m.start.max(byte_start);
                    let e = m.end.min(byte_end);
                    if s < e {
                        Some((s - byte_start)..(e - byte_start))
                    } else {
                        None
                    }
                });
                let runs = build_composer_text_runs(
                    raw_line.len(),
                    false,
                    line_marked.as_ref(),
                    self.palette,
                    false,
                );
                let shaped = window.text_system().shape_line(
                    raw_line.to_string().into(),
                    px(type_scale::BODY),
                    &runs,
                    None,
                );
                lines.push(ShapedLogicalLine {
                    byte_start,
                    byte_end,
                    shaped,
                });
                offset = byte_end + 1;
            }
        }
        self.model.update(cx, |state, _| {
            state.lines = lines
                .iter()
                .map(|l| ShapedLogicalLine {
                    byte_start: l.byte_start,
                    byte_end: l.byte_end,
                    shaped: l.shaped.clone(),
                })
                .collect();
            state.bounds = bounds;
        });
        SessionQuestionTextInputPrepaint {
            lines,
            selection,
            is_focused,
            is_placeholder,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if prepaint.is_focused {
            window.handle_input(
                &self.focus_handle,
                ElementInputHandler::new(bounds, self.model.clone()),
                cx,
            );
        }
        let pad_x = px(space::S2_5U);
        let pad_y = px(space::S2U);
        let line_h = px(type_scale::LH_BODY);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (idx, line) in prepaint.lines.iter().enumerate() {
                let origin = point(
                    bounds.left() + pad_x,
                    bounds.top() + pad_y + line_h * (idx as f32),
                );
                if prepaint.is_focused && !prepaint.is_placeholder && !prepaint.selection.is_empty()
                {
                    let s = prepaint.selection.start.max(line.byte_start);
                    let e = prepaint.selection.end.min(line.byte_end);
                    if s < e {
                        let x0 = origin.x + line.shaped.x_for_index(s - line.byte_start);
                        let x1 = origin.x + line.shaped.x_for_index(e - line.byte_start);
                        window.paint_quad(gpui::fill(
                            Bounds::new(point(x0, origin.y), size(x1 - x0, line_h)),
                            rgba(self.palette.ime_bg),
                        ));
                    }
                }
                let _ = line.shaped.paint(origin, line_h, window, cx);
                if prepaint.is_focused
                    && prepaint.selection.is_empty()
                    && (prepaint.is_placeholder
                        || (prepaint.selection.end >= line.byte_start
                            && prepaint.selection.end <= line.byte_end))
                {
                    let caret_x = if prepaint.is_placeholder {
                        origin.x
                    } else {
                        origin.x
                            + line
                                .shaped
                                .x_for_index(prepaint.selection.end - line.byte_start)
                    };
                    window.paint_quad(gpui::fill(
                        Bounds::new(point(caret_x, origin.y), size(px(border::THICK), line_h)),
                        rgb(self.palette.term_cursor),
                    ));
                }
            }
        });
    }
}

pub struct SessionQuestionCardConfig<V: 'static> {
    pub surface: &'static str,
    pub expected_session_id: Option<String>,
    pub transcript_item: Option<UserQuestionItemFields>,
    pub gate_blocked: bool,
    pub body_max_height_px: Option<f32>,
    pub palette: &'static ThemePalette,
    pub draft_store: fn(&V) -> &SessionQuestionDraftStore,
    pub draft_store_mut: fn(&mut V) -> &mut SessionQuestionDraftStore,
    pub on_respond: SessionQuestionRespondHandler,
}

fn reveal_delta_y(viewport: Bounds<Pixels>, target: Bounds<Pixels>) -> Pixels {
    if viewport.size.height <= Pixels::ZERO {
        return Pixels::ZERO;
    }
    if target.top() < viewport.top() {
        return viewport.top() - target.top();
    }
    if target.bottom() > viewport.bottom() {
        return (viewport.bottom() - target.bottom()).max(viewport.top() - target.top());
    }
    Pixels::ZERO
}

fn wrap_scroll_reveal(
    child: impl IntoElement,
    focus_handle: FocusHandle,
    scroll: Option<&ScrollHandle>,
    last_revealed: Option<&RevealFocusSlot>,
) -> gpui::AnyElement {
    let (Some(scroll), Some(last_revealed)) = (scroll, last_revealed) else {
        return child.into_any_element();
    };
    let scroll = scroll.clone();
    let last_revealed = Rc::clone(last_revealed);
    div()
        .w_full()
        .on_children_prepainted(move |children, window, _| {
            let Some(target_bounds) = children.first().copied() else {
                return;
            };
            if !focus_handle.is_focused(window) {
                return;
            }
            let viewport = scroll.bounds();
            if viewport.size.height <= Pixels::ZERO {
                return;
            }
            let mut last = last_revealed.borrow_mut();
            if last.as_ref() == Some(&focus_handle) {
                return;
            }
            *last = Some(focus_handle.clone());
            let delta = reveal_delta_y(viewport, target_bounds);
            if delta != Pixels::ZERO {
                let offset = scroll.offset();
                let max_y = scroll.max_offset().height.max(Pixels::ZERO);
                let next_y = (offset.y + delta).clamp(-max_y, Pixels::ZERO);
                if next_y != offset.y {
                    scroll.set_offset(point(offset.x, next_y));
                    window.request_animation_frame();
                }
            }
        })
        .child(child)
        .into_any_element()
}

fn handle_tab_key(event: &KeyDownEvent, window: &mut Window) -> bool {
    let ks = &event.keystroke;
    if ks.key == "tab" && !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
        if ks.modifiers.shift {
            window.focus_prev();
        } else {
            window.focus_next();
        }
        window.refresh();
        true
    } else {
        false
    }
}

fn is_plain_activation_key(event: &KeyDownEvent) -> bool {
    let ks = &event.keystroke;
    !event.is_held
        && !ks.modifiers.control
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && matches!(ks.key.as_str(), "enter" | "space")
}

fn has_no_shortcut_modifiers(event: &KeyDownEvent) -> bool {
    let mods = &event.keystroke.modifiers;
    !mods.control && !mods.alt && !mods.platform
}

#[inline]
fn option_arrow_target_index(opt_count: usize, current_ix: usize, key: &str) -> Option<usize> {
    if opt_count == 0 {
        return None;
    }
    let current = current_ix % opt_count;
    match key {
        "down" | "right" => Some((current + 1) % opt_count),
        "up" | "left" => Some((current + opt_count - 1) % opt_count),
        _ => None,
    }
}

fn dispatch_question_submit<V: 'static>(
    this: &mut V,
    draft_store_mut: fn(&mut V) -> &mut SessionQuestionDraftStore,
    meta: &SessionQuestionMeta,
    origin: &QuestionCardOrigin,
    gate_blocked: bool,
    on_respond: &SessionQuestionRespondHandler,
) {
    if let Ok(payload) = draft_store_mut(this).begin_submit_for_origin(meta, origin, gate_blocked)
        && let Err(err_msg) = on_respond(
            meta.inbox_id.clone(),
            meta.session_id.clone(),
            meta.request_id.clone(),
            payload,
        )
    {
        draft_store_mut(this).abort_in_flight(&meta.session_id, &meta.request_id, err_msg);
    }
}

fn dispatch_question_cancel<V: 'static>(
    this: &mut V,
    draft_store_mut: fn(&mut V) -> &mut SessionQuestionDraftStore,
    meta: &SessionQuestionMeta,
    expected_session_id: Option<&str>,
    transcript_item: Option<&UserQuestionItemFields>,
    gate_blocked: bool,
    on_respond: &SessionQuestionRespondHandler,
) {
    if let Ok(payload) =
        draft_store_mut(this).begin_cancel(meta, expected_session_id, transcript_item, gate_blocked)
        && let Err(err_msg) = on_respond(
            meta.inbox_id.clone(),
            meta.session_id.clone(),
            meta.request_id.clone(),
            payload,
        )
    {
        draft_store_mut(this).abort_in_flight(&meta.session_id, &meta.request_id, err_msg);
    }
}

pub fn render_session_question_card<V: 'static>(
    meta: &SessionQuestionMeta,
    view: &V,
    config: SessionQuestionCardConfig<V>,
    cx: &mut Context<V>,
) -> Div {
    let origin = QuestionCardOrigin::Session {
        expected_session_id: config.expected_session_id.clone(),
        transcript_item: config.transcript_item.clone(),
    };
    render_question_card_with_origin(meta, origin, view, config, cx)
}

pub(crate) fn render_swarm_decision_card<V: 'static>(
    question: &LinkedSliceQuestion,
    view: &V,
    config: SessionQuestionCardConfig<V>,
    cx: &mut Context<V>,
) -> Div {
    let origin = QuestionCardOrigin::SwarmDecision {
        expected_run_id: config.expected_session_id.clone(),
        transcript_item: config.transcript_item.clone(),
    };
    render_question_card_with_origin(&question.meta, origin, view, config, cx)
}

pub(crate) fn render_work_task_question_card<V: 'static>(
    meta: &SessionQuestionMeta,
    view: &V,
    config: SessionQuestionCardConfig<V>,
    cx: &mut Context<V>,
) -> Div {
    let origin = QuestionCardOrigin::WorkTaskQuestion {
        expected_session_id: config.expected_session_id.clone(),
    };
    render_question_card_with_origin(meta, origin, view, config, cx)
}

fn render_question_card_with_origin<V: 'static>(
    meta: &SessionQuestionMeta,
    origin: QuestionCardOrigin,
    view: &V,
    config: SessionQuestionCardConfig<V>,
    cx: &mut Context<V>,
) -> Div {
    let palette = config.palette;
    let store = (config.draft_store)(view);
    let draft_key = meta.draft_key();
    let draft = store.draft_for(&draft_key).cloned().unwrap_or_default();
    let is_in_flight = store.is_in_flight(&meta.session_id, &meta.request_id);
    let inline_error = store
        .inline_error(&meta.session_id, &meta.request_id)
        .map(ToString::to_string);
    let verification = meta.verify_for_origin(&origin);
    let can_interact = verification.is_ok() && !config.gate_blocked && !is_in_flight;
    let (submit_bg, submit_fg) = primary_action_style(palette, can_interact);
    let draft_store = config.draft_store;
    let draft_store_mut = config.draft_store_mut;
    let view_entity = cx.entity();

    let mut card = amber_rimmed_card(palette)
        .id(session_question_card_id(config.surface, &meta.request_id))
        .flex_shrink_0()
        .w_full()
        .px(px(space::S4U))
        .py(px(space::S3_5U))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.needs))
                                .child("?"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.needs))
                                .child("질문 응답 필요"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(desk_protocol::format_visible_bidi_and_invisible(
                            &meta.title,
                        )),
                ),
        )
        .when(
            desk_protocol::contains_visible_bidi_or_invisible(&meta.title)
                || meta.questions.iter().any(|q| {
                    q.header
                        .as_deref()
                        .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
                        || desk_protocol::contains_visible_bidi_or_invisible(&q.question)
                        || q.options.iter().any(|opt| {
                            desk_protocol::contains_visible_bidi_or_invisible(&opt.label)
                                || opt
                                    .description
                                    .as_deref()
                                    .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
                        })
                }),
            |d| {
                d.children(crate::ui_components::nara::render_approval_warning(
                    crate::ui_components::nara::ApprovalWarningSpec {
                        request_id: format!("question-card-{}", meta.request_id),
                        reasons: vec![crate::ui_components::nara::ApprovalWarningReason::new(
                            crate::ui_components::nara::ApprovalWarningKind::HiddenChars,
                            crate::thread_pane::session_tool_approvals::HIDDEN_BIDI_NOTICE,
                        )],
                        raw_expanded: false,
                        lang: crate::ui_components::nara::NaraDisplayLang::Ko,
                        review_action_label: None,
                        on_toggle_raw: None,
                        on_review: None,
                    },
                    palette,
                ))
            },
        );

    if let Err(err) = verification {
        return div().w_full().flex_shrink_0().child(
            card.child(
                div()
                    .id(session_question_error_id(config.surface, &meta.request_id))
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(palette.tint_bg(palette.failed))
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(palette.tint_border(palette.failed))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(err.to_string()),
            ),
        );
    }

    let body_scroll = config
        .body_max_height_px
        .map(|_| store.ensure_body_scroll(&draft_key));
    let last_revealed = config
        .body_max_height_px
        .map(|_| store.ensure_last_revealed_focus(&draft_key));
    let active_body_scroll = body_scroll.as_ref().filter(|_| can_interact);
    let active_last_revealed = last_revealed.as_ref().filter(|_| can_interact);
    let mut body_focus_handles: Vec<FocusHandle> = Vec::new();
    let mut questions_col = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S3U));

    for (q_ix, question) in meta.questions.iter().enumerate() {
        let q_draft = draft
            .per_question
            .get(&question.id)
            .cloned()
            .unwrap_or_default();
        let mut q_section = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .p(px(space::S3U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2));

        if let Some(header) = question
            .header
            .as_deref()
            .map(desk_protocol::trim_ascii_whitespace)
            .filter(|s| !s.is_empty())
        {
            q_section = q_section.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg3))
                    .child(desk_protocol::format_visible_bidi_and_invisible(header)),
            );
        }

        q_section = q_section.child(
            div()
                .w_full()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg))
                .child(desk_protocol::format_visible_bidi_and_invisible(
                    &question.question,
                )),
        );

        let opt_handles: Rc<[FocusHandle]> = (0..question.options.len())
            .map(|opt_ix| {
                store.ensure_control_focus(
                    QuestionControlFocusKey::Option(draft_key.clone(), q_ix, opt_ix),
                    cx,
                )
            })
            .collect();

        let mut options_col = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U));
        for (opt_ix, opt) in question.options.iter().enumerate() {
            let selected = q_draft.selected_option_ids.iter().any(|id| id == &opt.id);
            let opt_id_click = opt.id.clone();
            let opt_id_key = opt.id.clone();
            let key_click = draft_key.clone();
            let key_key = draft_key.clone();
            let q_click = question.clone();
            let q_key = question.clone();
            let opt_focus = opt_handles[opt_ix].clone();
            let opt_focus_click = opt_focus.clone();
            let opt_focus_reveal = opt_focus.clone();
            if can_interact {
                body_focus_handles.push(opt_focus.clone());
            }
            let opt_handles_key = Rc::clone(&opt_handles);

            let mut opt_btn = div()
                .id(session_question_option_id(
                    config.surface,
                    &meta.request_id,
                    &question.id,
                    &opt.id,
                ))
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(if selected {
                    palette.tint_bg(palette.needs)
                } else {
                    rgb(palette.s1)
                })
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .when(can_interact, |d| {
                    d.track_focus(&opt_focus)
                        .tab_stop(true)
                        .tab_index(0)
                        .focus(|s| s.bg(rgb(palette.s3)))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            opt_focus_click.focus(window);
                            cx.stop_propagation();
                            draft_store_mut(this).toggle_option(
                                &key_click,
                                &q_click,
                                &opt_id_click,
                            );
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                            if handle_tab_key(event, window) {
                                cx.stop_propagation();
                                return;
                            }
                            if is_plain_activation_key(event) {
                                cx.stop_propagation();
                                draft_store_mut(this).toggle_option(&key_key, &q_key, &opt_id_key);
                                cx.notify();
                                return;
                            }
                            if !has_no_shortcut_modifiers(event) {
                                return;
                            }
                            if let Some(target_ix) = draft_store_mut(this).apply_option_arrow_key(
                                &key_key,
                                &q_key,
                                opt_ix,
                                event.keystroke.key.as_str(),
                            ) {
                                cx.stop_propagation();
                                if let Some(target_focus) = opt_handles_key.get(target_ix) {
                                    target_focus.focus(window);
                                }
                                cx.notify();
                            }
                        }))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(if selected {
                                    rgb(palette.needs)
                                } else {
                                    rgb(palette.fg4)
                                })
                                .child(if question.multi_select {
                                    if selected { "☑" } else { "☐" }
                                } else if selected {
                                    "◉"
                                } else {
                                    "○"
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::UI))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(palette.fg))
                                .child(desk_protocol::format_visible_bidi_and_invisible(
                                    &opt.label,
                                )),
                        ),
                );
            if let Some(desc) = opt
                .description
                .as_deref()
                .map(desk_protocol::trim_ascii_whitespace)
                .filter(|s| !s.is_empty())
            {
                opt_btn = opt_btn.child(
                    div()
                        .pl(px(space::S4U))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(desk_protocol::format_visible_bidi_and_invisible(desc)),
                );
            }
            options_col = options_col.child(wrap_scroll_reveal(
                opt_btn,
                opt_focus_reveal,
                active_body_scroll,
                active_last_revealed,
            ));
        }
        if !question.options.is_empty() {
            q_section = q_section.child(options_col);
        }

        if question.allow_free_text {
            let force_custom_open = origin.forces_free_text_open(question);
            let custom_open = force_custom_open || q_draft.custom_open;
            if !force_custom_open {
                let key_toggle = draft_key.clone();
                let q_toggle = question.clone();
                let key_toggle_key = draft_key.clone();
                let q_toggle_key = question.clone();
                let toggle_focus = store.ensure_control_focus(
                    QuestionControlFocusKey::CustomToggle(draft_key.clone(), q_ix),
                    cx,
                );
                let toggle_focus_click = toggle_focus.clone();
                let toggle_focus_reveal = toggle_focus.clone();
                if can_interact {
                    body_focus_handles.push(toggle_focus.clone());
                }
                q_section = q_section.child(wrap_scroll_reveal(
                    div()
                        .id(session_question_custom_toggle_id(
                            config.surface,
                            &meta.request_id,
                            &question.id,
                        ))
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(if custom_open {
                            palette.tint_bg(palette.needs)
                        } else {
                            rgb(palette.s1)
                        })
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .when(can_interact, |d| {
                            d.track_focus(&toggle_focus)
                                .tab_stop(true)
                                .tab_index(0)
                                .focus(|s| s.bg(rgb(palette.s3)))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    toggle_focus_click.focus(window);
                                    cx.stop_propagation();
                                    draft_store_mut(this).toggle_custom(&key_toggle, &q_toggle);
                                    cx.notify();
                                }))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, window, cx| {
                                        if handle_tab_key(event, window) {
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if is_plain_activation_key(event) {
                                            cx.stop_propagation();
                                            draft_store_mut(this)
                                                .toggle_custom(&key_toggle_key, &q_toggle_key);
                                            cx.notify();
                                        }
                                    },
                                ))
                        })
                        .child(if custom_open {
                            "직접 답변 입력 중"
                        } else {
                            "직접 답변 입력"
                        }),
                    toggle_focus_reveal,
                    active_body_scroll,
                    active_last_revealed,
                ));
            }

            if custom_open && can_interact {
                let entity_change = view_entity.clone();
                let key_change = draft_key.clone();
                let q_change = question.clone();
                let on_change: TextChangeCallback = Arc::new(move |text, app| {
                    entity_change.update(app, |this, cx| {
                        draft_store_mut(this).set_custom_text(&key_change, &q_change, text);
                        cx.notify();
                    });
                });

                let entity_submit = view_entity.clone();
                let meta_submit = meta.clone();
                let origin_submit = origin.clone();
                let gate_submit = config.gate_blocked;
                let respond_submit = config.on_respond.clone();
                let on_submit: TextSubmitCallback = Arc::new(move |app| {
                    entity_submit.update(app, |this, cx| {
                        dispatch_question_submit(
                            this,
                            draft_store_mut,
                            &meta_submit,
                            &origin_submit,
                            gate_submit,
                            &respond_submit,
                        );
                        cx.notify();
                    });
                });

                let entity_focus = view_entity.clone();
                let key_focus = draft_key.clone();
                let qid_focus = question.id.clone();
                let on_focus_ready: FocusRegisterCallback = Arc::new(move |handle, app| {
                    let already_registered = draft_store(entity_focus.read(app))
                        .custom_input_focus_handle(&key_focus, &qid_focus)
                        .is_some_and(|existing| *existing == handle);
                    if !already_registered {
                        entity_focus.update(app, |this, _| {
                            draft_store_mut(this)
                                .register_custom_input_focus(&key_focus, &qid_focus, handle);
                        });
                    }
                });

                let input_focus = store.ensure_control_focus(
                    QuestionControlFocusKey::CustomInput(draft_key.clone(), question.id.clone()),
                    cx,
                );
                let input_focus_reveal = input_focus.clone();
                body_focus_handles.push(input_focus.clone());
                q_section = q_section.child(wrap_scroll_reveal(
                    SessionQuestionTextInput {
                        id: session_question_custom_input_id(
                            config.surface,
                            &meta.request_id,
                            &question.id,
                        ),
                        state_id: ElementId::Name(
                            format!(
                                "session-question-custom-input-state-{}-{}-{}-{}-{}",
                                config.surface,
                                meta.session_id,
                                meta.request_id,
                                meta.item_id,
                                question.id
                            )
                            .into(),
                        ),
                        focus_handle: input_focus,
                        external_value: q_draft.custom_text.clone(),
                        placeholder:
                            crate::ui_components::nara::QUESTION_PLACEHOLDER_WITH_OPTIONS_KO
                                .to_string(),
                        palette,
                        on_change,
                        on_submit,
                        on_focus_ready,
                    },
                    input_focus_reveal,
                    active_body_scroll,
                    active_last_revealed,
                ));
            } else if custom_open {
                q_section = q_section.child(
                    div()
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.sunk))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::BODY))
                        .text_color(rgb(palette.fg2))
                        .child(q_draft.custom_text.clone()),
                );
            }
        }

        questions_col = questions_col.child(q_section);
    }

    if let (Some(max_h), Some(scroll), Some(last_revealed)) =
        (config.body_max_height_px, body_scroll, last_revealed)
    {
        card = card.child(
            div()
                .on_children_prepainted(move |_, window, _| {
                    if !body_focus_handles.iter().any(|h| h.is_focused(window)) {
                        *last_revealed.borrow_mut() = None;
                    }
                })
                .id(session_question_body_id(config.surface, &meta.request_id))
                .block()
                .w_full()
                .min_h_0()
                .max_h(px(max_h))
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .child(questions_col),
        );
    } else {
        card = card.child(questions_col);
    }

    if let Some(err_msg) = inline_error {
        card = card.child(
            div()
                .id(session_question_error_id(config.surface, &meta.request_id))
                .flex_shrink_0()
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(palette.tint_bg(palette.failed))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(palette.tint_border(palette.failed))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.failed))
                .child(err_msg),
        );
    }

    let submit_focus =
        store.ensure_control_focus(QuestionControlFocusKey::Submit(draft_key.clone()), cx);
    let submit_focus_click = submit_focus.clone();

    let meta_submit_btn = meta.clone();
    let origin_submit_btn = origin.clone();
    let gate_btn = config.gate_blocked;
    let respond_btn = config.on_respond.clone();

    let meta_submit_key = meta.clone();
    let origin_submit_key = origin.clone();
    let respond_submit_key = config.on_respond.clone();

    let mut actions_row = div()
        .flex_shrink_0()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(space::S2U));

    if let QuestionCardOrigin::Session {
        expected_session_id,
        transcript_item,
    } = origin
    {
        let (cancel_fg, cancel_bg, cancel_border) = danger_pill_colors(palette);
        let cancel_focus =
            store.ensure_control_focus(QuestionControlFocusKey::Cancel(draft_key), cx);
        let cancel_focus_click = cancel_focus.clone();

        let meta_cancel_btn = meta.clone();
        let expected_sid_cancel = expected_session_id.clone();
        let transcript_cancel = transcript_item.clone();
        let gate_cancel = config.gate_blocked;
        let respond_cancel = config.on_respond.clone();

        let meta_cancel_key = meta.clone();
        let expected_sid_cancel_key = expected_session_id;
        let transcript_cancel_key = transcript_item;
        let respond_cancel_key = config.on_respond;

        actions_row = actions_row.child(
            div()
                .id(session_question_cancel_id(config.surface, &meta.request_id))
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(cancel_bg)
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(cancel_border)
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cancel_fg)
                .when(can_interact, |d| {
                    d.track_focus(&cancel_focus)
                        .tab_stop(true)
                        .tab_index(0)
                        .focus(|s| s.shadow(palette.lift_2()))
                        .cursor_pointer()
                        .hover(|s| s.shadow(palette.lift_2()))
                        .active(|s| s.shadow(palette.lift_1()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cancel_focus_click.focus(window);
                            cx.stop_propagation();
                            dispatch_question_cancel(
                                this,
                                draft_store_mut,
                                &meta_cancel_btn,
                                expected_sid_cancel.as_deref(),
                                transcript_cancel.as_ref(),
                                gate_cancel,
                                &respond_cancel,
                            );
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                            if handle_tab_key(event, window) {
                                cx.stop_propagation();
                                return;
                            }
                            if is_plain_activation_key(event) {
                                cx.stop_propagation();
                                dispatch_question_cancel(
                                    this,
                                    draft_store_mut,
                                    &meta_cancel_key,
                                    expected_sid_cancel_key.as_deref(),
                                    transcript_cancel_key.as_ref(),
                                    gate_cancel,
                                    &respond_cancel_key,
                                );
                                cx.notify();
                            }
                        }))
                })
                .child("취소"),
        );
    }

    actions_row = actions_row.child(
        div()
            .id(session_question_submit_id(config.surface, &meta.request_id))
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S3_5U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(submit_bg)
            .shadow(palette.lift_1())
            .text_size(px(type_scale::UI))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(submit_fg)
            .when(can_interact, |d| {
                d.track_focus(&submit_focus)
                    .tab_stop(true)
                    .tab_index(0)
                    .focus(|s| s.shadow(palette.lift_2()))
                    .cursor_pointer()
                    .hover(|s| s.shadow(palette.lift_2()))
                    .active(|s| s.shadow(palette.lift_1()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        submit_focus_click.focus(window);
                        cx.stop_propagation();
                        dispatch_question_submit(
                            this,
                            draft_store_mut,
                            &meta_submit_btn,
                            &origin_submit_btn,
                            gate_btn,
                            &respond_btn,
                        );
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if handle_tab_key(event, window) {
                            cx.stop_propagation();
                            return;
                        }
                        if is_plain_activation_key(event) {
                            cx.stop_propagation();
                            dispatch_question_submit(
                                this,
                                draft_store_mut,
                                &meta_submit_key,
                                &origin_submit_key,
                                gate_btn,
                                &respond_submit_key,
                            );
                            cx.notify();
                        }
                    }))
            })
            .child(if is_in_flight {
                "응답 저장 중…"
            } else {
                "답변 전송"
            }),
    );

    div()
        .w_full()
        .flex_shrink_0()
        .child(card.child(actions_row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::UserQuestionOption;
    use desk_protocol::orchestration::swarm_batches::MAX_SWARM_ACTION_KEY_LEN;

    fn sample_meta() -> SessionQuestionMeta {
        SessionQuestionMeta {
            inbox_id: "inb-q-1".to_string(),
            session_id: "sess-1".to_string(),
            request_id: "req-q-1".to_string(),
            item_id: "item-q-1".to_string(),
            title: "설정 변경".to_string(),
            body: "기존 설정을 유지할까요?".to_string(),
            questions: vec![
                UserQuestionPrompt {
                    id: "config_mode".to_string(),
                    header: Some("설정".to_string()),
                    question: "기존 설정을 유지할까요?".to_string(),
                    options: vec![
                        UserQuestionOption {
                            id: "keep".to_string(),
                            label: "유지".to_string(),
                            description: None,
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
            ],
        }
    }

    #[test]
    fn opening_custom_input_does_not_submit_and_preserves_multiline_korean_retry() {
        let meta = sample_meta();
        let key = meta.draft_key();
        let mut store = SessionQuestionDraftStore::default();

        store.toggle_custom(&key, &meta.questions[0]);
        assert!(!store.is_in_flight(&meta.session_id, &meta.request_id));
        assert!(
            store
                .build_validated_answer(&meta, Some("sess-1"), None)
                .is_err()
        );

        store.set_custom_text(
            &key,
            &meta.questions[0],
            "첫 줄 한글 답변\n둘째 줄 세부 조건".to_string(),
        );
        store.toggle_option(&key, &meta.questions[1], "local");

        let payload = store
            .begin_submit(&meta, Some("sess-1"), None, false)
            .expect("valid multi-key payload");
        assert_eq!(
            payload,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([
                    (
                        "config_mode".to_string(),
                        vec!["첫 줄 한글 답변\n둘째 줄 세부 조건".to_string()],
                    ),
                    ("rollout_scope".to_string(), vec!["local".to_string()]),
                ])
            }
        );
        assert!(store.is_in_flight(&meta.session_id, &meta.request_id));
        assert!(
            store
                .begin_submit(&meta, Some("sess-1"), None, false)
                .is_err()
        );

        store.finish_respond(
            &meta.session_id,
            &meta.request_id,
            &Err(SessionQuestionRespondError::plain(
                "temporary network error",
            )),
        );
        assert!(!store.is_in_flight(&meta.session_id, &meta.request_id));
        assert_eq!(
            store
                .draft_for(&key)
                .and_then(|d| d.per_question.get("config_mode"))
                .map(|q| q.custom_text.as_str()),
            Some("첫 줄 한글 답변\n둘째 줄 세부 조건")
        );

        let retry_payload = store
            .begin_submit(&meta, Some("sess-1"), None, false)
            .expect("retry succeeds with preserved draft");
        assert_eq!(retry_payload, payload);

        store.finish_respond(
            &meta.session_id,
            &meta.request_id,
            &Ok(SessionRequestRespondReceipt {
                ok: true,
                status: InboxItemStatus::Resolved,
                seq: 21,
                session_id: "sess-1".to_string(),
                request_id: "req-q-1".to_string(),
                idempotent_replay: false,
                settled_inbox_count: 1,
                runtime_resumed: false,
            }),
        );
        assert!(store.draft_for(&key).is_none());
        let notice = store.status_notice.as_deref().unwrap_or("");
        assert!(notice.contains("저장되었습니다"));
        assert!(!notice.contains("재개되었습니다"));
    }

    #[test]
    fn rejects_unregistered_option_and_custom_when_disallowed_and_supports_keyboard_cycle() {
        let meta = sample_meta();
        let key = meta.draft_key();
        let mut store = SessionQuestionDraftStore::default();

        store.toggle_option(&key, &meta.questions[0], "유지");
        assert!(store.draft_for(&key).is_none());

        store.toggle_custom(&key, &meta.questions[1]);
        store.set_custom_text(&key, &meta.questions[1], "임의 값".to_string());
        assert!(store.draft_for(&key).is_none());

        let q0_ix = store
            .apply_option_arrow_key(&key, &meta.questions[0], 0, "down")
            .expect("down moves to second option");
        assert_eq!(q0_ix, 1);
        let q0_wrap = store
            .apply_option_arrow_key(&key, &meta.questions[0], q0_ix, "down")
            .expect("down wraps to first option");
        assert_eq!(q0_wrap, 0);
        let q0_final = store
            .apply_option_arrow_key(&key, &meta.questions[0], q0_wrap, "right")
            .expect("right moves to second option");
        assert_eq!(q0_final, 1);

        let q1_wrap = store
            .apply_option_arrow_key(&key, &meta.questions[1], 0, "up")
            .expect("up wraps to last option");
        assert_eq!(q1_wrap, 1);

        let payload = store
            .build_validated_answer(&meta, Some("sess-1"), None)
            .expect("keyboard selection");
        assert_eq!(
            payload,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([
                    ("config_mode".to_string(), vec!["change".to_string()]),
                    ("rollout_scope".to_string(), vec!["all".to_string()]),
                ])
            }
        );

        let mut multi_meta = sample_meta();
        multi_meta.questions[0].multi_select = true;
        let multi_key = multi_meta.draft_key();
        let mut multi_store = SessionQuestionDraftStore::default();

        let multi_ix = multi_store
            .apply_option_arrow_key(&multi_key, &multi_meta.questions[0], 0, "down")
            .expect("multi-select down moves focus");
        assert_eq!(multi_ix, 1);
        assert!(multi_store.draft_for(&multi_key).is_none());

        let multi_wrap = multi_store
            .apply_option_arrow_key(&multi_key, &multi_meta.questions[0], multi_ix, "down")
            .expect("multi-select down wraps focus");
        assert_eq!(multi_wrap, 0);
        assert!(multi_store.draft_for(&multi_key).is_none());

        let multi_up = multi_store
            .apply_option_arrow_key(&multi_key, &multi_meta.questions[0], multi_wrap, "up")
            .expect("multi-select up wraps focus");
        assert_eq!(multi_up, 1);
        assert!(multi_store.draft_for(&multi_key).is_none());

        multi_store.toggle_option(
            &multi_key,
            &multi_meta.questions[0],
            &multi_meta.questions[0].options[multi_up].id,
        );
        let multi_left = multi_store
            .apply_option_arrow_key(&multi_key, &multi_meta.questions[0], multi_up, "left")
            .expect("multi-select left moves focus");
        assert_eq!(multi_left, 0);
        assert_eq!(
            multi_store
                .draft_for(&multi_key)
                .and_then(|d| d.per_question.get("config_mode"))
                .map(|q| q.selected_option_ids.clone()),
            Some(vec!["change".to_string()])
        );

        multi_store.toggle_option(
            &multi_key,
            &multi_meta.questions[0],
            &multi_meta.questions[0].options[multi_left].id,
        );
        assert_eq!(
            multi_store
                .draft_for(&multi_key)
                .and_then(|d| d.per_question.get("config_mode"))
                .map(|q| q.selected_option_ids.clone()),
            Some(vec!["change".to_string(), "keep".to_string()])
        );
    }

    #[test]
    fn cancel_and_readonly_and_stale_session_guards() {
        let meta = sample_meta();
        let mut store = SessionQuestionDraftStore::default();

        assert!(
            store
                .begin_cancel(&meta, Some("sess-1"), None, true)
                .is_err()
        );
        assert!(
            store
                .begin_cancel(&meta, Some("sess-other"), None, false)
                .is_err()
        );

        let cancel = store
            .begin_cancel(&meta, Some("sess-1"), None, false)
            .expect("valid cancel");
        assert_eq!(cancel, RuntimeResponse::Cancel);
    }

    #[test]
    fn shared_in_flight_blocks_cross_store_submit_and_abort_rolls_back() {
        let meta = sample_meta();
        let key = meta.draft_key();
        let shared = Arc::new(Mutex::new(HashSet::new()));
        let mut inbox_store = SessionQuestionDraftStore::with_shared_in_flight(shared.clone());
        let mut thread_store = SessionQuestionDraftStore::with_shared_in_flight(shared);

        inbox_store.toggle_option(&key, &meta.questions[0], "keep");
        inbox_store.toggle_option(&key, &meta.questions[1], "local");
        thread_store.toggle_option(&key, &meta.questions[0], "change");
        thread_store.toggle_option(&key, &meta.questions[1], "all");

        let _ = thread_store
            .begin_submit(&meta, Some("sess-1"), None, false)
            .expect("first submit succeeds");
        assert!(inbox_store.is_in_flight(&meta.session_id, &meta.request_id));
        assert!(
            inbox_store
                .begin_submit(&meta, Some("sess-1"), None, false)
                .is_err()
        );
        assert!(
            inbox_store
                .begin_cancel(&meta, Some("sess-1"), None, false)
                .is_err()
        );

        thread_store.abort_in_flight(
            &meta.session_id,
            &meta.request_id,
            "연결 상태가 변경되었습니다.".to_string(),
        );
        assert!(!thread_store.is_in_flight(&meta.session_id, &meta.request_id));
        assert!(!inbox_store.is_in_flight(&meta.session_id, &meta.request_id));
        assert_eq!(
            thread_store.inline_error(&meta.session_id, &meta.request_id),
            Some("연결 상태가 변경되었습니다.")
        );
        assert!(thread_store.draft_for(&key).is_some());
        assert!(
            inbox_store
                .begin_submit(&meta, Some("sess-1"), None, false)
                .is_ok()
        );
    }

    #[test]
    fn from_desk_error_redacts_confidential_server_text_and_classifies_safely() {
        let confidential_401 = DeskError::HttpStatus {
            status: 401,
            message: r#"{"error":{"code":"unauthorized","message":"Missing or invalid token","secret":"sk-live-secret-999","host":"internal.corp"}}"#.to_string(),
        };
        let err_401 = SessionQuestionRespondError::from_desk_error(&confidential_401);
        assert!(err_401.message.contains("인증"));
        assert!(err_401.message.contains("초안"));
        assert!(!err_401.should_refresh);
        assert!(!err_401.is_already_settled);
        assert!(!err_401.is_not_found);
        assert!(!err_401.is_forbidden);
        for forbidden in [
            "http error",
            "401",
            "Missing or invalid token",
            "unauthorized",
            "sk-live-secret-999",
            "internal.corp",
            "{",
            "}",
        ] {
            assert!(
                !err_401.message.contains(forbidden),
                "401 error leaked {forbidden:?}: {}",
                err_401.message
            );
        }

        let err_revoked = SessionQuestionRespondError::from_desk_error(&DeskError::SessionRevoked);
        assert!(err_revoked.message.contains("인증"));
        assert!(!err_revoked.should_refresh);
        assert!(!err_revoked.message.contains("revoked"));

        let err_transport = SessionQuestionRespondError::from_desk_error(&DeskError::Transport(
            "tcp connect failed to 10.0.4.12:8787 bearer=topsecret-token".to_string(),
        ));
        assert!(err_transport.message.contains("연결"));
        assert!(err_transport.message.contains("초안"));
        assert!(!err_transport.should_refresh);
        assert!(!err_transport.is_already_settled);
        for forbidden in ["10.0.4.12", "topsecret-token", "transport error", "tcp"] {
            assert!(
                !err_transport.message.contains(forbidden),
                "transport error leaked {forbidden:?}: {}",
                err_transport.message
            );
        }

        let err_io =
            SessionQuestionRespondError::from_desk_error(&DeskError::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "/private/var/secret.sock",
            )));
        assert!(err_io.message.contains("연결"));
        assert!(!err_io.message.contains("secret.sock"));

        let err_409_settled = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"request_already_settled","detail":"confidential-409-body"}}"#
                .to_string(),
        });
        assert!(err_409_settled.should_refresh);
        assert!(err_409_settled.is_already_settled);
        assert!(!err_409_settled.is_not_found);
        assert!(!err_409_settled.is_forbidden);
        assert!(err_409_settled.message.contains("이미 다른 응답"));
        assert!(!err_409_settled.message.contains("confidential-409-body"));
        assert!(!err_409_settled.message.contains("409"));
        assert_ne!(err_409_settled.message, err_401.message);

        let err_409_af = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"af_inbox_read_only","detail":"confidential-af-detail"}}"#
                .to_string(),
        });
        assert!(err_409_af.should_refresh);
        assert!(err_409_af.is_forbidden);
        assert!(!err_409_af.is_already_settled);
        assert!(!err_409_af.message.contains("confidential-af-detail"));

        let err_409_hold = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"host_boot_hold","detail":"confidential-hold-detail"}}"#
                .to_string(),
        });
        assert!(!err_409_hold.is_already_settled);
        assert!(!err_409_hold.should_refresh);
        assert!(!err_409_hold.message.contains("confidential-hold-detail"));

        let err_409_other = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"other_conflict","detail":"confidential-conflict"}}"#
                .to_string(),
        });
        assert!(!err_409_other.is_already_settled);
        assert!(!err_409_other.message.contains("confidential-conflict"));
        assert_ne!(err_409_other.message, err_401.message);
        assert_ne!(err_409_other.message, err_transport.message);

        let err_404 = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 404,
            message: r#"{"error":{"code":"request_not_found","detail":"confidential-404"}}"#
                .to_string(),
        });
        assert!(err_404.should_refresh);
        assert!(err_404.is_not_found);
        assert!(!err_404.message.contains("confidential-404"));

        let err_403 = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 403,
            message: r#"{"error":{"code":"forbidden","detail":"confidential-403"}}"#.to_string(),
        });
        assert!(err_403.is_forbidden);
        assert!(!err_403.should_refresh);
        assert!(!err_403.message.contains("confidential-403"));

        let err_400 = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 400,
            message: r#"{"error":{"code":"invalid_question_answer","detail":"confidential-400"}}"#
                .to_string(),
        });
        assert!(!err_400.should_refresh);
        assert!(!err_400.message.contains("confidential-400"));

        let secret_cases = [
            DeskError::HttpStatus {
                status: 500,
                message: "SQLite constraint failed at /Users/secret/db.sqlite".to_string(),
            },
            DeskError::HttpStatus {
                status: 429,
                message: "rate limit key=secret-rl-token".to_string(),
            },
            DeskError::HttpStatus {
                status: 418,
                message: "teapot secret-body-418".to_string(),
            },
            DeskError::Decode(
                serde_json::from_str::<serde_json::Value>("secret-broken-json").unwrap_err(),
            ),
            DeskError::Protocol("secret-proto-frame".to_string()),
            DeskError::InvalidConfig("secret-cfg-value".to_string()),
            DeskError::PtyAttachFailed {
                pty_id: "pty-secret-id".to_string(),
                message: "secret-pty-body".to_string(),
            },
            DeskError::InstanceMismatch {
                expected: "exp-secret-id".to_string(),
                actual: "act-secret-id".to_string(),
            },
        ];
        for case in &secret_cases {
            let mapped = SessionQuestionRespondError::from_desk_error(case);
            assert!(!mapped.message.is_empty());
            for leak in [
                "secret",
                "SQLite",
                "http error",
                "transport error",
                "500",
                "429",
                "418",
            ] {
                assert!(
                    !mapped.message.contains(leak),
                    "mapped error for {case:?} leaked {leak:?}: {}",
                    mapped.message
                );
            }
        }
    }

    #[test]
    fn errors_stay_scoped_per_question_preserve_draft_on_401_and_clear_on_409() {
        let meta_a = sample_meta();
        let mut meta_b = sample_meta();
        meta_b.inbox_id = "inb-q-2".to_string();
        meta_b.request_id = "req-q-2".to_string();
        meta_b.item_id = "item-q-2".to_string();

        let key_a = meta_a.draft_key();
        let key_b = meta_b.draft_key();
        let mut store = SessionQuestionDraftStore::default();

        store.set_custom_text(&key_a, &meta_a.questions[0], "첫 질문 초안".to_string());
        store.toggle_option(&key_a, &meta_a.questions[1], "local");
        store.toggle_option(&key_b, &meta_b.questions[0], "keep");
        store.toggle_option(&key_b, &meta_b.questions[1], "all");

        let payload_a = store
            .begin_submit(&meta_a, Some("sess-1"), None, false)
            .expect("submit a");
        let auth_err = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 401,
            message: r#"{"error":{"code":"unauthorized","message":"Missing or invalid token"}}"#
                .to_string(),
        });
        assert!(auth_err.fallback_pane_error(true).is_none());
        assert_eq!(
            auth_err.fallback_pane_error(false),
            Some(auth_err.message.clone())
        );

        store.finish_respond(&meta_a.session_id, &meta_a.request_id, &Err(auth_err));
        assert!(
            store
                .inline_error(&meta_a.session_id, &meta_a.request_id)
                .is_some_and(|m| m.contains("인증") && !m.contains("Missing or invalid token"))
        );
        assert!(
            store
                .inline_error(&meta_b.session_id, &meta_b.request_id)
                .is_none()
        );
        assert!(store.draft_for(&key_a).is_some());
        assert!(store.draft_for(&key_b).is_some());

        let retry_payload = store
            .begin_submit(&meta_a, Some("sess-1"), None, false)
            .expect("retry a with preserved draft");
        assert_eq!(retry_payload, payload_a);

        let settled_err = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"request_already_settled"}}"#.to_string(),
        });
        assert_eq!(
            settled_err.fallback_pane_error(true),
            Some(settled_err.message.clone())
        );
        let not_found_err = SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
            status: 404,
            message: r#"{"error":{"code":"request_not_found"}}"#.to_string(),
        });
        assert_eq!(
            not_found_err.fallback_pane_error(true),
            Some(not_found_err.message.clone())
        );
        let af_readonly_err =
            SessionQuestionRespondError::from_desk_error(&DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"af_inbox_read_only"}}"#.to_string(),
            });
        assert_eq!(
            af_readonly_err.fallback_pane_error(true),
            Some(af_readonly_err.message.clone())
        );
        store.finish_respond(&meta_a.session_id, &meta_a.request_id, &Err(settled_err));
        assert!(store.draft_for(&key_a).is_none());
        assert!(store.draft_for(&key_b).is_some());
    }

    #[test]
    fn reveal_delta_y_scrolls_only_when_target_is_outside_viewport() {
        let vp = Bounds::new(point(px(0.0), px(100.0)), size(px(400.0), px(200.0)));
        let inside = Bounds::new(point(px(0.0), px(120.0)), size(px(400.0), px(40.0)));
        let above = Bounds::new(point(px(0.0), px(60.0)), size(px(400.0), px(40.0)));
        let below = Bounds::new(point(px(0.0), px(280.0)), size(px(400.0), px(60.0)));
        let empty_vp = Bounds::new(point(px(0.0), px(100.0)), size(px(400.0), px(0.0)));

        assert_eq!(reveal_delta_y(vp, inside), px(0.0));
        assert_eq!(reveal_delta_y(vp, above), px(40.0));
        assert_eq!(reveal_delta_y(vp, below), px(-40.0));
        assert_eq!(reveal_delta_y(empty_vp, below), px(0.0));
    }

    fn sample_swarm_decision_question(
        action_key: String,
        allow_free_text: bool,
        with_options: bool,
    ) -> LinkedSliceQuestion {
        LinkedSliceQuestion {
            meta: SessionQuestionMeta {
                inbox_id: "af:decision:proj-1:run-1:dec-1".to_string(),
                session_id: "run-1".to_string(),
                request_id: action_key.clone(),
                item_id: action_key,
                title: "설정 변경".to_string(),
                body: "기존 설정을 유지할까요?".to_string(),
                questions: vec![UserQuestionPrompt {
                    id: "decision".to_string(),
                    header: None,
                    question: "기존 설정을 유지할까요?".to_string(),
                    options: if with_options {
                        vec![
                            UserQuestionOption {
                                id: "choice-0".to_string(),
                                label: "유지".to_string(),
                                description: None,
                            },
                            UserQuestionOption {
                                id: "choice-1".to_string(),
                                label: "변경".to_string(),
                                description: None,
                            },
                        ]
                    } else {
                        vec![]
                    },
                    multi_select: false,
                    allow_free_text,
                }],
            },
        }
    }

    #[test]
    fn swarm_decision_adapter_supports_choice_and_text_over_256_bytes_while_session_rejects_af() {
        let long_choice_key = format!(
            r#"["decide",null,null,null,"dec-1",["decision","answer","--worktree","/tmp/{}","--run","run-1"]]"#,
            "a".repeat(260)
        );
        assert!(long_choice_key.len() > 256);

        let choice_q = sample_swarm_decision_question(long_choice_key.clone(), false, true);
        let choice_key = choice_q.meta.draft_key();
        let mut store = SessionQuestionDraftStore::default();
        let run_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some("run-1".to_string()),
            transcript_item: None,
        };

        assert_eq!(
            choice_q.meta.verify_for_surface(Some("run-1"), None),
            Err(SessionQuestionValidationError::AfManagedReadOnly)
        );
        store.toggle_option(&choice_key, &choice_q.meta.questions[0], "choice-0");
        store.toggle_option(&choice_key, &choice_q.meta.questions[0], "choice-1");
        assert!(
            store
                .begin_submit(&choice_q.meta, Some("run-1"), None, false)
                .is_err()
        );
        assert!(
            store
                .begin_cancel(&choice_q.meta, Some("run-1"), None, false)
                .is_err()
        );
        assert!(!store.is_in_flight("run-1", &long_choice_key));

        assert!(
            store
                .begin_submit_for_origin(&choice_q.meta, &run_origin, true)
                .is_err()
        );
        assert!(!store.is_in_flight("run-1", &long_choice_key));

        let choice_payload = store
            .begin_submit_for_origin(&choice_q.meta, &run_origin, false)
            .expect("swarm decision choice submit");
        assert_eq!(
            choice_payload,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([("decision".to_string(), vec!["choice-1".to_string()])]),
            }
        );
        assert!(store.is_in_flight("run-1", &long_choice_key));
        assert!(
            store
                .begin_submit_for_origin(&choice_q.meta, &run_origin, false)
                .is_err()
        );

        let long_text_key = format!(
            r#"["decide",null,null,null,"dec-2",["decision","answer","--worktree","/tmp/{}","--text-stdin"],"text"]"#,
            "b".repeat(260)
        );
        let text_q = sample_swarm_decision_question(long_text_key.clone(), true, false);
        let text_key = text_q.meta.draft_key();

        assert!(!run_origin.forces_free_text_open(&choice_q.meta.questions[0]));
        assert!(run_origin.forces_free_text_open(&text_q.meta.questions[0]));
        assert_eq!(
            store.build_validated_answer(&text_q.meta, Some("run-1"), None),
            Err(SessionQuestionValidationError::AfManagedReadOnly)
        );
        assert_eq!(
            store.build_validated_answer_for_origin(&text_q.meta, &run_origin),
            Err(SessionQuestionValidationError::MissingAnswer(
                "decision".to_string()
            ))
        );
        store.set_custom_text(&text_key, &text_q.meta.questions[0], "   ".to_string());
        assert_eq!(
            store.build_validated_answer_for_origin(&text_q.meta, &run_origin),
            Err(SessionQuestionValidationError::EmptyAnswer(
                "decision".to_string()
            ))
        );

        store.set_custom_text(
            &text_key,
            &text_q.meta.questions[0],
            "직접 답변 첫 줄\n둘째 줄".to_string(),
        );
        let text_payload = store
            .begin_submit_for_origin(&text_q.meta, &run_origin, false)
            .expect("swarm decision text submit");
        assert_eq!(
            text_payload,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([(
                    "decision".to_string(),
                    vec!["직접 답변 첫 줄\n둘째 줄".to_string()],
                )]),
            }
        );
        assert!(store.is_in_flight("run-1", &long_text_key));
    }

    #[test]
    fn swarm_decision_origin_rejects_forged_identities_transcript_and_cancel() {
        let valid_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some("run-1".to_string()),
            transcript_item: None,
        };
        assert!(!valid_origin.allows_cancel());
        assert!(
            QuestionCardOrigin::Session {
                expected_session_id: Some("sess-1".to_string()),
                transcript_item: None,
            }
            .allows_cancel()
        );

        let base = sample_swarm_decision_question("action-key-1".to_string(), false, true);
        assert!(base.meta.verify_for_origin(&valid_origin).is_ok());

        let mut non_af = base.meta.clone();
        non_af.inbox_id = "inb-1".to_string();
        assert_eq!(
            non_af.verify_for_origin(&valid_origin),
            Err(SessionQuestionValidationError::InvalidIdentifier("inboxId"))
        );

        let mut bare_af = base.meta.clone();
        bare_af.inbox_id = "af:".to_string();
        assert_eq!(
            bare_af.verify_for_origin(&valid_origin),
            Err(SessionQuestionValidationError::InvalidIdentifier("inboxId"))
        );

        let wrong_run_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some("run-other".to_string()),
            transcript_item: None,
        };
        assert_eq!(
            base.meta.verify_for_origin(&wrong_run_origin),
            Err(SessionQuestionValidationError::SessionMismatch)
        );

        let mut empty_key = base.meta.clone();
        empty_key.request_id = String::new();
        empty_key.item_id = String::new();
        assert_eq!(
            empty_key.verify_for_origin(&valid_origin),
            Err(SessionQuestionValidationError::InvalidIdentifier(
                "requestId"
            ))
        );

        let mut oversized_key = base.meta.clone();
        let too_long = "x".repeat(MAX_SWARM_ACTION_KEY_LEN + 1);
        oversized_key.request_id = too_long.clone();
        oversized_key.item_id = too_long;
        assert_eq!(
            oversized_key.verify_for_origin(&valid_origin),
            Err(SessionQuestionValidationError::InvalidIdentifier(
                "requestId"
            ))
        );

        let mut mismatched_key = base.meta.clone();
        mismatched_key.item_id = "action-key-other".to_string();
        assert_eq!(
            mismatched_key.verify_for_origin(&valid_origin),
            Err(SessionQuestionValidationError::ItemIdMismatch)
        );

        let transcript_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some("run-1".to_string()),
            transcript_item: Some(UserQuestionItemFields {
                id: "action-key-1".to_string(),
                status: ItemStatus::InProgress,
                request_id: "action-key-1".to_string(),
                questions: vec![],
                answers: None,
                decided_by: None,
                deferred: None,
                mcp_server: None,
            }),
        };
        assert!(matches!(
            base.meta.verify_for_origin(&transcript_origin),
            Err(SessionQuestionValidationError::InvalidSchema(_))
        ));

        let mut wrong_prompt_id = base.meta.clone();
        wrong_prompt_id.questions[0].id = "config_mode".to_string();
        assert!(matches!(
            wrong_prompt_id.verify_for_origin(&valid_origin),
            Err(SessionQuestionValidationError::InvalidSchema(_))
        ));

        let mut multi_prompt = base.meta.clone();
        multi_prompt.questions[0].multi_select = true;
        assert_eq!(
            multi_prompt.verify_for_origin(&valid_origin),
            Err(SessionQuestionValidationError::MultiSelectNotAllowed(
                "decision".to_string()
            ))
        );
    }

    #[test]
    fn ordinary_no_options_free_text_preserves_toggle_while_swarm_decision_text_forces_open() {
        let session_meta = SessionQuestionMeta {
            inbox_id: "inb-free-1".to_string(),
            session_id: "sess-free-1".to_string(),
            request_id: "req-free-1".to_string(),
            item_id: "item-free-1".to_string(),
            title: "자유 입력".to_string(),
            body: "세부 지시를 입력하세요".to_string(),
            questions: vec![UserQuestionPrompt {
                id: "free_note".to_string(),
                header: None,
                question: "세부 지시를 입력하세요".to_string(),
                options: vec![],
                multi_select: false,
                allow_free_text: true,
            }],
        };
        let session_origin = QuestionCardOrigin::Session {
            expected_session_id: Some("sess-free-1".to_string()),
            transcript_item: None,
        };
        let session_key = session_meta.draft_key();
        let mut store = SessionQuestionDraftStore::default();

        assert!(!session_origin.forces_free_text_open(&session_meta.questions[0]));
        assert_eq!(
            store.build_validated_answer(&session_meta, Some("sess-free-1"), None),
            Err(SessionQuestionValidationError::MissingAnswer(
                "free_note".to_string()
            ))
        );

        store.toggle_custom(&session_key, &session_meta.questions[0]);
        assert!(
            store
                .draft_for(&session_key)
                .and_then(|d| d.per_question.get("free_note"))
                .is_some_and(|q| q.custom_open)
        );
        assert_eq!(
            store.build_validated_answer(&session_meta, Some("sess-free-1"), None),
            Err(SessionQuestionValidationError::EmptyAnswer(
                "free_note".to_string()
            ))
        );

        store.set_custom_text(
            &session_key,
            &session_meta.questions[0],
            "첫 줄 일반 답변\n둘째 줄 일반 답변".to_string(),
        );
        let expected_session = RuntimeResponse::Answer {
            answers: BTreeMap::from([(
                "free_note".to_string(),
                vec!["첫 줄 일반 답변\n둘째 줄 일반 답변".to_string()],
            )]),
        };
        assert_eq!(
            store.build_validated_answer(&session_meta, Some("sess-free-1"), None),
            Ok(expected_session.clone())
        );
        assert_eq!(
            store.build_validated_answer_for_origin(&session_meta, &session_origin),
            Ok(expected_session)
        );

        store.toggle_custom(&session_key, &session_meta.questions[0]);
        assert!(
            store
                .draft_for(&session_key)
                .and_then(|d| d.per_question.get("free_note"))
                .is_some_and(|q| !q.custom_open)
        );
        assert_eq!(
            store.build_validated_answer(&session_meta, Some("sess-free-1"), None),
            Err(SessionQuestionValidationError::MissingAnswer(
                "free_note".to_string()
            ))
        );
        assert_eq!(
            store.build_validated_answer_for_origin(&session_meta, &session_origin),
            Err(SessionQuestionValidationError::MissingAnswer(
                "free_note".to_string()
            ))
        );

        let decision_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some("run-1".to_string()),
            transcript_item: None,
        };
        let decision_with_options =
            sample_swarm_decision_question("action-key-opt-free".to_string(), true, true);
        assert!(!decision_origin.forces_free_text_open(&decision_with_options.meta.questions[0]));

        let decision_text =
            sample_swarm_decision_question("action-key-text-only".to_string(), true, false);
        let decision_key = decision_text.meta.draft_key();
        assert!(decision_origin.forces_free_text_open(&decision_text.meta.questions[0]));

        store.set_custom_text(
            &decision_key,
            &decision_text.meta.questions[0],
            "   \n  ".to_string(),
        );
        store.toggle_custom(&decision_key, &decision_text.meta.questions[0]);
        assert!(
            store
                .draft_for(&decision_key)
                .and_then(|d| d.per_question.get("decision"))
                .is_some_and(|q| !q.custom_open)
        );
        assert_eq!(
            store.build_validated_answer_for_origin(&decision_text.meta, &decision_origin),
            Err(SessionQuestionValidationError::EmptyAnswer(
                "decision".to_string()
            ))
        );

        store.set_custom_text(
            &decision_key,
            &decision_text.meta.questions[0],
            "결정 첫 줄\n결정 둘째 줄".to_string(),
        );
        store.toggle_custom(&decision_key, &decision_text.meta.questions[0]);
        assert_eq!(
            store.build_validated_answer(&decision_text.meta, Some("run-1"), None),
            Err(SessionQuestionValidationError::AfManagedReadOnly)
        );
        assert_eq!(
            store.build_validated_answer_for_origin(&decision_text.meta, &decision_origin),
            Ok(RuntimeResponse::Answer {
                answers: BTreeMap::from([(
                    "decision".to_string(),
                    vec!["결정 첫 줄\n결정 둘째 줄".to_string()],
                )]),
            })
        );
    }

    #[test]
    fn work_task_question_origin_forces_open_disallows_cancel_and_verifies_wreq_target() {
        let meta = SessionQuestionMeta {
            inbox_id: "wreq-survey".to_string(),
            session_id: "session-survey".to_string(),
            request_id: "wreq-survey".to_string(),
            item_id: "wreq-survey".to_string(),
            title: "지역 확인".to_string(),
            body: "어느 지역을 볼까요?".to_string(),
            questions: vec![UserQuestionPrompt {
                id: "answer".to_string(),
                header: Some("지역 확인".to_string()),
                question: "어느 지역을 볼까요?".to_string(),
                options: Vec::new(),
                multi_select: false,
                allow_free_text: true,
            }],
        };
        let origin = QuestionCardOrigin::WorkTaskQuestion {
            expected_session_id: Some("session-survey".to_string()),
        };
        assert!(origin.forces_free_text_open(&meta.questions[0]));
        assert!(!origin.allows_cancel());

        let mut store = SessionQuestionDraftStore::default();
        let key = meta.draft_key();
        store.set_custom_text(
            &key,
            &meta.questions[0],
            "대전으로 조사해 주세요".to_string(),
        );
        assert_eq!(
            store.build_validated_answer_for_origin(&meta, &origin),
            Ok(RuntimeResponse::Answer {
                answers: BTreeMap::from([(
                    "answer".to_string(),
                    vec!["대전으로 조사해 주세요".to_string()],
                )]),
            })
        );

        let wrong_origin = QuestionCardOrigin::WorkTaskQuestion {
            expected_session_id: Some("other-session".to_string()),
        };
        assert_eq!(
            store.build_validated_answer_for_origin(&meta, &wrong_origin),
            Err(SessionQuestionValidationError::SessionMismatch)
        );

        let mut non_wreq = meta;
        non_wreq.inbox_id = "inb-1".to_string();
        non_wreq.request_id = "inb-1".to_string();
        assert_eq!(
            store.build_validated_answer_for_origin(&non_wreq, &origin),
            Err(SessionQuestionValidationError::InvalidIdentifier("inboxId"))
        );
    }
}
