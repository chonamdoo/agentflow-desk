use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use gpui::{
    AnyElement, Div, ElementId, FontWeight, Hsla, InteractiveElement, MouseButton, ParentElement,
    ScrollHandle, ScrollWheelEvent, Stateful, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px, rgb, rgba,
};
use serde_json::Value;

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemeMode, ThemePalette, border, component_size, dim, nara_layout, opacity, radius, space,
    type_scale,
};

pub const QUESTION_CLOSED_NOTICE_KO: &str = "질문이 닫혔어요. 이어서 하려면 대화로 답해 주세요.";
pub const QUESTION_READONLY_NOTICE_KO: &str = "읽기 전용 권한에서는 답을 보낼 수 없어요.";
pub const QUESTION_OFFLINE_NOTICE_KO: &str =
    "연결이 끊겨서 지금은 보낼 수 없어요. 고른 답은 남아 있어요.";
pub const QUESTION_CLEAR_TEXT_FIRST_KO: &str = "적은 글을 지우면 고를 수 있어요";
pub const QUESTION_PLACEHOLDER_WITH_OPTIONS_KO: &str = "기타 답변";
pub const QUESTION_PLACEHOLDER_TEXT_ONLY_KO: &str = "기타 답변";
pub const QUESTION_PLACEHOLDER_LOCKED_FREE_TEXT_KO: &str = "위에서 골라 주세요";
pub const QUESTION_MODE_SINGLE_KO: &str = "하나 선택";
pub const QUESTION_MODE_MULTI_KO: &str = "여러 개 선택";
pub const QUESTION_OTHER_HINT_SINGLE_KO: &str = "입력한 답만 사용";
pub const QUESTION_OTHER_HINT_MULTI_KO: &str = "선택에 추가";
pub const QUESTION_STILL_OPEN_NOTICE_KO: &str =
    "확인했어요. 아직 답이 반영되지 않았어요. 내용을 확인한 뒤 다시 보내 주세요.";
pub const QUESTION_UNKNOWN_OUTCOME_NOTICE_KO: &str =
    "답이 전달됐는지 확인하지 못했어요. 다시 보내지 말고 먼저 확인해 주세요.";
pub const QUESTION_CHECKING_NOTICE_KO: &str =
    "처리 결과를 확인하는 중이에요. 답을 다시 보내지 않아요.";
pub const QUESTION_CHECK_FAILED_NOTICE_KO: &str =
    "처리 결과를 확인하지 못했어요. 다시 확인해 주세요.";
pub const QUESTION_CHECK_FIRST_LABEL_KO: &str = "먼저 확인하기";
pub const QUESTION_CHECKING_LABEL_KO: &str = "확인 중…";
pub const QUESTION_MISSING_CARD_NOTICE_KO: &str =
    "대화에서 원래 질문을 찾지 못했어요. 대화 내역을 확인해 주세요.";

const RECOMMENDED_PREFIXES: [&str; 2] = ["(추천)", "(recommended)"];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum QuestionDockKey {
    Respond {
        session_id: String,
        request_id: String,
    },
    A2UiExpress {
        session_id: String,
        message_id: String,
        block_id: String,
    },
}

impl QuestionDockKey {
    pub fn session_id(&self) -> &str {
        match self {
            Self::Respond { session_id, .. } | Self::A2UiExpress { session_id, .. } => session_id,
        }
    }

