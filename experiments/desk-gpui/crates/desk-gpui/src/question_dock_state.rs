use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::ScrollHandle;

use crate::genui_view::inline_a2ui_block_id;
use crate::session_question_card::{SessionQuestionMeta, SessionQuestionRespondHandler};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};
use crate::ui_components::nara::{
    NumericShortcutContext, QuestionDockAction, QuestionDockClosedReason, QuestionDockDraft,
    QuestionDockEditLock, QuestionDockKey, QuestionDockOption, QuestionDockPayload,
    QuestionDockPrompt, QuestionDockSubmitPayload, handle_numeric_shortcut,
    parse_flat_a2ui_express_question, should_hide_inline_a2ui_block, strip_recommended_marker,
    toggle_option, try_advance_or_submit,
};

pub(crate) fn payload_from_session_question(
    meta: &SessionQuestionMeta,
    turn_active: bool,
) -> QuestionDockPayload {
    let questions = meta
        .questions
        .iter()
        .map(|q| {
            let options = q
                .options
                .iter()
                .map(|o| {
                    let (clean_label, marker_rec) = strip_recommended_marker(&o.label);
                    let label = if clean_label.is_empty() {
                        o.label.clone()
                    } else {
                        clean_label
                    };
                    QuestionDockOption {
                        id: o.id.clone(),
                        label,
                        description: o
                            .description
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        recommended: marker_rec,
                    }
                })
                .collect();
            QuestionDockPrompt {
                id: q.id.clone(),
                question: q.question.clone(),
                multi_select: q.multi_select,
                allow_free_text: q.allow_free_text,
                options,
            }
        })
        .collect();
    let title = {
        let trimmed = meta.title.trim();
        (!trimmed.is_empty() && trimmed != "질문").then(|| trimmed.to_string())
    };
    QuestionDockPayload {
        key: QuestionDockKey::Respond {
            session_id: meta.session_id.clone(),
            request_id: meta.request_id.clone(),
        },
        source: crate::ui_components::nara::QuestionDockSource::Respond {
            inbox_id: meta.inbox_id.clone(),
            request_id: meta.request_id.clone(),
            item_id: meta.item_id.clone(),
        },
        title,
        questions,
        turn_active,
    }
}

