use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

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
    MouseDownEvent, ParentElement, Pixels, Point, RenderOnce, ShapedLine, SharedString, Styled,
    UTF16Selection, Window, div, point, prelude::*, px, relative, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, build_composer_text_runs};
use crate::theme::{
    ThemePalette, amber_rimmed_card, border, danger_pill_colors, is_primary_shortcut_modifier,
    primary_action_style, radius, space, type_scale,
};

pub type SessionQuestionRespondHandler =
    Arc<dyn Fn(String, String, String, RuntimeResponse) + Send + Sync>;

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
    pub is_not_found: bool,
    pub is_forbidden: bool,
}

impl SessionQuestionRespondError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            should_refresh: false,
            is_already_settled: false,
            is_not_found: false,
            is_forbidden: false,
        }
    }

    pub fn from_desk_error(err: &DeskError) -> Self {
        if err.is_request_already_settled() {
            Self {
                message: "이미 다른 응답으로 처리된 질문입니다. 최신 상태를 다시 불러옵니다."
                    .to_string(),
                should_refresh: true,
                is_already_settled: true,
                is_not_found: false,
                is_forbidden: false,
            }
        } else if err.is_request_not_found() {
            Self {
                message: "해당 질문 요청을 찾을 수 없습니다. 최신 상태를 다시 불러옵니다."
                    .to_string(),
                should_refresh: true,
                is_already_settled: false,
                is_not_found: true,
                is_forbidden: false,
            }
        } else if err.is_forbidden() || err.is_read_only_device() {
            Self {
                message: "읽기 전용 권한에서는 질문에 응답할 수 없습니다.".to_string(),
                should_refresh: false,
                is_already_settled: false,
                is_not_found: false,
                is_forbidden: true,
            }
        } else if err.is_af_inbox_read_only() {
            Self {
                message: "자동 검증으로 관리되는 항목은 직접 응답할 수 없습니다.".to_string(),
                should_refresh: true,
                is_already_settled: false,
                is_not_found: false,
                is_forbidden: true,
            }
        } else if err.is_invalid_question_answer() {
            Self {
                message: "선택한 응답 형식이 질문 제약과 일치하지 않습니다. 입력을 확인해 주세요."
                    .to_string(),
                should_refresh: false,
                is_already_settled: false,
                is_not_found: false,
                is_forbidden: false,
            }
        } else {
            Self {
                message: format!("응답 저장에 실패했습니다. 초안은 유지됩니다. ({err})"),
                should_refresh: false,
                is_already_settled: false,
                is_not_found: false,
                is_forbidden: false,
            }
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

#[derive(Default)]
pub struct SessionQuestionDraftStore {
    drafts: HashMap<SessionQuestionDraftKey, SessionQuestionDraft>,
    custom_input_focus: HashMap<(SessionQuestionDraftKey, String), FocusHandle>,
    in_flight: HashSet<(String, String)>,
    inline_errors: HashMap<(String, String), String>,
    pub status_notice: Option<String>,
}

impl std::fmt::Debug for SessionQuestionDraftStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionQuestionDraftStore")
            .field("drafts", &self.drafts)
            .field("custom_input_focus_count", &self.custom_input_focus.len())
            .field("in_flight", &self.in_flight)
            .field("inline_errors", &self.inline_errors)
            .field("status_notice", &self.status_notice)
            .finish()
    }
}

impl SessionQuestionDraftStore {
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

    pub fn cycle_option_keyboard(
        &mut self,
        key: &SessionQuestionDraftKey,
        question: &UserQuestionPrompt,
        delta: isize,
    ) {
        if question.options.is_empty() || question.multi_select {
            return;
        }
        let draft = self.drafts.entry(key.clone()).or_default();
        let entry = draft.per_question.entry(question.id.clone()).or_default();
        let current_idx = entry
            .selected_option_ids
            .first()
            .and_then(|id| question.options.iter().position(|o| &o.id == id));
        let len = question.options.len() as isize;
        let next_idx = match current_idx {
            Some(idx) => (idx as isize + delta).rem_euclid(len) as usize,
            None if delta >= 0 => 0,
            None => (len - 1) as usize,
        };
        entry.selected_option_ids.clear();
        entry
            .selected_option_ids
            .push(question.options[next_idx].id.clone());
        entry.custom_open = false;
        self.custom_input_focus
            .remove(&(key.clone(), question.id.clone()));
        self.inline_errors
            .remove(&(key.session_id.clone(), key.request_id.clone()));
    }