    pub fn dom_slug(&self) -> String {
        match self {
            Self::Respond { request_id, .. } => format!("respond-{request_id}"),
            Self::A2UiExpress {
                message_id,
                block_id,
                ..
            } => format!("a2ui-{message_id}-{block_id}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionDockSource {
    Respond {
        inbox_id: String,
        request_id: String,
        item_id: String,
    },
    A2UiExpress {
        message_id: String,
        block_id: String,
        title: Option<String>,
    },
}

impl QuestionDockSource {
    pub fn is_respond(&self) -> bool {
        matches!(self, Self::Respond { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionDockOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionDockPrompt {
    pub id: String,
    pub question: String,
    pub multi_select: bool,
    pub allow_free_text: bool,
    pub options: Vec<QuestionDockOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionDockPayload {
    pub key: QuestionDockKey,
    pub source: QuestionDockSource,
    pub title: Option<String>,
    pub questions: Vec<QuestionDockPrompt>,
    pub turn_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionDockClosedReason {
    AlreadySettled,
    TurnNotActive,
    NotFound,
    Stopped,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuestionCheckFirstState {
    #[default]
    Idle,
    Checking,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionDockEditLock {
    Open,
    Offline,
    ReadOnly,
}

impl QuestionDockEditLock {
    pub fn can_edit(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }

    pub fn can_send(self) -> bool {
        matches!(self, Self::Open)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionDockSubmitPayload {
    Respond {
        request_id: String,
        answers: BTreeMap<String, Vec<String>>,
    },
    Messages {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionDockAction {
    Blocked,
    Advanced(usize),
    JumpedToUnanswered { index: usize, notice: String },
    Submit(QuestionDockSubmitPayload),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestionDockDraft {
    pub current_index: usize,
    pub collapsed: bool,
    pub selected_by_question: BTreeMap<String, Vec<String>>,
    pub free_text_by_question: BTreeMap<String, String>,
    pub validation_notice: Option<String>,
    pub inline_error: Option<String>,
}

impl QuestionDockDraft {
    pub fn clamp_index(&mut self, len: usize) {
        if len == 0 {
            self.current_index = 0;
        } else if self.current_index >= len {
            self.current_index = len - 1;
        }
    }

    pub fn free_text(&self, question_id: &str) -> &str {
        self.free_text_by_question
            .get(question_id)
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn set_free_text(&mut self, question_id: &str, text: String, lock: QuestionDockEditLock) {
        if !lock.can_edit() {
            return;
        }
        self.free_text_by_question
            .insert(question_id.to_string(), text);
        self.validation_notice = None;
        self.inline_error = None;
    }

    pub fn toggle_collapsed(&mut self) {
        self.collapsed = !self.collapsed;
    }

    pub fn step_question(&mut self, delta: isize, total: usize) {
        if total == 0 {
            self.current_index = 0;
            return;
        }
        let next = (self.current_index as isize + delta).clamp(0, (total - 1) as isize) as usize;
        self.current_index = next;
        self.validation_notice = None;
    }

    pub fn selected_ids(&self, question_id: &str) -> &[String] {
        self.selected_by_question
            .get(question_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

pub fn strip_recommended_marker(raw_label: &str) -> (String, bool) {
    let trimmed = desk_protocol::trim_ascii_whitespace(raw_label);
    let lower = trimmed.to_lowercase();
    for marker in RECOMMENDED_PREFIXES {
        if lower.starts_with(marker) {
            let after_len = marker.len();
            let rest = trimmed
                .char_indices()
                .nth(marker.chars().count())
                .map(|(idx, _)| {
                    trimmed[idx..]
                        .trim_start_matches(|ch: char| matches!(ch, ' ' | '\t' | '\r' | '\n'))
                })
                .unwrap_or_else(|| {
                    if trimmed.len() >= after_len {
                        trimmed[after_len..]
                            .trim_start_matches(|ch: char| matches!(ch, ' ' | '\t' | '\r' | '\n'))
                    } else {
                        ""
                    }
                });
            return (rest.to_string(), true);
        }
        if lower.ends_with(marker) {
            let marker_chars = marker.chars().count();
            let total_chars = trimmed.chars().count();
            let keep_chars = total_chars.saturating_sub(marker_chars);
            let clean: String = trimmed.chars().take(keep_chars).collect();
            return (
                clean
                    .trim_end_matches(|ch: char| matches!(ch, ' ' | '\t' | '\r' | '\n'))
                    .to_string(),
                true,
            );
        }
    }
    (trimmed.to_string(), false)
}

fn is_forbidden_question_button_label(label: &str) -> bool {
    let trimmed = label.trim();
    if trimmed.contains("승인") || trimmed.contains("허용") {
        return true;
    }
    let normalized = trimmed
        .trim_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, '.' | '!' | '?' | '·' | ',' | ':' | ';')
        })
        .trim();
    matches!(normalized, "확인" | "확인하기" | "확인했어요" | "확인함")
}

pub fn parse_flat_a2ui_express_question(
    raw: &Value,
    message_id: &str,
    block_id: &str,
    session_id: &str,
) -> Option<QuestionDockPayload> {
    let obj = raw.as_object()?;
    if obj.get("version").and_then(Value::as_str) != Some("1.0") {
        return None;
    }
    let root_id = obj.get("root").and_then(Value::as_str)?;
    let components = obj.get("components").and_then(Value::as_array)?;
    let data_model = obj.get("dataModel").and_then(Value::as_object);

    let mut by_id: BTreeMap<&str, &Value> = BTreeMap::new();
    for entry in components {
        let id = entry.get("id").and_then(Value::as_str)?;
        if by_id.insert(id, entry).is_some() {
            return None;
        }
    }

    let root = by_id.get(root_id)?;
    if root.get("component").and_then(Value::as_str) != Some("Card") {
        return None;
    }
    let col_id = root.get("child").and_then(Value::as_str)?;
    let col = by_id.get(col_id)?;
    if col.get("component").and_then(Value::as_str) != Some("Column") {
        return None;
    }
    let child_ids = col.get("children").and_then(Value::as_array)?;
    if child_ids.len() < 2 {
        return None;
    }

    let mut children: Vec<&Value> = Vec::with_capacity(child_ids.len());
    for cid in child_ids {
        let id = cid.as_str()?;
        children.push(*by_id.get(id)?);
    }

    let last = children.last()?;
    if last.get("component").and_then(Value::as_str) != Some("Button") {
        return None;
    }
    let event_name = last.pointer("/action/event/name").and_then(Value::as_str)?;
    if event_name != "choice.submit" {
        return None;
    }
    let button_label = last
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if is_forbidden_question_button_label(button_label) {
        return None;
    }

    let mut title: Option<String> = None;
    let mut start = 0usize;
    if children[0].get("component").and_then(Value::as_str) == Some("Text") {
        let text = children[0]
            .get("text")
            .and_then(Value::as_str)
            .map(desk_protocol::trim_ascii_whitespace)
            .filter(|s| !s.is_empty());
        title = text.map(ToOwned::to_owned);
        start = 1;
    }

    let end = children.len() - 1;
    if start >= end {
        return None;
    }

    let mut questions = Vec::with_capacity(end - start);
    for node in &children[start..end] {
        if node.get("component").and_then(Value::as_str) != Some("ChoicePicker") {
            return None;
        }
        let id = node.get("id").and_then(Value::as_str)?.trim();
        if id.is_empty() {
            return None;
        }
        let label = node
            .get("label")
            .and_then(Value::as_str)
            .map(desk_protocol::trim_ascii_whitespace)
            .filter(|s| !s.is_empty())?;
        let path_key = node
            .pointer("/value/@path")
            .and_then(Value::as_str)
            .and_then(|p| p.strip_prefix('/'))
            .unwrap_or(id);
        let dm_val = data_model.and_then(|dm| dm.get(path_key));
        let variant = node.get("variant").and_then(Value::as_str);
        let multi_select =
            variant == Some("multipleSelection") || dm_val.is_some_and(Value::is_array);
        let raw_options = node.get("options").and_then(Value::as_array)?;
        let mut options = Vec::with_capacity(raw_options.len());
        let mut seen_opt_ids: BTreeSet<&str> = BTreeSet::new();
        for raw_opt in raw_options {
            let opt_id = raw_opt.get("id").and_then(Value::as_str)?.trim();
            if opt_id.is_empty() || !seen_opt_ids.insert(opt_id) {
                return None;
            }
            let raw_label = raw_opt.get("label").and_then(Value::as_str)?;
            let (clean_label, marker_rec) = strip_recommended_marker(raw_label);
            if clean_label.is_empty() {
                return None;
            }
            let explicit_rec = raw_opt
                .get("recommended")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let description = raw_opt
                .get("description")
                .and_then(Value::as_str)
                .map(desk_protocol::trim_ascii_whitespace)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            options.push(QuestionDockOption {
                id: opt_id.to_string(),
                label: clean_label,
                description,
                recommended: explicit_rec || marker_rec,
            });
        }
        questions.push(QuestionDockPrompt {
            id: id.to_string(),
            question: label.to_string(),
            multi_select,
            allow_free_text: true,
            options,
        });
    }

    if questions.is_empty() {
        return None;
    }

    Some(QuestionDockPayload {
        key: QuestionDockKey::A2UiExpress {
            session_id: session_id.to_string(),
            message_id: message_id.to_string(),
            block_id: block_id.to_string(),
        },
        source: QuestionDockSource::A2UiExpress {
            message_id: message_id.to_string(),
            block_id: block_id.to_string(),
            title: title.clone(),
        },
        title,
        questions,
        turn_active: false,
    })
}

pub fn should_hide_inline_a2ui_block(
    hidden_keys: &HashSet<(String, String)>,
    message_id: &str,
    block_id: &str,
) -> bool {
    hidden_keys.contains(&(message_id.to_string(), block_id.to_string()))
}

pub fn question_dock_well_color(palette: &ThemePalette) -> u32 {
    match palette.mode {
        ThemeMode::Light => palette.bg,
        ThemeMode::Dark => palette.sunk,
    }
}

pub fn question_dock_header_label(current_index: usize, total: usize) -> String {
    if total <= 1 {
        "질문".to_string()
    } else {
        format!("질문 {} / {}", current_index.min(total - 1) + 1, total)
    }
}

pub fn question_dock_mode_label(multi_select: bool) -> &'static str {
    if multi_select {
        QUESTION_MODE_MULTI_KO
    } else {
        QUESTION_MODE_SINGLE_KO
    }
}

pub fn question_dock_other_hint(
    prompt: &QuestionDockPrompt,
    free_text: &str,
) -> Option<&'static str> {
    if !prompt.allow_free_text || free_text.trim().is_empty() {
        return None;
    }
    Some(if prompt.multi_select {
        QUESTION_OTHER_HINT_MULTI_KO
    } else {
        QUESTION_OTHER_HINT_SINGLE_KO
    })
}

pub fn question_dock_collapsed_summary(remaining_unanswered: usize, total: usize) -> String {
    if remaining_unanswered > 0 {
        format!("질문 {remaining_unanswered}개 남음")
    } else {
        format!("답 {total}개 고름")
    }
}

pub fn question_dock_submit_label(current_index: usize, total: usize) -> &'static str {
    if total <= 1 || current_index + 1 >= total {
        "답변 보내기"
    } else {
        "다음"
    }
}

pub fn format_question_side_chat_prompt(
    payload: &QuestionDockPayload,
    question_index: usize,
    follow_up: &str,
) -> String {
    let clamped = if payload.questions.is_empty() {
        0
    } else {
        question_index.min(payload.questions.len() - 1)
    };
    let mut lines = vec!["[원래 질문]".to_string()];
    if let Some(title) = payload
        .title
        .as_deref()
        .map(desk_protocol::trim_ascii_whitespace)
        .filter(|s| !s.is_empty() && *s != "질문")
    {
        lines.push(title.to_string());
    }
    if let Some(prompt) = payload.questions.get(clamped) {
        lines.push(prompt.question.clone());
        if !prompt.options.is_empty() {
            let opts = prompt
                .options
                .iter()
                .map(|o| o.label.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            lines.push(format!("선택지: {opts}"));
        }
    }
    lines.push(String::new());
    lines.push("[추가 질문]".to_string());
    lines.push(follow_up.trim().to_string());
    lines.join("\n")
}

pub fn question_dock_placeholder(prompt: &QuestionDockPrompt) -> &'static str {
    if !prompt.allow_free_text {
        QUESTION_PLACEHOLDER_LOCKED_FREE_TEXT_KO
    } else if prompt.options.is_empty() {
        QUESTION_PLACEHOLDER_TEXT_ONLY_KO
    } else {
        QUESTION_PLACEHOLDER_WITH_OPTIONS_KO
    }
}

pub fn effective_answers_for_question(
    prompt: &QuestionDockPrompt,
    draft: &QuestionDockDraft,
) -> Vec<String> {
    let selected = draft.selected_ids(&prompt.id);
    if !prompt.allow_free_text {
        return selected
            .iter()
            .filter(|id| prompt.options.iter().any(|o| &o.id == *id))
            .cloned()
            .collect();
    }
    let typed = draft.free_text(&prompt.id).trim();
    if typed.is_empty() {
        return selected.to_vec();
    }
    let mapped = prompt
        .options
        .iter()
        .find(|o| o.label == typed)
        .map(|o| o.id.clone())
        .unwrap_or_else(|| typed.to_string());
    if !prompt.multi_select {
        return vec![mapped];
    }
    let mut combined = Vec::with_capacity(selected.len() + 1);
    for id in selected {
        if !combined.contains(id) {
            combined.push(id.clone());
        }
    }
    if !combined.contains(&mapped) {
        combined.push(mapped);
    }
    combined
}

pub fn remaining_unanswered_count(
    payload: &QuestionDockPayload,
    draft: &QuestionDockDraft,
) -> usize {
    payload
        .questions
        .iter()
        .filter(|q| effective_answers_for_question(q, draft).is_empty())
        .count()
}

pub fn first_unanswered_index(
    payload: &QuestionDockPayload,
    draft: &QuestionDockDraft,
) -> Option<usize> {
    payload
        .questions
        .iter()
        .position(|q| effective_answers_for_question(q, draft).is_empty())
}

pub fn toggle_option(
    draft: &mut QuestionDockDraft,
    prompt: &QuestionDockPrompt,
    option_id: &str,
    lock: QuestionDockEditLock,
) -> Result<(), &'static str> {
    if !lock.can_edit() {
        return Err(QUESTION_READONLY_NOTICE_KO);
    }
    if !prompt.options.iter().any(|o| o.id == option_id) {
        return Ok(());
    }
    if prompt.allow_free_text
        && !prompt.multi_select
        && !draft.free_text(&prompt.id).trim().is_empty()
    {
        draft.validation_notice = Some(QUESTION_CLEAR_TEXT_FIRST_KO.to_string());
        return Err(QUESTION_CLEAR_TEXT_FIRST_KO);
    }
    let entry = draft
        .selected_by_question
        .entry(prompt.id.clone())
        .or_default();
    if prompt.multi_select {
        if let Some(pos) = entry.iter().position(|id| id == option_id) {
            entry.remove(pos);
        } else {
            entry.push(option_id.to_string());
        }
    } else {
        entry.clear();
        entry.push(option_id.to_string());
    }
    draft.validation_notice = None;
    draft.inline_error = None;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NumericShortcutContext {
    pub text_input_focused: bool,
    pub collapsed: bool,
    pub modal_open: bool,
    pub is_composing: bool,
    pub has_modifier: bool,
    pub lock: QuestionDockEditLock,
}

pub fn handle_numeric_shortcut(
    key: &str,
    ctx: NumericShortcutContext,
    prompt: &QuestionDockPrompt,
    draft: &mut QuestionDockDraft,
) -> bool {
    if ctx.text_input_focused
        || ctx.collapsed
        || ctx.modal_open
        || ctx.is_composing
        || ctx.has_modifier
        || !ctx.lock.can_edit()
    {
        return false;
    }
    if key.len() != 1 {
        return false;
    }
    let Some(ch) = key.chars().next() else {
        return false;
    };
    if !('1'..='9').contains(&ch) {
        return false;
    }
    let index = (ch as usize) - ('1' as usize);
    let Some(option) = prompt.options.get(index) else {
        return false;
    };
    let _ = toggle_option(draft, prompt, &option.id, ctx.lock);
    true
}

pub fn format_answer_labels(prompt: &QuestionDockPrompt, answer_ids: &[String]) -> String {
    answer_ids
        .iter()
        .map(|id| {
            prompt
                .options
                .iter()
                .find(|o| &o.id == id)
                .map(|o| o.label.as_str())
                .unwrap_or(id.as_str())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn build_submit_payload(
    payload: &QuestionDockPayload,
    draft: &QuestionDockDraft,
) -> QuestionDockSubmitPayload {
    match &payload.source {
        QuestionDockSource::Respond { request_id, .. } => {
            let mut answers = BTreeMap::new();
            for q in &payload.questions {
                answers.insert(q.id.clone(), effective_answers_for_question(q, draft));
            }
            QuestionDockSubmitPayload::Respond {
                request_id: request_id.clone(),
                answers,
            }
        }
        QuestionDockSource::A2UiExpress { .. } => {
            let mut lines = Vec::with_capacity(payload.questions.len() + 1);
            if let Some(title) = payload
                .title
                .as_deref()
                .map(desk_protocol::trim_ascii_whitespace)
                .filter(|s| !s.is_empty())
            {
                lines.push(title.to_string());
            }
            for q in &payload.questions {
                let ans = effective_answers_for_question(q, draft);
                lines.push(format!("{}: {}", q.question, format_answer_labels(q, &ans)));
            }
            QuestionDockSubmitPayload::Messages {
                text: lines.join("\n"),
            }
        }
    }
}

pub fn try_advance_or_submit(
    payload: &QuestionDockPayload,
    draft: &mut QuestionDockDraft,
    lock: QuestionDockEditLock,
) -> QuestionDockAction {
    if !lock.can_edit() || payload.questions.is_empty() {
        return QuestionDockAction::Blocked;
    }
    draft.clamp_index(payload.questions.len());
    let current = &payload.questions[draft.current_index];
    if effective_answers_for_question(current, draft).is_empty() {
        return QuestionDockAction::Blocked;
    }
    if draft.current_index + 1 < payload.questions.len() {
        draft.current_index += 1;
        draft.validation_notice = None;
        return QuestionDockAction::Advanced(draft.current_index);
    }
    if !lock.can_send() {
        return QuestionDockAction::Blocked;
    }
    if let Some(missing_ix) = first_unanswered_index(payload, draft) {
        let notice = format!("{}번 질문에 아직 답하지 않았어요", missing_ix + 1);
        draft.current_index = missing_ix;
        draft.collapsed = false;
        draft.validation_notice = Some(notice.clone());
        return QuestionDockAction::JumpedToUnanswered {
            index: missing_ix,
            notice,
        };
    }
    draft.validation_notice = None;
    QuestionDockAction::Submit(build_submit_payload(payload, draft))
}

pub fn classify_respond_close(
    is_already_settled: bool,
    is_turn_not_active: bool,
    is_not_found: bool,
) -> Option<QuestionDockClosedReason> {
    if is_already_settled {
        Some(QuestionDockClosedReason::AlreadySettled)
    } else if is_turn_not_active {
        Some(QuestionDockClosedReason::TurnNotActive)
    } else if is_not_found {
        Some(QuestionDockClosedReason::NotFound)
    } else {
        None
    }
}

pub fn matches_a2ui_express_reply(payload: &QuestionDockPayload, user_text: &str) -> bool {
    let normalized = user_text.replace("\r\n", "\n");
    let normalized = desk_protocol::trim_ascii_whitespace(&normalized);
    if normalized.is_empty() || payload.questions.is_empty() {
        return false;
    }
    let mut body = normalized;
    if let Some(title) = payload
        .title
        .as_deref()
        .map(desk_protocol::trim_ascii_whitespace)
        .filter(|s| !s.is_empty())
    {
        let Some((first_line, rest)) = normalized.split_once('\n') else {
            return false;
        };
        if desk_protocol::trim_ascii_whitespace(first_line) != title {
            return false;
        }
        body = rest;
    }
    if body.is_empty() {
        return false;
    }
    let mut value_start = 0usize;
    for (i, q) in payload.questions.iter().enumerate() {
        let prefix = format!("{}: ", q.question);
        if i == 0 {
            if !body.starts_with(&prefix) {
                return false;
            }
            value_start = prefix.len();
        } else {
            let marker = format!("\n{prefix}");
            let Some(rel_idx) = body[value_start..].find(&marker) else {
                return false;
            };
            let marker_idx = value_start + rel_idx;
            if body[value_start..marker_idx].trim().is_empty() {
                return false;
            }
            value_start = marker_idx + marker.len();
        }
    }
    !body[value_start..].trim().is_empty()
}

pub fn question_dock_max_card_height_px(window_height: f32) -> f32 {
    if !window_height.is_finite() || window_height <= 0.0 {
        return nara_layout::QUESTION_DOCK_MAX_HEIGHT_PX;
    }
    if window_height <= nara_layout::LANDSCAPE_COMPACT_MAX_HEIGHT_PX {
        let reserved = nara_layout::HEADER_HEIGHT_PX
            + nara_layout::CONNECTION_LINE_HEIGHT_PX
            + component_size::COMPOSER_MIN_HEIGHT
            + space::S7U;
        return (window_height - reserved)
            .min(nara_layout::QUESTION_DOCK_SHORT_MAX_HEIGHT_PX)
            .max(nara_layout::QUESTION_DOCK_COLLAPSED_HEIGHT_PX);
    }
    (window_height * nara_layout::QUESTION_DOCK_MAX_HEIGHT_RATIO)
        .min(nara_layout::QUESTION_DOCK_MAX_HEIGHT_PX)
        .max(nara_layout::QUESTION_DOCK_COLLAPSED_HEIGHT_PX)
}

pub fn should_stop_scroll_wheel_propagation(scroll: &ScrollHandle, dy: f32) -> bool {
    let max_h = f32::from(scroll.max_offset().height);
    if max_h <= 0.0 || dy.abs() <= f32::EPSILON {
        return false;
    }
    let cur_y = f32::from(scroll.offset().y);
    let prev_y = (cur_y - dy).clamp(-max_h, 0.0);
    (dy > 0.0 && prev_y < -0.5) || (dy < 0.0 && prev_y > -max_h + 0.5)
}

pub fn question_dock_max_body_height_px(window_height: f32) -> f32 {
    if !window_height.is_finite() || window_height <= 0.0 {
        return nara_layout::QUESTION_DOCK_MAX_HEIGHT_PX
            - nara_layout::QUESTION_DOCK_HEADER_RESERVE_PX;
    }
    if window_height <= nara_layout::LANDSCAPE_COMPACT_MAX_HEIGHT_PX {
        let card_budget = question_dock_max_card_height_px(window_height);
        return (card_budget - nara_layout::QUESTION_DOCK_HEADER_RESERVE_PX)
            .max(nara_layout::QUESTION_DOCK_BODY_MIN_HEIGHT_PX);
    }
    let card_budget = (window_height * nara_layout::QUESTION_DOCK_MAX_HEIGHT_RATIO)
        .min(nara_layout::QUESTION_DOCK_MAX_HEIGHT_PX);
    (card_budget - nara_layout::QUESTION_DOCK_HEADER_RESERVE_PX)
        .max(nara_layout::QUESTION_DOCK_BODY_MIN_HEIGHT_PX)
}

pub struct QuestionDockCallbacks {
    pub on_toggle_option: Arc<dyn Fn(String) + Send + Sync>,
    pub on_step: Arc<dyn Fn(isize) + Send + Sync>,
    pub on_toggle_collapse: Arc<dyn Fn() + Send + Sync>,
    pub on_submit: Arc<dyn Fn() + Send + Sync>,
    pub on_stop: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub struct QuestionDockOutcomeProps {
    pub unknown_outcome: bool,
    pub check_first_state: QuestionCheckFirstState,
    pub notice: Option<String>,
    pub on_check_first: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub struct QuestionDockRenderProps<'a> {
    pub payload: &'a QuestionDockPayload,
    pub draft: &'a QuestionDockDraft,
    pub lock: QuestionDockEditLock,
    pub is_submitting: bool,
    pub window_height: f32,
    pub show_numeric_shortcuts: bool,
    pub scroll_handle: &'a ScrollHandle,
    pub card_focus_handle: Option<&'a gpui::FocusHandle>,
    pub input_focus_handle: Option<&'a gpui::FocusHandle>,
    pub composer_input_slot: AnyElement,
    pub callbacks: QuestionDockCallbacks,
    pub palette: &'a ThemePalette,
}

fn header_icon_button(
    id: ElementId,
    icon: IconName,
    enabled: bool,
    palette: &ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(component_size::CONTROL_MD))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(if enabled { palette.fg3 } else { palette.fg4 }))
        .when(!enabled, |el| el.opacity(opacity::MUTED))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgba(palette.hov)).text_color(rgb(palette.fg)))
        })
        .child(icon_svg(
            icon,
            component_size::ICON_MD,
            Hsla::from(rgb(if enabled { palette.fg3 } else { palette.fg4 })),
        ))
}

fn footer_nav_button(id: ElementId, label: &'static str, palette: &ThemePalette) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .min_h(px(component_size::CONTROL_MD))
        .px(px(space::S2_5U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::S1U))
        .cursor_pointer()
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg2))
        .hover(|s| s.bg(rgba(palette.hov)).text_color(rgb(palette.fg)))
        .child(label)
}

fn footer_prev_button(id: ElementId, palette: &ThemePalette) -> Stateful<Div> {
    footer_nav_button(id, "‹ 이전", palette)
}

pub fn render_question_closed_notice(palette: &ThemePalette) -> Stateful<Div> {
    div()
        .id("qdock-closed-notice")
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S2_5U))
        .min_h(px(nara_layout::QUESTION_DOCK_ROW_MIN_HEIGHT_PX))
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.nara_lift()))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg3))
        .child(icon_svg(
            IconName::Bell,
            component_size::ICON_MD,
            Hsla::from(rgb(palette.fg3)),
        ))
        .child(QUESTION_CLOSED_NOTICE_KO)
}

fn option_indicator(selected: bool, multi: bool, palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .size(px(nara_layout::QUESTION_DOCK_INDICATOR_SIZE_PX))
        .rounded(px(if multi { radius::SM } else { radius::PILL }))
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |el| {
            el.bg(rgb(palette.action_bg)).child(icon_svg(
                IconName::Check,
                component_size::ICON_MD,
                Hsla::from(rgb(palette.action_fg)),
            ))
        })
        .when(!selected, |el| {
            el.border(px(border::FOCUS)).border_color(rgb(palette.fg4))
        })
}

pub fn question_dock_display_has_hidden_bidi(
    payload: &QuestionDockPayload,
    current_index: usize,
) -> bool {
    let total = payload.questions.len();
    let idx = current_index.min(total.saturating_sub(1));
    let title_hidden = idx == 0
        && payload
            .title
            .as_deref()
            .is_some_and(desk_protocol::contains_visible_bidi_or_invisible);
    let prompt_hidden = payload.questions.get(idx).is_some_and(|q| {
        desk_protocol::contains_visible_bidi_or_invisible(&q.question)
            || q.options.iter().any(|opt| {
                desk_protocol::contains_visible_bidi_or_invisible(&opt.label)
                    || opt
                        .description
                        .as_deref()
                        .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
            })
    });
    title_hidden || prompt_hidden
}

pub fn render_question_dock(props: QuestionDockRenderProps<'_>) -> Div {
    render_question_dock_with_outcome(props, None)
}

pub fn render_question_dock_with_outcome(
    props: QuestionDockRenderProps<'_>,
    outcome: Option<QuestionDockOutcomeProps>,
) -> Div {
    let palette = props.palette;
    let payload = props.payload;
    let draft = props.draft;
    let unknown_outcome = outcome.as_ref().is_some_and(|o| o.unknown_outcome);
    let check_first_state = outcome
        .as_ref()
        .map(|o| o.check_first_state)
        .unwrap_or(QuestionCheckFirstState::Idle);
    let outcome_notice = outcome.as_ref().and_then(|o| o.notice.clone());
    let on_check_first = outcome.and_then(|o| o.on_check_first);
    let is_checking = check_first_state == QuestionCheckFirstState::Checking;
    let total = payload.questions.len();
    let current_index = draft.current_index.min(total.saturating_sub(1));
    let prompt = payload.questions.get(current_index);
    let slug = payload.key.dom_slug();
    let remaining = remaining_unanswered_count(payload, draft);
    let current_answered =
        prompt.is_some_and(|q| !effective_answers_for_question(q, draft).is_empty());
    let is_last_step = total <= 1 || current_index + 1 >= total;
    let can_send = !unknown_outcome
        && if is_last_step {
            props.lock.can_send() && !props.is_submitting && current_answered
        } else {
            props.lock.can_edit() && !props.is_submitting && current_answered
        };
    let well_bg = question_dock_well_color(palette);
    let card_focus_for_card = props.card_focus_handle.cloned();
    let card_focus_for_expand = props.card_focus_handle.cloned();
    let card_focus_for_prev = props.card_focus_handle.cloned();
    let card_focus_for_collapse = props.card_focus_handle.cloned();
    let card_focus_for_opts = props.card_focus_handle.cloned();
    let card_focus_for_submit = props.card_focus_handle.cloned();
    let card_focus_for_check = props.card_focus_handle.cloned();
    let input_focus_for_well = props.input_focus_handle.cloned();

    let card_scroll = props.window_height.is_finite()
        && props.window_height > 0.0
        && props.window_height < nara_layout::NARA_COMPACT_MIN_HEIGHT_PX;
    let action_btn_size = if card_scroll {
        component_size::CONTROL_SM
    } else {
        component_size::CONTROL_MD
    };
    let submit_label = question_dock_submit_label(current_index, total);
    let on_submit = props.callbacks.on_submit.clone();
    let submit_btn = div()
        .id(ElementId::Name(format!("qdock-submit-{slug}").into()))
        .flex_shrink_0()
        .min_h(px(action_btn_size))
        .px(px(space::S4U))
        .rounded(px(radius::PILL))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(if can_send {
            palette.action_bg
        } else {
            palette.s3
        }))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if can_send {
            palette.action_fg
        } else {
            palette.fg3
        }))
        .when(can_send, |el| {
            el.cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    if !is_last_step && let Some(fh) = &card_focus_for_submit {
                        fh.focus(window);
                    }
                    on_submit();
                })
        })
        .child(if is_last_step {
            submit_label.to_string()
        } else {
            format!("{submit_label} ›")
        });

    let action_btn = if unknown_outcome {
        let can_check = !is_checking && on_check_first.is_some();
        div()
            .id(ElementId::Name(format!("qdock-check-first-{slug}").into()))
            .flex_shrink_0()
            .min_h(px(action_btn_size))
            .px(px(space::S4U))
            .rounded(px(radius::PILL))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(if can_check {
                palette.action_bg
            } else {
                palette.s3
            }))
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if can_check {
                palette.action_fg
            } else {
                palette.fg3
            }))
            .when(can_check, |el| {
                let on_check_click = on_check_first.expect("checked");
                let on_check_key = on_check_click.clone();
                el.tab_stop(true)
                    .tab_index(0)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        on_check_click();
                    })
                    .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                        let ks = &event.keystroke;
                        if ks.modifiers.control
                            || ks.modifiers.alt
                            || ks.modifiers.platform
                            || ks.modifiers.shift
                        {
                            return;
                        }
                        if matches!(ks.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            if event.is_held {
                                return;
                            }
                            if let Some(fh) = &card_focus_for_check {
                                fh.focus(window);
                            }
                            on_check_key();
                        }
                    })
            })
            .child(if is_checking {
                QUESTION_CHECKING_LABEL_KO
            } else {
                QUESTION_CHECK_FIRST_LABEL_KO
            })
    } else {
        submit_btn
    };

    let stop_btn = props
        .callbacks
        .on_stop
        .filter(|_| payload.turn_active && !unknown_outcome)
        .map(|on_stop| {
            div()
                .id(ElementId::Name(format!("qdock-stop-{slug}").into()))
                .flex_shrink_0()
                .size(px(action_btn_size))
                .rounded(px(radius::PILL))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(palette.action_bg))
                .when(props.lock.can_send(), |el| {
                    el.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            on_stop();
                        })
                })
                .when(!props.lock.can_send(), |el| el.opacity(opacity::MUTED))
                .child(icon_svg(
                    IconName::Stop,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.action_fg)),
                ))
        });

    let card_section = if let Some(q) = prompt {
        if draft.collapsed {
            let summary = question_dock_collapsed_summary(remaining, total);
            let on_toggle_collapse = props.callbacks.on_toggle_collapse.clone();
            div()
                .id(ElementId::Name(format!("qdock-card-{slug}").into()))
                .when_some(card_focus_for_card, |el, fh| el.track_focus(&fh))
                .w_full()
                .rounded(px(radius::XL))
                .bg(rgb(palette.nara_lift()))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .child(
                    div()
                        .id(ElementId::Name(format!("qdock-expand-{slug}").into()))
                        .w_full()
                        .min_h(px(nara_layout::QUESTION_DOCK_COLLAPSED_HEIGHT_PX))
                        .px(px(space::S2U))
                        .rounded(px(radius::MD))
                        .flex()
                        .items_center()
                        .gap(px(space::S3U))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(fh) = &card_focus_for_expand {
                                fh.focus(window);
                            }
                            on_toggle_collapse();
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .child(summary),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .text_color(rgb(palette.fg3))
                                .child(desk_protocol::format_visible_bidi_and_invisible(
                                    &q.question,
                                )),
                        )
                        .child(icon_svg(
                            IconName::ChevronDown,
                            component_size::ICON_MD,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                )
        } else {
            let max_body_h = question_dock_max_body_height_px(props.window_height);
            let on_prev = props.callbacks.on_step.clone();
            let on_next = props.callbacks.on_step.clone();
            let card_focus_for_next = card_focus_for_prev.clone();
            let on_collapse = props.callbacks.on_toggle_collapse.clone();
            let show_prev = current_index > 0;
            let show_readonly_next = unknown_outcome && !is_last_step;
            let other_hint = question_dock_other_hint(q, draft.free_text(&q.id));

            let header = div()
                .id(ElementId::Name(format!("qdock-header-{slug}").into()))
                .w_full()
                .min_h(px(if card_scroll {
                    component_size::CONTROL_SM
                } else {
                    nara_layout::QUESTION_DOCK_ROW_MIN_HEIGHT_PX
                }))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child(question_dock_header_label(current_index, total)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(question_dock_mode_label(q.multi_select)),
                )
                .child(
                    header_icon_button(
                        ElementId::Name(format!("qdock-collapse-{slug}").into()),
                        IconName::ChevronDown,
                        true,
                        palette,
                    )
                    .when(card_scroll, |el| el.size(px(component_size::CONTROL_SM)))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(fh) = &card_focus_for_collapse {
                            fh.focus(window);
                        }
                        on_collapse();
                    }),
                );

            let effective = effective_answers_for_question(q, draft);
            let single_free_text_override =
                q.allow_free_text && !q.multi_select && !draft.free_text(&q.id).trim().is_empty();
            let mut options_col = div().w_full().flex().flex_col().gap(px(space::S1U));
            for (opt_ix, opt) in q.options.iter().enumerate() {
                let checked = effective.contains(&opt.id);
                let dimmed = single_free_text_override || !props.lock.can_edit() || unknown_outcome;
                let on_toggle = props.callbacks.on_toggle_option.clone();
                let opt_id = opt.id.clone();
                let mut label_row = div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::BODY))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(if dimmed {
                                palette.fg3
                            } else if checked {
                                palette.fg
                            } else {
                                palette.fg2
                            }))
                            .child(desk_protocol::format_visible_bidi_and_invisible(&opt.label)),
                    );
                if opt.recommended {
                    label_row = label_row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .rounded(px(radius::SM))
                            .bg(rgba(palette.hov))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg2))
                            .child("추천"),
                    );
                }
                let mut text_col = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(label_row);
                if let Some(desc) = &opt.description {
                    text_col = text_col.child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(desk_protocol::format_visible_bidi_and_invisible(desc)),
                    );
                }

                let fh_opt = card_focus_for_opts.clone();
                let option_row = div()
                    .id(ElementId::Name(format!("qdock-opt-{slug}-{opt_ix}").into()))
                    .w_full()
                    .min_h(px(if card_scroll {
                        component_size::CONTROL_SM
                    } else {
                        nara_layout::QUESTION_DOCK_ROW_MIN_HEIGHT_PX
                    }))
                    .px(px(space::S2U))
                    .py(px(if card_scroll {
                        space::S0_5U
                    } else {
                        space::S2U
                    }))
                    .rounded(px(radius::MD))
                    .flex()
                    .items_start()
                    .gap(px(space::S3U))
                    .when(checked && !dimmed, |el| el.bg(rgb(palette.s3)))
                    .when(dimmed, |el| el.opacity(opacity::MUTED))
                    .when(
                        props.lock.can_edit()
                            && !unknown_outcome
                            && !single_free_text_override
                            && !checked,
                        |el| el.cursor_pointer().hover(|s| s.bg(rgba(palette.hov))),
                    )
                    .when(
                        props.lock.can_edit()
                            && !unknown_outcome
                            && !single_free_text_override
                            && checked,
                        |el| el.cursor_pointer(),
                    )
                    .when(props.lock.can_edit() && !unknown_outcome, |el| {
                        el.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(fh) = &fh_opt {
                                fh.focus(window);
                            }
                            on_toggle(opt_id.clone());
                        })
                    })
                    .child(option_indicator(checked, q.multi_select, palette))
                    .child(text_col)
                    .when(
                        props.show_numeric_shortcuts
                            && opt_ix < nara_layout::QUESTION_DOCK_MAX_SHORTCUT_INDEX,
                        |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .size(px(nara_layout::QUESTION_DOCK_KEYBADGE_SIZE_PX))
                                    .rounded(px(radius::SM))
                                    .bg(rgba(palette.hov))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg3))
                                    .child((opt_ix + 1).to_string()),
                            )
                        },
                    );
                options_col = options_col.child(option_row);
            }

            let max_card_height = question_dock_max_card_height_px(props.window_height);
            let body_col = if card_scroll {
                div()
                    .id(ElementId::Name(format!("qdock-body-{slug}").into()))
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
            } else {
                let body_scroll = props.scroll_handle.clone();
                div()
                    .id(ElementId::Name(format!("qdock-body-{slug}").into()))
                    .w_full()
                    .min_h(px(nara_layout::QUESTION_DOCK_BODY_MIN_HEIGHT_PX))
                    .max_h(px(max_body_h))
                    .overflow_y_scroll()
                    .track_scroll(props.scroll_handle)
                    .on_scroll_wheel(move |event: &ScrollWheelEvent, _, cx| {
                        let dy = f32::from(event.delta.pixel_delta(px(type_scale::LH_BODY)).y);
                        if should_stop_scroll_wheel_propagation(&body_scroll, dy) {
                            cx.stop_propagation();
                        }
                    })
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
            };
            let has_hidden_bidi = question_dock_display_has_hidden_bidi(payload, current_index);
            let mut body_col = body_col
                .when(current_index == 0, |col| {
                    col.when_some(payload.title.as_ref(), |c, title| {
                        c.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(desk_protocol::format_visible_bidi_and_invisible(title)),
                        )
                    })
                })
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::BODY))
                        .line_height(px(type_scale::LH_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(desk_protocol::format_visible_bidi_and_invisible(
                            &q.question,
                        )),
                )
                .when(has_hidden_bidi, |col| {
                    col.child(
                        div()
                            .id(ElementId::Name(format!("qdock-bidi-warning-{slug}").into()))
                            .w_full()
                            .min_w(px(nara_layout::ZERO_PX))
                            .flex_shrink_0()
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::SM))
                            .bg(palette.tint_bg(palette.needs))
                            .border_1()
                            .border_color(palette.tint_border(palette.needs))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.needs))
                            .child(desk_protocol::HIDDEN_BIDI_NOTICE_KO),
                    )
                });
            if !q.options.is_empty() {
                body_col = body_col.child(options_col);
            }
            if let Some(notice) = outcome_notice.as_deref().or(if unknown_outcome {
                Some(if is_checking {
                    QUESTION_CHECKING_NOTICE_KO
                } else {
                    QUESTION_UNKNOWN_OUTCOME_NOTICE_KO
                })
            } else {
                None
            }) {
                let notice_color =
                    if unknown_outcome && check_first_state == QuestionCheckFirstState::Error {
                        palette.failed
                    } else {
                        palette.fg2
                    };
                body_col = body_col.child(
                    div()
                        .id(ElementId::Name(format!("qdock-outcome-{slug}").into()))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(notice_color))
                        .child(notice.to_string()),
                );
            }
            if let Some(notice) = &draft.validation_notice {
                body_col = body_col.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(notice.clone()),
                );
            }
            if let Some(err) = &draft.inline_error {
                body_col = body_col.child(
                    div()
                        .id(ElementId::Name(format!("qdock-error-{slug}").into()))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.failed))
                        .child(err.clone()),
                );
            }
            if props.lock == QuestionDockEditLock::ReadOnly {
                body_col = body_col.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(QUESTION_READONLY_NOTICE_KO),
                );
            }

            let footer = div()
                .id(ElementId::Name(format!("qdock-footer-{slug}").into()))
                .w_full()
                .flex_shrink_0()
                .when(card_scroll, |el| el.min_h(px(component_size::CONTROL_SM)))
                .pt(px(if card_scroll {
                    space::S0_5U
                } else {
                    space::S1_5U
                }))
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .when(show_prev, |row| {
                    let fh = card_focus_for_prev.clone();
                    row.child(
                        footer_prev_button(
                            ElementId::Name(format!("qdock-prev-{slug}").into()),
                            palette,
                        )
                        .when(card_scroll, |el| el.min_h(px(component_size::CONTROL_SM)))
                        .on_mouse_down(
                            MouseButton::Left,
                            move |_, window, cx| {
                                cx.stop_propagation();
                                if let Some(fh) = &fh {
                                    fh.focus(window);
                                }
                                on_prev(-1);
                            },
                        ),
                    )
                })
                .when_some(other_hint, |row, hint| {
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(hint),
                    )
                })
                .when(other_hint.is_none(), |row| row.child(div().flex_1()))
                .when(show_readonly_next, |row| {
                    let fh = card_focus_for_next.clone();
                    row.child(
                        footer_nav_button(
                            ElementId::Name(format!("qdock-next-{slug}").into()),
                            "다음 ›",
                            palette,
                        )
                        .when(card_scroll, |el| el.min_h(px(component_size::CONTROL_SM)))
                        .on_mouse_down(
                            MouseButton::Left,
                            move |_, window, cx| {
                                cx.stop_propagation();
                                if let Some(fh) = &fh {
                                    fh.focus(window);
                                }
                                on_next(1);
                            },
                        ),
                    )
                })
                .children(stop_btn)
                .child(action_btn);

            let fh_card_hit = card_focus_for_card.clone();
            let card_base = div()
                .id(ElementId::Name(format!("qdock-card-{slug}").into()))
                .when_some(card_focus_for_card, |el, fh| el.track_focus(&fh))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    if let Some(fh) = &fh_card_hit {
                        fh.focus(window);
                    }
                })
                .w_full()
                .when(card_scroll, |el| {
                    el.flex_shrink_0().max_h(px(max_card_height))
                })
                .when(!card_scroll, |el| el.flex_shrink())
                .min_h(px(nara_layout::ZERO_PX))
                .rounded(px(radius::XL))
                .bg(rgb(palette.nara_lift()))
                .px(px(space::S4U))
                .pt(px(if card_scroll {
                    space::S0_5U
                } else {
                    space::S1U
                }))
                .pb(px(if card_scroll { space::S1U } else { space::S3U }))
                .flex()
                .flex_col()
                .gap(px(if card_scroll {
                    space::S0_5U
                } else {
                    space::S2U
                }))
                .child(header);
            let well_el = q.allow_free_text.then(|| {
                let fh_well = input_focus_for_well.clone();
                div()
                    .id(ElementId::Name(format!("qdock-well-{slug}").into()))
                    .w_full()
                    .flex_shrink_0()
                    .min_h(px(nara_layout::QUESTION_DOCK_COMPOSER_MIN_HEIGHT_PX))
                    .rounded(px(radius::MD))
                    .bg(rgb(well_bg))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .when_some(fh_well, |w, fh| {
                        let fh_click = fh.clone();
                        w.track_focus(&fh)
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                fh_click.focus(window);
                            })
                    })
                    .child(props.composer_input_slot)
            });
            if card_scroll {
                let region_scroll = props.scroll_handle.clone();
                let mut scroll_region = div()
                    .id(ElementId::Name(format!("qdock-scroll-{slug}").into()))
                    .w_full()
                    .flex_shrink()
                    .min_h(px(
                        nara_layout::QUESTION_DOCK_BODY_MIN_HEIGHT_PX + space::S2U
                    ))
                    .max_h(px(nara_layout::QUESTION_DOCK_BODY_MIN_HEIGHT_PX
                        + space::S4U
                        + space::S0_5U))
                    .overflow_y_scroll()
                    .track_scroll(props.scroll_handle)
                    .on_scroll_wheel(move |event: &ScrollWheelEvent, _, cx| {
                        let dy = f32::from(event.delta.pixel_delta(px(type_scale::LH_BODY)).y);
                        if should_stop_scroll_wheel_propagation(&region_scroll, dy) {
                            cx.stop_propagation();
                        }
                    })
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(body_col);
                if let Some(well) = well_el {
                    scroll_region = scroll_region.child(well);
                }
                card_base.child(scroll_region).child(footer)
            } else if props.window_height.is_finite()
                && props.window_height > 0.0
                && props.window_height < dim::legacy::D600
            {
                if let Some(well) = well_el {
                    body_col = body_col.child(well);
                }
                card_base.child(body_col).child(footer)
            } else {
                let mut card = card_base.child(body_col);
                if let Some(well) = well_el {
                    card = card.child(well);
                }
                card.child(footer)
            }
        }
    } else {
        div().id(ElementId::Name(format!("qdock-empty-{slug}").into()))
    };

    div()
        .w_full()
        .when(card_scroll, |el| el.flex_shrink_0())
        .when(!card_scroll, |el| el.flex_shrink())
        .min_h(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .child(card_section)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_multi_a2ui() -> Value {
        json!({
            "version": "1.0",
            "surfaceId": "express-0",
            "catalogId": "agentflow.a2ui.v1",
            "root": "root",
            "components": [
                {"id": "root", "component": "Card", "child": "c1"},
                {"id": "c1", "component": "Column", "children": ["title", "order", "screens", "send"]},
                {"id": "title", "component": "Text", "text": "앱 화면 맞추기", "variant": "h3"},
                {"id": "order", "component": "ChoicePicker", "label": "어느 앱부터 맞출까요?", "options": [
                    {"id": "web", "label": "웹", "description": "바로 확인할 수 있어요", "recommended": true},
                    {"id": "mac", "label": "Mac"},
                    {"id": "phone", "label": "휴대폰"}
                ], "value": {"@path": "/order"}},
                {"id": "screens", "component": "ChoicePicker", "label": "어느 화면을 넣을까요?", "options": [
                    {"id": "chat", "label": "대화", "recommended": true},
                    {"id": "ask", "label": "확인"}
                ], "value": {"@path": "/screens"}, "variant": "multipleSelection"},
                {"id": "send", "component": "Button", "label": "보내기", "action": {"event": {"name": "choice.submit", "context": {"order": {"@path": "/order"}, "screens": {"@path": "/screens"}}}}}
            ],
            "dataModel": {"order": "", "screens": []}
        })
    }

    #[test]
    fn strip_recommended_handles_prefix_and_suffix_case_insensitively() {
        assert_eq!(
            strip_recommended_marker("옵션 A (추천)"),
            ("옵션 A".to_string(), true)
        );
        assert_eq!(
            strip_recommended_marker("(Recommended) Option B"),
            ("Option B".to_string(), true)
        );
        assert_eq!(
            strip_recommended_marker("Option C (recommended)"),
            ("Option C".to_string(), true)
        );
        assert_eq!(
            strip_recommended_marker("일반 옵션"),
            ("일반 옵션".to_string(), false)
        );
    }

    #[test]
    fn parse_flat_a2ui_express_distinguishes_question_cards_and_keeps_unique_keys() {
        let p1 = parse_flat_a2ui_express_question(&sample_multi_a2ui(), "msg-1", "blk-0", "s-1")
            .expect("valid express question");
        let p2 = parse_flat_a2ui_express_question(&sample_multi_a2ui(), "msg-1", "blk-1", "s-1")
            .expect("second valid express question");
        assert_ne!(p1.key, p2.key);
        assert_eq!(p1.title.as_deref(), Some("앱 화면 맞추기"));
        assert_eq!(p1.questions.len(), 2);
        assert!(!p1.questions[0].multi_select);
        assert!(p1.questions[0].options[0].recommended);
        assert_eq!(
            p1.questions[0].options[0].description.as_deref(),
            Some("바로 확인할 수 있어요")
        );
        assert!(p1.questions[1].multi_select);

        let mut hidden = HashSet::new();
        hidden.insert(("msg-1".to_string(), "blk-0".to_string()));
        assert!(should_hide_inline_a2ui_block(&hidden, "msg-1", "blk-0"));
        assert!(!should_hide_inline_a2ui_block(&hidden, "msg-1", "blk-1"));

        let mut mixed = sample_multi_a2ui();
        mixed["components"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "tf", "component": "TextField", "label": "메모"}));
        mixed["components"][1]["children"]
            .as_array_mut()
            .unwrap()
            .insert(2, json!("tf"));
        assert!(parse_flat_a2ui_express_question(&mixed, "msg-1", "blk-2", "s-1").is_none());
    }

    #[test]
    fn single_select_free_text_overrides_and_restores_selection() {
        let payload = parse_flat_a2ui_express_question(&sample_multi_a2ui(), "m1", "b0", "s1")
            .expect("payload");
        let mut draft = QuestionDockDraft::default();
        let q0 = &payload.questions[0];

        toggle_option(&mut draft, q0, "web", QuestionDockEditLock::Open).expect("pick web");
        assert_eq!(effective_answers_for_question(q0, &draft), vec!["web"]);

        draft.set_free_text(&q0.id, "데스크톱".to_string(), QuestionDockEditLock::Open);
        assert_eq!(effective_answers_for_question(q0, &draft), vec!["데스크톱"]);
        assert!(toggle_option(&mut draft, q0, "mac", QuestionDockEditLock::Open).is_err());

        draft.set_free_text(&q0.id, String::new(), QuestionDockEditLock::Open);
        assert_eq!(effective_answers_for_question(q0, &draft), vec!["web"]);
    }

    #[test]
    fn multi_select_appends_without_duplication_and_maps_exact_label_to_id() {
        let payload = parse_flat_a2ui_express_question(&sample_multi_a2ui(), "m1", "b0", "s1")
            .expect("payload");
        let mut draft = QuestionDockDraft::default();
        let q1 = &payload.questions[1];

        toggle_option(&mut draft, q1, "chat", QuestionDockEditLock::Open).expect("pick chat");
        draft.set_free_text(&q1.id, "대화".to_string(), QuestionDockEditLock::Open);
        assert_eq!(effective_answers_for_question(q1, &draft), vec!["chat"]);

        draft.set_free_text(&q1.id, "확인".to_string(), QuestionDockEditLock::Open);
        assert_eq!(
            effective_answers_for_question(q1, &draft),
            vec!["chat", "ask"]
        );
    }

    #[test]
    fn numeric_shortcuts_never_fire_inside_text_inputs_or_modifiers() {
        let payload = parse_flat_a2ui_express_question(&sample_multi_a2ui(), "m1", "b0", "s1")
            .expect("payload");
        let mut draft = QuestionDockDraft::default();
        let q0 = &payload.questions[0];

        assert!(!handle_numeric_shortcut(
            "1",
            NumericShortcutContext {
                text_input_focused: true,
                collapsed: false,
                modal_open: false,
                is_composing: false,
                has_modifier: false,
                lock: QuestionDockEditLock::Open,
            },
            q0,
            &mut draft
        ));
        assert!(!handle_numeric_shortcut(
            "10개",
            NumericShortcutContext {
                text_input_focused: true,
                collapsed: false,
                modal_open: false,
                is_composing: false,
                has_modifier: false,
                lock: QuestionDockEditLock::Open,
            },
            q0,
            &mut draft
        ));
        assert!(!handle_numeric_shortcut(
            "2",
            NumericShortcutContext {
                text_input_focused: false,
                collapsed: true,
                modal_open: false,
                is_composing: false,
                has_modifier: false,
                lock: QuestionDockEditLock::Open,
            },
            q0,
            &mut draft
        ));
        assert!(!handle_numeric_shortcut(
            "2",
            NumericShortcutContext {
                text_input_focused: false,
                collapsed: false,
                modal_open: false,
                is_composing: true,
                has_modifier: false,
                lock: QuestionDockEditLock::Open,
            },
            q0,
            &mut draft
        ));
        assert!(!handle_numeric_shortcut(
            "2",
            NumericShortcutContext {
                text_input_focused: false,
                collapsed: false,
                modal_open: false,
                is_composing: false,
                has_modifier: true,
                lock: QuestionDockEditLock::Open,
            },
            q0,
            &mut draft
        ));
        assert!(draft.selected_ids(&q0.id).is_empty());

        assert!(handle_numeric_shortcut(
            "2",
            NumericShortcutContext {
                text_input_focused: false,
                collapsed: false,
                modal_open: false,
                is_composing: false,
                has_modifier: false,
                lock: QuestionDockEditLock::Open,
            },
            q0,
            &mut draft
        ));
        assert_eq!(effective_answers_for_question(q0, &draft), vec!["mac"]);
    }

    #[test]
    fn offline_allows_selection_and_advance_blocks_final_send_while_readonly_blocks_all() {
        let payload = parse_flat_a2ui_express_question(&sample_multi_a2ui(), "m1", "b0", "s1")
            .expect("payload");
        let mut draft = QuestionDockDraft::default();
        let q0 = &payload.questions[0];

        assert!(toggle_option(&mut draft, q0, "web", QuestionDockEditLock::Offline).is_ok());
        draft.set_free_text(&q0.id, "커스텀".to_string(), QuestionDockEditLock::Offline);
        assert_eq!(
            try_advance_or_submit(&payload, &mut draft, QuestionDockEditLock::Offline),
            QuestionDockAction::Advanced(1)
        );
        let q1 = &payload.questions[1];
        assert!(toggle_option(&mut draft, q1, "chat", QuestionDockEditLock::Offline).is_ok());
        assert_eq!(
            try_advance_or_submit(&payload, &mut draft, QuestionDockEditLock::Offline),
            QuestionDockAction::Blocked
        );

        let mut ro_draft = QuestionDockDraft::default();
        assert!(toggle_option(&mut ro_draft, q0, "web", QuestionDockEditLock::ReadOnly).is_err());
        ro_draft.set_free_text(
            &q0.id,
            "blocked".to_string(),
            QuestionDockEditLock::ReadOnly,
        );
        assert_eq!(ro_draft.free_text(&q0.id), "");
        assert_eq!(
            try_advance_or_submit(&payload, &mut ro_draft, QuestionDockEditLock::ReadOnly),
            QuestionDockAction::Blocked
        );

        let mut locked_q = q0.clone();
        locked_q.allow_free_text = false;
        let mut locked_draft = QuestionDockDraft::default();
        locked_draft.set_free_text(
            &locked_q.id,
            "ignored".to_string(),
            QuestionDockEditLock::Open,
        );
        assert!(
            toggle_option(
                &mut locked_draft,
                &locked_q,
                "mac",
                QuestionDockEditLock::Open
            )
            .is_ok()
        );
        assert_eq!(
            effective_answers_for_question(&locked_q, &locked_draft),
            vec!["mac"]
        );
    }

    #[test]
    fn submit_jumps_to_unanswered_question_and_builds_expected_wire_payload() {
        let payload = parse_flat_a2ui_express_question(&sample_multi_a2ui(), "m1", "b0", "s1")
            .expect("payload");
        let mut draft = QuestionDockDraft::default();
        draft.current_index = 1;
        toggle_option(
            &mut draft,
            &payload.questions[1],
            "chat",
            QuestionDockEditLock::Open,
        )
        .expect("pick chat");
        assert_eq!(
            try_advance_or_submit(&payload, &mut draft, QuestionDockEditLock::Open),
            QuestionDockAction::JumpedToUnanswered {
                index: 0,
                notice: "1번 질문에 아직 답하지 않았어요".to_string(),
            }
        );
        assert!(!draft.collapsed);

        toggle_option(
            &mut draft,
            &payload.questions[0],
            "web",
            QuestionDockEditLock::Open,
        )
        .expect("pick web");
        assert_eq!(
            try_advance_or_submit(&payload, &mut draft, QuestionDockEditLock::Open),
            QuestionDockAction::Advanced(1)
        );
        assert_eq!(
            try_advance_or_submit(&payload, &mut draft, QuestionDockEditLock::Open),
            QuestionDockAction::Submit(QuestionDockSubmitPayload::Messages {
                text: "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화"
                    .to_string(),
            })
        );
    }

    #[test]
    fn short_viewport_caps_body_height_leaving_composer_space() {
        let short = question_dock_max_body_height_px(390.0);
        let short_card = question_dock_max_card_height_px(380.0);
        let normal = question_dock_max_body_height_px(900.0);
        assert!(short <= nara_layout::QUESTION_DOCK_SHORT_MAX_HEIGHT_PX);
        assert!(short >= nara_layout::QUESTION_DOCK_BODY_MIN_HEIGHT_PX);
        assert!(
            short_card
                + component_size::COMPOSER_MIN_HEIGHT
                + nara_layout::HEADER_HEIGHT_PX
                + nara_layout::CONNECTION_LINE_HEIGHT_PX
                + space::S7U
                <= 380.0,
            "card {short_card} + chrome + composer must fit inside 380px viewport"
        );
        assert!(normal > short);
        assert!(normal >= nara_layout::QUESTION_DOCK_BODY_MIN_HEIGHT_PX * 2.0);
    }

    #[test]
    fn submit_label_and_side_chat_prompt_match_contract() {
        assert_eq!(question_dock_submit_label(0, 2), "다음");
        assert_eq!(question_dock_submit_label(1, 2), "답변 보내기");
        assert_eq!(question_dock_submit_label(0, 1), "답변 보내기");

        let payload = QuestionDockPayload {
            key: QuestionDockKey::Respond {
                session_id: "s1".into(),
                request_id: "r1".into(),
            },
            source: QuestionDockSource::Respond {
                inbox_id: "i1".into(),
                request_id: "r1".into(),
                item_id: "it1".into(),
            },
            title: Some("배포 확인".into()),
            questions: vec![QuestionDockPrompt {
                id: "q1".into(),
                question: "어느 앱부터 맞출까요?".into(),
                multi_select: false,
                allow_free_text: true,
                options: vec![
                    QuestionDockOption {
                        id: "web".into(),
                        label: "웹".into(),
                        description: None,
                        recommended: false,
                    },
                    QuestionDockOption {
                        id: "mac".into(),
                        label: "Mac".into(),
                        description: None,
                        recommended: false,
                    },
                ],
            }],
            turn_active: true,
        };
        let prompt = format_question_side_chat_prompt(&payload, 0, "  추가 질문\n둘째 줄  ");
        assert!(prompt.contains("[원래 질문]"));
        assert!(prompt.contains("배포 확인"));
        assert!(prompt.contains("어느 앱부터 맞출까요?"));
        assert!(prompt.contains("선택지: 웹 / Mac"));
        assert!(prompt.contains("[추가 질문]\n추가 질문\n둘째 줄"));
        assert!(!prompt.contains("기타 답변"));
        assert!(!question_dock_display_has_hidden_bidi(&payload, 0));

        let bidi_payload = QuestionDockPayload {
            key: QuestionDockKey::A2UiExpress {
                session_id: "s1".into(),
                message_id: "m1".into(),
                block_id: "b1".into(),
            },
            source: QuestionDockSource::A2UiExpress {
                message_id: "m1".into(),
                block_id: "b1".into(),
                title: Some("\u{2028}배포 확인\u{2029}".into()),
            },
            title: Some("\u{2028}배포 확인\u{2029}".into()),
            questions: vec![QuestionDockPrompt {
                id: "q-bidi".into(),
                question: "실행할 대상을 \u{202E}txt.exe 골라 주세요".into(),
                multi_select: false,
                allow_free_text: true,
                options: vec![QuestionDockOption {
                    id: "opt-raw".into(),
                    label: "안전\u{200B}실행".into(),
                    description: Some("설명 ★\u{200D}★ 확인".into()),
                    recommended: false,
                }],
            }],
            turn_active: true,
        };
        assert!(question_dock_display_has_hidden_bidi(&bidi_payload, 0));
        assert_eq!(
            desk_protocol::format_visible_bidi_and_invisible(
                bidi_payload.title.as_deref().unwrap()
            ),
            "<U+2028>배포 확인<U+2029>"
        );
        assert_eq!(
            desk_protocol::format_visible_bidi_and_invisible(&bidi_payload.questions[0].question),
            "실행할 대상을 <U+202E>txt.exe 골라 주세요"
        );
        assert_eq!(
            desk_protocol::format_visible_bidi_and_invisible(
                &bidi_payload.questions[0].options[0].label
            ),
            "안전<U+200B>실행"
        );
        assert_eq!(
            desk_protocol::format_visible_bidi_and_invisible(
                bidi_payload.questions[0].options[0]
                    .description
                    .as_deref()
                    .unwrap()
            ),
            "설명 ★<U+200D>★ 확인"
        );
        let mut bidi_draft = QuestionDockDraft::default();
        toggle_option(
            &mut bidi_draft,
            &bidi_payload.questions[0],
            "opt-raw",
            QuestionDockEditLock::Open,
        )
        .expect("pick bidi opt");
        assert_eq!(
            build_submit_payload(&bidi_payload, &bidi_draft),
            QuestionDockSubmitPayload::Messages {
                text: "\u{2028}배포 확인\u{2029}\n실행할 대상을 \u{202E}txt.exe 골라 주세요: 안전\u{200B}실행"
                    .to_string(),
            }
        );
        let side_prompt = format_question_side_chat_prompt(&bidi_payload, 0, "확인");
        assert!(side_prompt.contains("실행할 대상을 \u{202E}txt.exe 골라 주세요"));
        assert!(side_prompt.contains("선택지: 안전\u{200B}실행"));
        assert!(!side_prompt.contains("<U+202E>"));
        assert!(!side_prompt.contains("<U+200B>"));

        let mut a2ui_sep = sample_multi_a2ui();
        a2ui_sep["components"][2]["text"] = json!("\u{2028}앱 화면\u{2029}");
        a2ui_sep["components"][3]["options"][0]["description"] = json!("\u{2028}설명\u{2029}");
        let parsed_sep =
            parse_flat_a2ui_express_question(&a2ui_sep, "m2", "b2", "s1").expect("parsed sep");
        assert_eq!(parsed_sep.title.as_deref(), Some("\u{2028}앱 화면\u{2029}"));
        assert_eq!(
            parsed_sep.questions[0].options[0].description.as_deref(),
            Some("\u{2028}설명\u{2029}")
        );
        assert!(question_dock_display_has_hidden_bidi(&parsed_sep, 0));
    }
}