pub(crate) fn find_active_a2ui_express_question(
    items: &[ThreadItemView],
    session_id: &str,
    submitted_keys: &HashSet<(String, String)>,
) -> Option<QuestionDockPayload> {
    for item in items.iter().rev() {
        match item.role_kind {
            ThreadRoleKind::User => return None,
            ThreadRoleKind::Assistant => {
                if let Some(blocks) = &item.genui_blocks {
                    for blk in blocks.iter() {
                        let block_id = inline_a2ui_block_id(&item.id, blk.fence_index());
                        if should_hide_inline_a2ui_block(submitted_keys, &item.id, &block_id) {
                            continue;
                        }
                        if let Some(raw_a2ui) = blk.source().a2ui.as_ref()
                            && let Some(payload) = parse_flat_a2ui_express_question(
                                raw_a2ui, &item.id, &block_id, session_id,
                            )
                        {
                            return Some(payload);
                        }
                    }
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

pub(crate) struct QuestionDockController {
    pub active_payload: Option<QuestionDockPayload>,
    pub respond_payload: Option<QuestionDockPayload>,
    pub respond_meta: Option<SessionQuestionMeta>,
    pub respond_handler: Option<SessionQuestionRespondHandler>,
    pub stop_handler: Option<Arc<dyn Fn() + Send + Sync>>,
    pub respond_gate_blocked: bool,
    pub drafts: HashMap<QuestionDockKey, QuestionDockDraft>,
    pub scroll_handles: HashMap<QuestionDockKey, ScrollHandle>,
    pub submitted_a2ui_keys: HashSet<(String, String)>,
    pub saved_composer_draft: Option<String>,
    pub closed_notice_session_id: Option<String>,
    pub submitting: bool,
    pub free_text_focused: bool,
}

impl Default for QuestionDockController {
    fn default() -> Self {
        Self {
            active_payload: None,
            respond_payload: None,
            respond_meta: None,
            respond_handler: None,
            stop_handler: None,
            respond_gate_blocked: false,
            drafts: HashMap::new(),
            scroll_handles: HashMap::new(),
            submitted_a2ui_keys: HashSet::new(),
            saved_composer_draft: None,
            closed_notice_session_id: None,
            submitting: false,
            free_text_focused: false,
        }
    }
}

impl QuestionDockController {
    pub(crate) fn draft_mut(&mut self, key: &QuestionDockKey) -> &mut QuestionDockDraft {
        self.drafts.entry(key.clone()).or_default()
    }

    pub(crate) fn draft_for(&self, key: &QuestionDockKey) -> QuestionDockDraft {
        self.drafts.get(key).cloned().unwrap_or_default()
    }

    pub(crate) fn scroll_handle(&mut self, key: &QuestionDockKey) -> ScrollHandle {
        self.scroll_handles.entry(key.clone()).or_default().clone()
    }

    pub(crate) fn current_prompt(&self) -> Option<&QuestionDockPrompt> {
        let payload = self.active_payload.as_ref()?;
        let draft = self.drafts.get(&payload.key);
        let ix = draft
            .map(|d| d.current_index)
            .unwrap_or(0)
            .min(payload.questions.len().saturating_sub(1));
        payload.questions.get(ix)
    }

    pub(crate) fn hidden_inline_keys(&self) -> HashSet<(String, String)> {
        let mut keys = self.submitted_a2ui_keys.clone();
        if let Some(QuestionDockPayload {
            key:
                QuestionDockKey::A2UiExpress {
                    message_id,
                    block_id,
                    ..
                },
            ..
        }) = &self.active_payload
        {
            keys.insert((message_id.clone(), block_id.clone()));
        }
        keys
    }

    pub(crate) fn should_show_closed_notice(&self, session_id: Option<&str>) -> bool {
        self.active_payload.is_none()
            && session_id.is_some()
            && self.closed_notice_session_id.as_deref() == session_id
    }

    pub(crate) fn mark_closed_for_session(&mut self, session_id: &str) {
        self.respond_payload = None;
        self.respond_meta = None;
        self.active_payload = None;
        self.submitting = false;
        self.closed_notice_session_id = Some(session_id.to_string());
    }

    pub(crate) fn mark_respond_error(
        &mut self,
        session_id: &str,
        message: String,
        reason: Option<QuestionDockClosedReason>,
    ) {
        self.submitting = false;
        if reason.is_some() {
            self.mark_closed_for_session(session_id);
            return;
        }
        if let Some(key) = self.active_payload.as_ref().map(|p| p.key.clone()) {
            self.draft_mut(&key).inline_error = Some(message);
        }
    }

    pub(crate) fn mark_a2ui_submitted(&mut self, message_id: &str, block_id: &str) {
        self.submitted_a2ui_keys
            .insert((message_id.to_string(), block_id.to_string()));
        self.submitting = false;
        if matches!(
            &self.active_payload,
            Some(QuestionDockPayload {
                key: QuestionDockKey::A2UiExpress {
                    message_id: m,
                    block_id: b,
                    ..
                },
                ..
            }) if m == message_id && b == block_id
        ) {
            self.active_payload = None;
        }
    }

    pub(crate) fn clear_for_session_switch(&mut self) {
        self.active_payload = None;
        self.respond_payload = None;
        self.respond_meta = None;
        self.respond_gate_blocked = false;
        self.closed_notice_session_id = None;
        self.submitting = false;
        self.saved_composer_draft = None;
        self.free_text_focused = false;
    }

    pub(crate) fn sync_active_payload(
        &mut self,
        next: Option<QuestionDockPayload>,
        current_composer_text: &str,
    ) -> Option<String> {
        let prev_key = self.active_payload.as_ref().map(|p| p.key.clone());
        let next_key = next.as_ref().map(|p| p.key.clone());
        if prev_key == next_key {
            self.active_payload = next;
            return None;
        }
        if prev_key.is_none() && next.is_some() {
            self.saved_composer_draft = Some(current_composer_text.to_string());
        }
        self.active_payload = next;
        if let Some(payload) = &self.active_payload {
            self.closed_notice_session_id = None;
            let key = payload.key.clone();
            let draft = self.drafts.entry(key).or_default();
            draft.clamp_index(payload.questions.len());
            let qid = payload
                .questions
                .get(draft.current_index)
                .map(|q| q.id.as_str())
                .unwrap_or("");
            Some(draft.free_text(qid).to_string())
        } else {
            self.free_text_focused = false;
            self.saved_composer_draft.take()
        }
    }

    pub(crate) fn toggle_option_for_current(
        &mut self,
        option_id: &str,
        lock: QuestionDockEditLock,
    ) {
        let Some(payload) = self.active_payload.clone() else {
            return;
        };
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        if let Some(prompt) = payload.questions.get(draft.current_index) {
            let _ = toggle_option(draft, prompt, option_id, lock);
        }
    }

    pub(crate) fn step_question(
        &mut self,
        delta: isize,
        current_free_text: &str,
        lock: QuestionDockEditLock,
    ) -> Option<String> {
        let payload = self.active_payload.clone()?;
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        if let Some(prev_q) = payload.questions.get(draft.current_index) {
            draft.set_free_text(&prev_q.id, current_free_text.to_string(), lock);
        }
        draft.step_question(delta, payload.questions.len());
        payload
            .questions
            .get(draft.current_index)
            .map(|q| draft.free_text(&q.id).to_string())
    }

    pub(crate) fn sync_free_text(&mut self, text: &str, lock: QuestionDockEditLock) {
        let Some(payload) = self.active_payload.clone() else {
            return;
        };
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        if let Some(prompt) = payload.questions.get(draft.current_index) {
            if draft.free_text(&prompt.id) != text {
                draft.set_free_text(&prompt.id, text.to_string(), lock);
            }
        }
    }

    pub(crate) fn advance_or_submit(
        &mut self,
        current_free_text: &str,
        lock: QuestionDockEditLock,
    ) -> (QuestionDockAction, Option<String>) {
        let Some(payload) = self.active_payload.clone() else {
            return (QuestionDockAction::Blocked, None);
        };
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        if let Some(q) = payload.questions.get(draft.current_index) {
            draft.set_free_text(&q.id, current_free_text.to_string(), lock);
        }
        let action = try_advance_or_submit(&payload, draft, lock);
        let next_text = match &action {
            QuestionDockAction::Advanced(ix)
            | QuestionDockAction::JumpedToUnanswered { index: ix, .. } => payload
                .questions
                .get(*ix)
                .map(|q| draft.free_text(&q.id).to_string()),
            QuestionDockAction::Submit(QuestionDockSubmitPayload::Respond { .. })
            | QuestionDockAction::Submit(QuestionDockSubmitPayload::Messages { .. }) => {
                self.submitting = true;
                None
            }
            QuestionDockAction::Blocked => None,
        };
        (action, next_text)
    }

    pub(crate) fn try_numeric_shortcut(
        &mut self,
        key: &str,
        text_input_focused: bool,
        modal_open: bool,
        is_composing: bool,
        has_modifier: bool,
        lock: QuestionDockEditLock,
    ) -> bool {
        let Some(payload) = self.active_payload.clone() else {
            return false;
        };
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        let Some(prompt) = payload.questions.get(draft.current_index) else {
            return false;
        };
        let collapsed = draft.collapsed;
        handle_numeric_shortcut(
            key,
            NumericShortcutContext {
                text_input_focused,
                collapsed,
                modal_open,
                is_composing,
                has_modifier,
                lock,
            },
            prompt,
            draft,
        )
    }
}