    pub fn build_validated_answer(
        &self,
        meta: &SessionQuestionMeta,
        expected_session_id: Option<&str>,
        transcript_item: Option<&UserQuestionItemFields>,
    ) -> Result<RuntimeResponse, SessionQuestionValidationError> {
        meta.verify_for_surface(expected_session_id, transcript_item)?;
        let key = meta.draft_key();
        let draft = self.drafts.get(&key);
        let mut raw_answers = BTreeMap::new();
        for q in &meta.questions {
            let mut vals = Vec::new();
            if let Some(q_draft) = draft.and_then(|d| d.per_question.get(&q.id)) {
                for opt_id in &q_draft.selected_option_ids {
                    if q.options.iter().any(|o| &o.id == opt_id) && !vals.contains(opt_id) {
                        vals.push(opt_id.clone());
                    }
                }
                if q.allow_free_text && q_draft.custom_open {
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

    pub fn begin_submit(
        &mut self,
        meta: &SessionQuestionMeta,
        expected_session_id: Option<&str>,
        transcript_item: Option<&UserQuestionItemFields>,
        gate_blocked: bool,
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
        if self.in_flight.contains(&flight_key) {
            return Err("이미 응답을 저장하는 중입니다.".to_string());
        }
        match self.build_validated_answer(meta, expected_session_id, transcript_item) {
            Ok(response) => {
                self.in_flight.insert(flight_key.clone());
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
        if self.in_flight.contains(&flight_key) {
            return Err("이미 응답을 저장하는 중입니다.".to_string());
        }
        self.in_flight.insert(flight_key.clone());
        self.inline_errors.remove(&flight_key);
        Ok(RuntimeResponse::Cancel)
    }

    pub fn finish_respond(
        &mut self,
        session_id: &str,
        request_id: &str,
        result: &Result<SessionRequestRespondReceipt, SessionQuestionRespondError>,
    ) {
        let flight_key = (session_id.to_string(), request_id.to_string());
        self.in_flight.remove(&flight_key);
        match result {
            Ok(receipt) => {
                self.inline_errors.remove(&flight_key);
                self.drafts
                    .retain(|k, _| !(k.session_id == session_id && k.request_id == request_id));
                self.custom_input_focus.retain(|(k, _), _| {
                    !(k.session_id == session_id && k.request_id == request_id)
                });
                self.status_notice = Some(format_question_receipt_notice(receipt));
            }
            Err(err) => {
                self.status_notice = None;
                if err.is_already_settled || err.is_not_found {
                    self.drafts
                        .retain(|k, _| !(k.session_id == session_id && k.request_id == request_id));
                    self.custom_input_focus.retain(|(k, _), _| {
                        !(k.session_id == session_id && k.request_id == request_id)
                    });
                }
                self.inline_errors.insert(flight_key, err.message.clone());
            }
        }
    }

    pub fn retain_open(&mut self, open_metas: &[&SessionQuestionMeta]) {
        let open_keys: HashSet<SessionQuestionDraftKey> =
            open_metas.iter().map(|m| m.draft_key()).collect();
        self.drafts.retain(|k, _| {
            open_keys.contains(k)
                || self
                    .in_flight
                    .contains(&(k.session_id.clone(), k.request_id.clone()))
        });
        self.custom_input_focus.retain(|(k, _), _| {
            open_keys.contains(k)
                || self
                    .in_flight
                    .contains(&(k.session_id.clone(), k.request_id.clone()))
        });
        let open_pairs: HashSet<(String, String)> = open_metas
            .iter()
            .map(|m| (m.session_id.clone(), m.request_id.clone()))
            .collect();
        self.inline_errors
            .retain(|pair, _| open_pairs.contains(pair) || self.in_flight.contains(pair));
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
        on_change: TextChangeCallback,
        on_submit: TextSubmitCallback,
        window: &Window,
    ) {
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
                "enter" => {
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
            "enter" => {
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
        let init_on_change = self.on_change.clone();
        let init_on_submit = self.on_submit.clone();
        let model = window.use_keyed_state(self.state_id, cx, |_, cx| {
            SessionQuestionTextInputModel::new(
                cx.focus_handle().tab_stop(true),
                &initial_value,
                init_on_change,
                init_on_submit,
            )
        });
        model.update(cx, |state, _| {
            state.sync_external(&self.external_value, self.on_change, self.on_submit, window);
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
            .border_1()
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
    pub palette: &'static ThemePalette,
    pub draft_store: fn(&V) -> &SessionQuestionDraftStore,
    pub draft_store_mut: fn(&mut V) -> &mut SessionQuestionDraftStore,
    pub on_respond: SessionQuestionRespondHandler,
}

pub fn render_session_question_card<V: 'static>(
    meta: &SessionQuestionMeta,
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
    let verification = meta.verify_for_surface(
        config.expected_session_id.as_deref(),
        config.transcript_item.as_ref(),
    );
    let can_interact = verification.is_ok() && !config.gate_blocked && !is_in_flight;
    let (submit_bg, submit_fg) = primary_action_style(palette, can_interact);
    let (cancel_fg, cancel_bg, cancel_border) = danger_pill_colors(palette);
    let draft_store = config.draft_store;
    let draft_store_mut = config.draft_store_mut;
    let view_entity = cx.entity();

    let mut card = amber_rimmed_card(palette)
        .flex_shrink_0()
        .w_full()
        .px(px(space::S4U))
        .py(px(space::S3_5U))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .id(session_question_card_id(config.surface, &meta.request_id))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex()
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
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(meta.title.clone()),
                ),
        );

    if let Err(err) = verification {
        return card.child(
            div()
                .id(session_question_error_id(config.surface, &meta.request_id))
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(palette.tint_bg(palette.failed))
                .border_1()
                .border_color(palette.tint_border(palette.failed))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.failed))
                .child(err.to_string()),
        );
    }

    for question in &meta.questions {
        let q_draft = draft
            .per_question
            .get(&question.id)
            .cloned()
            .unwrap_or_default();
        let mut q_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line));

        if let Some(header) = question
            .header
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            q_section = q_section.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg3))
                    .child(header.to_string()),
            );
        }

        q_section = q_section.child(
            div()
                .w_full()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg))
                .child(question.question.clone()),
        );

        let mut options_col = div().w_full().flex().flex_col().gap(px(space::S1_5U));
        for opt in &question.options {
            let selected = q_draft.selected_option_ids.iter().any(|id| id == &opt.id);
            let opt_id_click = opt.id.clone();
            let opt_id_key = opt.id.clone();
            let key_click = draft_key.clone();
            let key_key = draft_key.clone();
            let q_click = question.clone();
            let q_key = question.clone();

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
                .border_1()
                .border_color(if selected {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .when(can_interact, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            draft_store_mut(this).toggle_option(
                                &key_click,
                                &q_click,
                                &opt_id_click,
                            );
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                            match event.keystroke.key.as_str() {
                                "enter" | "space" => {
                                    draft_store_mut(this).toggle_option(
                                        &key_key,
                                        &q_key,
                                        &opt_id_key,
                                    );
                                    cx.notify();
                                }
                                "down" => {
                                    draft_store_mut(this)
                                        .cycle_option_keyboard(&key_key, &q_key, 1);
                                    cx.notify();
                                }
                                "up" => {
                                    draft_store_mut(this)
                                        .cycle_option_keyboard(&key_key, &q_key, -1);
                                    cx.notify();
                                }
                                _ => {}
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
                                .child(opt.label.clone()),
                        ),
                );
            if let Some(desc) = opt
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                opt_btn = opt_btn.child(
                    div()
                        .pl(px(space::S4U))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(desc.to_string()),
                );
            }
            options_col = options_col.child(opt_btn);
        }
        q_section = q_section.child(options_col);

        if question.allow_free_text {
            let key_toggle = draft_key.clone();
            let q_toggle = question.clone();
            let custom_open = q_draft.custom_open;
            q_section = q_section.child(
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
                    .border_1()
                    .border_color(if custom_open {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .when(can_interact, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                draft_store_mut(this).toggle_custom(&key_toggle, &q_toggle);
                                cx.notify();
                            }))
                    })
                    .child(if custom_open {
                        "직접 답변 입력 중"
                    } else {
                        "직접 답변 입력"
                    }),
            );

            if custom_open && can_interact {
                let entity_change = view_entity.clone();
                let key_change = draft_key.clone();
                let q_change = question.clone();
                let on_change: TextChangeCallback = Arc::new(move |text, app| {
                    let _ = entity_change.update(app, |this, cx| {
                        draft_store_mut(this).set_custom_text(&key_change, &q_change, text);
                        cx.notify();
                    });
                });

                let entity_submit = view_entity.clone();
                let meta_submit = meta.clone();
                let expected_sid_submit = config.expected_session_id.clone();
                let transcript_submit = config.transcript_item.clone();
                let gate_submit = config.gate_blocked;
                let respond_submit = config.on_respond.clone();
                let on_submit: TextSubmitCallback = Arc::new(move |app| {
                    let _ = entity_submit.update(app, |this, cx| {
                        if let Ok(payload) = draft_store_mut(this).begin_submit(
                            &meta_submit,
                            expected_sid_submit.as_deref(),
                            transcript_submit.as_ref(),
                            gate_submit,
                        ) {
                            respond_submit(
                                meta_submit.inbox_id.clone(),
                                meta_submit.session_id.clone(),
                                meta_submit.request_id.clone(),
                                payload,
                            );
                        }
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
                            draft_store_mut(this).register_custom_input_focus(
                                &key_focus,
                                &qid_focus,
                                handle,
                            );
                        });
                    }
                });

                q_section = q_section.child(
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
                        external_value: q_draft.custom_text.clone(),
                        placeholder: "직접 답변을 입력하세요 (Enter 줄바꿈 · ⌘/Ctrl+Enter 전송)"
                            .to_string(),
                        palette,
                        on_change,
                        on_submit,
                        on_focus_ready,
                    }
                    .into_any_element(),
                );
            } else if custom_open {
                q_section = q_section.child(
                    div()
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::BODY))
                        .text_color(rgb(palette.fg2))
                        .child(q_draft.custom_text.clone()),
                );
            }
        }

        card = card.child(q_section);
    }

    if let Some(err_msg) = inline_error {
        card = card.child(
            div()
                .id(session_question_error_id(config.surface, &meta.request_id))
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(palette.tint_bg(palette.failed))
                .border_1()
                .border_color(palette.tint_border(palette.failed))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.failed))
                .child(err_msg),
        );
    }

    let meta_submit_btn = meta.clone();
    let expected_sid_btn = config.expected_session_id.clone();
    let transcript_btn = config.transcript_item.clone();
    let gate_btn = config.gate_blocked;
    let respond_btn = config.on_respond.clone();

    let meta_cancel_btn = meta.clone();
    let expected_sid_cancel = config.expected_session_id;
    let transcript_cancel = config.transcript_item;
    let gate_cancel = config.gate_blocked;
    let respond_cancel = config.on_respond;

    card.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(space::S2U))
            .child(
                div()
                    .id(session_question_cancel_id(config.surface, &meta.request_id))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(cancel_bg)
                    .border_1()
                    .border_color(cancel_border)
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cancel_fg)
                    .when(can_interact, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Ok(payload) = draft_store_mut(this).begin_cancel(
                                    &meta_cancel_btn,
                                    expected_sid_cancel.as_deref(),
                                    transcript_cancel.as_ref(),
                                    gate_cancel,
                                ) {
                                    respond_cancel(
                                        meta_cancel_btn.inbox_id.clone(),
                                        meta_cancel_btn.session_id.clone(),
                                        meta_cancel_btn.request_id.clone(),
                                        payload,
                                    );
                                }
                                cx.notify();
                            }))
                    })
                    .child("취소"),
            )
            .child(
                div()
                    .id(session_question_submit_id(config.surface, &meta.request_id))
                    .px(px(space::S3_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(submit_bg)
                    .shadow(palette.lift_1())
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(submit_fg)
                    .when(can_interact, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Ok(payload) = draft_store_mut(this).begin_submit(
                                    &meta_submit_btn,
                                    expected_sid_btn.as_deref(),
                                    transcript_btn.as_ref(),
                                    gate_btn,
                                ) {
                                    respond_btn(
                                        meta_submit_btn.inbox_id.clone(),
                                        meta_submit_btn.session_id.clone(),
                                        meta_submit_btn.request_id.clone(),
                                        payload,
                                    );
                                }
                                cx.notify();
                            }))
                    })
                    .child(if is_in_flight {
                        "응답 저장 중…"
                    } else {
                        "답변 전송"
                    }),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::UserQuestionOption;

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

        store.cycle_option_keyboard(&key, &meta.questions[0], 1);
        store.cycle_option_keyboard(&key, &meta.questions[0], 1);
        store.cycle_option_keyboard(&key, &meta.questions[1], -1);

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
}
