use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::ScrollHandle;

use crate::genui_view::inline_a2ui_block_id;
use crate::session_question_card::{SessionQuestionMeta, SessionQuestionRespondHandler};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};
use crate::ui_components::nara::{
    NumericShortcutContext, QUESTION_STILL_OPEN_NOTICE_KO, QuestionCheckFirstState,
    QuestionDockAction, QuestionDockClosedReason, QuestionDockDraft, QuestionDockEditLock,
    QuestionDockKey, QuestionDockOption, QuestionDockPayload, QuestionDockPrompt,
    QuestionDockSubmitPayload, handle_numeric_shortcut, parse_flat_a2ui_express_question,
    should_hide_inline_a2ui_block, strip_recommended_marker, toggle_option, try_advance_or_submit,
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
                            .map(desk_protocol::trim_ascii_whitespace)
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
        let trimmed = desk_protocol::trim_ascii_whitespace(&meta.title);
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
    turn_active: bool,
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
                            && let Some(mut payload) = parse_flat_a2ui_express_question(
                                raw_a2ui, &item.id, &block_id, session_id,
                            )
                        {
                            payload.turn_active = turn_active;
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

#[derive(Debug, Clone)]
pub(crate) struct PendingA2UiDockSubmit {
    pub session_id: String,
    pub message_id: String,
    pub block_id: String,
    pub sent_text: String,
    pub payload: QuestionDockPayload,
}

#[derive(Debug, Clone)]
pub(crate) struct QuestionOutcomeState {
    pub unknown_outcome: bool,
    pub check_state: QuestionCheckFirstState,
    pub notice: Option<String>,
    pub generation: u64,
    pub sent_text: Option<String>,
    pub min_thread_gen: Option<u64>,
}

pub(crate) struct QuestionDockController {
    pub active_payload: Option<QuestionDockPayload>,
    pub respond_payload: Option<QuestionDockPayload>,
    pub respond_meta: Option<SessionQuestionMeta>,
    pub respond_handler: Option<SessionQuestionRespondHandler>,
    pub stop_handler: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    pub respond_gate_blocked: bool,
    pub drafts: HashMap<QuestionDockKey, QuestionDockDraft>,
    pub scroll_handles: HashMap<QuestionDockKey, ScrollHandle>,
    pub submitted_a2ui_keys: HashSet<(String, String)>,
    pub settled_respond_keys: HashSet<(String, String)>,
    pub pending_a2ui_submit: Option<PendingA2UiDockSubmit>,
    pub in_flight_a2ui_dock: HashMap<u64, PendingA2UiDockSubmit>,
    pub a2ui_retry_ids: HashMap<(String, String, String), (String, String)>,
    pub outcome_states: HashMap<QuestionDockKey, QuestionOutcomeState>,
    pub outcome_check_generations: HashMap<QuestionDockKey, u64>,
    pub saved_composer_drafts: HashMap<String, String>,
    pub closed_notice_session_id: Option<String>,
    pub submitting_dock_key: Option<QuestionDockKey>,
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
            settled_respond_keys: HashSet::new(),
            pending_a2ui_submit: None,
            in_flight_a2ui_dock: HashMap::new(),
            a2ui_retry_ids: HashMap::new(),
            outcome_states: HashMap::new(),
            outcome_check_generations: HashMap::new(),
            saved_composer_drafts: HashMap::new(),
            closed_notice_session_id: None,
            submitting_dock_key: None,
        }
    }
}

impl QuestionDockController {
    pub(crate) fn a2ui_client_message_id(
        &mut self,
        session_id: &str,
        message_id: &str,
        block_id: &str,
        sent_text: &str,
    ) -> String {
        let key = (
            session_id.to_string(),
            message_id.to_string(),
            block_id.to_string(),
        );
        if let Some((prev_text, prev_id)) = self.a2ui_retry_ids.get(&key)
            && prev_text == sent_text
        {
            return prev_id.clone();
        }
        let next_id = desk_protocol::new_review_client_message_id();
        self.a2ui_retry_ids
            .insert(key, (sent_text.to_string(), next_id.clone()));
        next_id
    }

    pub(crate) fn clear_a2ui_retry_id(
        &mut self,
        session_id: &str,
        message_id: &str,
        block_id: &str,
    ) {
        self.a2ui_retry_ids.remove(&(
            session_id.to_string(),
            message_id.to_string(),
            block_id.to_string(),
        ));
    }

    fn next_outcome_generation(&mut self, key: &QuestionDockKey) -> u64 {
        let next = self
            .outcome_check_generations
            .get(key)
            .copied()
            .unwrap_or(0)
            .wrapping_add(1);
        self.outcome_check_generations.insert(key.clone(), next);
        next
    }

    pub(crate) fn outcome_for(&self, key: &QuestionDockKey) -> Option<&QuestionOutcomeState> {
        self.outcome_states.get(key)
    }

    pub(crate) fn is_outcome_uncertain(&self, key: &QuestionDockKey) -> bool {
        self.outcome_states
            .get(key)
            .is_some_and(|o| o.unknown_outcome)
    }

    pub(crate) fn mark_outcome_uncertain(
        &mut self,
        key: QuestionDockKey,
        sent_text: Option<String>,
    ) -> u64 {
        let generation = self.next_outcome_generation(&key);
        self.outcome_states.insert(
            key,
            QuestionOutcomeState {
                unknown_outcome: true,
                check_state: QuestionCheckFirstState::Idle,
                notice: None,
                generation,
                sent_text,
                min_thread_gen: None,
            },
        );
        generation
    }

    pub(crate) fn begin_outcome_check(&mut self, key: &QuestionDockKey) -> Option<u64> {
        let existing = self.outcome_states.get(key)?;
        if !existing.unknown_outcome || existing.check_state == QuestionCheckFirstState::Checking {
            return None;
        }
        let sent_text = existing.sent_text.clone();
        let generation = self.next_outcome_generation(key);
        self.outcome_states.insert(
            key.clone(),
            QuestionOutcomeState {
                unknown_outcome: true,
                check_state: QuestionCheckFirstState::Checking,
                notice: None,
                generation,
                sent_text,
                min_thread_gen: None,
            },
        );
        Some(generation)
    }

    pub(crate) fn bind_outcome_check_gen(&mut self, session_id: &str, thread_gen: u64) {
        for (key, state) in &mut self.outcome_states {
            if key.session_id() == session_id
                && state.check_state == QuestionCheckFirstState::Checking
                && state.min_thread_gen.is_none()
            {
                state.min_thread_gen = Some(thread_gen);
            }
        }
    }

    pub(crate) fn finish_outcome_check_error(
        &mut self,
        key: &QuestionDockKey,
        generation: u64,
        message: String,
    ) -> bool {
        if self.outcome_check_generations.get(key).copied() != Some(generation) {
            return false;
        }
        let Some(state) = self.outcome_states.get_mut(key) else {
            return false;
        };
        state.unknown_outcome = true;
        state.check_state = QuestionCheckFirstState::Error;
        state.notice = Some(message);
        state.min_thread_gen = None;
        true
    }

    pub(crate) fn finish_outcome_check_open(
        &mut self,
        key: &QuestionDockKey,
        generation: u64,
    ) -> bool {
        if self.outcome_check_generations.get(key).copied() != Some(generation) {
            return false;
        }
        let Some(state) = self.outcome_states.get_mut(key) else {
            return false;
        };
        state.unknown_outcome = false;
        state.check_state = QuestionCheckFirstState::Idle;
        state.notice = Some(QUESTION_STILL_OPEN_NOTICE_KO.to_string());
        state.min_thread_gen = None;
        true
    }

    pub(crate) fn finish_outcome_check_settled(
        &mut self,
        key: &QuestionDockKey,
        generation: u64,
    ) -> bool {
        if self.outcome_check_generations.get(key).copied() != Some(generation) {
            return false;
        }
        self.outcome_states.remove(key);
        self.next_outcome_generation(key);
        true
    }

    pub(crate) fn clear_outcome(&mut self, key: &QuestionDockKey) {
        self.outcome_states.remove(key);
        self.next_outcome_generation(key);
    }

    fn clear_open_outcome_notice(&mut self, key: &QuestionDockKey) {
        if self
            .outcome_states
            .get(key)
            .is_some_and(|o| !o.unknown_outcome)
        {
            self.clear_outcome(key);
        }
    }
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

    pub(crate) fn is_respond_settled(&self, session_id: &str, request_id: &str) -> bool {
        self.settled_respond_keys
            .contains(&(session_id.to_string(), request_id.to_string()))
    }

    pub(crate) fn record_respond_settled(&mut self, session_id: &str, request_id: &str) {
        self.settled_respond_keys
            .insert((session_id.to_string(), request_id.to_string()));
        self.clear_submitting_for_key(&QuestionDockKey::Respond {
            session_id: session_id.to_string(),
            request_id: request_id.to_string(),
        });
    }

    pub(crate) fn is_submitting(&self) -> bool {
        self.active_payload.as_ref().is_some_and(|p| {
            self.submitting_dock_key.as_ref() == Some(&p.key)
                || self
                    .in_flight_a2ui_dock
                    .values()
                    .any(|pending| pending.payload.key == p.key)
        })
    }

    pub(crate) fn set_submitting_for_active(&mut self, submitting: bool) {
        if submitting {
            self.submitting_dock_key = self.active_payload.as_ref().map(|p| p.key.clone());
        } else if let Some(active_key) = self.active_payload.as_ref().map(|p| p.key.clone()) {
            self.clear_submitting_for_key(&active_key);
        }
    }

    pub(crate) fn clear_submitting_for_key(&mut self, key: &QuestionDockKey) {
        if self.submitting_dock_key.as_ref() == Some(key) {
            self.submitting_dock_key = None;
        }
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

    pub(crate) fn mark_closed_for_session(&mut self, session_id: &str) -> Option<String> {
        let payload = self.active_payload.take();
        if let Some(meta) = &self.respond_meta
            && meta.session_id == session_id
        {
            self.settled_respond_keys
                .insert((meta.session_id.clone(), meta.request_id.clone()));
            self.clear_outcome(&QuestionDockKey::Respond {
                session_id: meta.session_id.clone(),
                request_id: meta.request_id.clone(),
            });
        } else if let Some(QuestionDockPayload {
            key:
                QuestionDockKey::Respond {
                    session_id: psid,
                    request_id,
                },
            ..
        }) = &payload
            && psid == session_id
        {
            self.settled_respond_keys
                .insert((psid.clone(), request_id.clone()));
            self.clear_outcome(&QuestionDockKey::Respond {
                session_id: psid.clone(),
                request_id: request_id.clone(),
            });
        } else if let Some(QuestionDockPayload {
            key:
                QuestionDockKey::A2UiExpress {
                    session_id: psid,
                    message_id,
                    block_id,
                },
            ..
        }) = &payload
            && psid == session_id
        {
            self.submitted_a2ui_keys
                .insert((message_id.clone(), block_id.clone()));
            let key = QuestionDockKey::A2UiExpress {
                session_id: psid.clone(),
                message_id: message_id.clone(),
                block_id: block_id.clone(),
            };
            self.clear_a2ui_retry_id(psid, message_id, block_id);
            self.clear_outcome(&key);
        }
        self.respond_payload = None;
        self.respond_meta = None;
        self.pending_a2ui_submit = None;
        self.submitting_dock_key = None;
        self.closed_notice_session_id = Some(session_id.to_string());
        self.saved_composer_drafts.remove(session_id)
    }

    pub(crate) fn finish_respond(
        &mut self,
        session_id: &str,
        request_id: &str,
        ok: bool,
        closed_reason: Option<QuestionDockClosedReason>,
        error_message: Option<String>,
    ) -> Option<String> {
        self.finish_respond_with_uncertainty(
            session_id,
            request_id,
            ok,
            closed_reason,
            false,
            error_message,
        )
    }

    pub(crate) fn finish_respond_with_uncertainty(
        &mut self,
        session_id: &str,
        request_id: &str,
        ok: bool,
        closed_reason: Option<QuestionDockClosedReason>,
        uncertain: bool,
        error_message: Option<String>,
    ) -> Option<String> {
        let req_key = QuestionDockKey::Respond {
            session_id: session_id.to_string(),
            request_id: request_id.to_string(),
        };
        let matches_active = matches!(
            &self.active_payload,
            Some(QuestionDockPayload {
                key: QuestionDockKey::Respond {
                    session_id: s,
                    request_id: r,
                },
                ..
            }) if s == session_id && r == request_id
        );
        if ok {
            self.settled_respond_keys
                .insert((session_id.to_string(), request_id.to_string()));
            self.clear_outcome(&req_key);
            self.clear_submitting_for_key(&req_key);
            if matches_active {
                self.respond_payload = None;
                self.respond_meta = None;
                self.active_payload = None;
                self.closed_notice_session_id = None;
                return self.saved_composer_drafts.remove(session_id);
            }
            return None;
        }
        if closed_reason.is_some() {
            self.settled_respond_keys
                .insert((session_id.to_string(), request_id.to_string()));
            self.clear_outcome(&req_key);
            self.clear_submitting_for_key(&req_key);
            if matches_active {
                return self.mark_closed_for_session(session_id);
            }
            return None;
        }
        self.clear_submitting_for_key(&req_key);
        if uncertain {
            if matches_active {
                self.draft_mut(&req_key).inline_error = None;
            }
            self.mark_outcome_uncertain(req_key, None);
        } else if matches_active && let Some(msg) = error_message {
            self.clear_open_outcome_notice(&req_key);
            self.draft_mut(&req_key).inline_error = Some(msg);
        }
        None
    }

    pub(crate) fn mark_respond_error(
        &mut self,
        session_id: &str,
        message: String,
        reason: Option<QuestionDockClosedReason>,
    ) -> Option<String> {
        self.set_submitting_for_active(false);
        if reason.is_some() {
            return self.mark_closed_for_session(session_id);
        }
        if let Some(key) = self.active_payload.as_ref().map(|p| p.key.clone()) {
            self.draft_mut(&key).inline_error = Some(message);
        }
        None
    }

    pub(crate) fn begin_a2ui_submit(
        &mut self,
        session_id: &str,
        message_id: &str,
        block_id: &str,
        sent_text: String,
        payload: QuestionDockPayload,
    ) {
        self.submitting_dock_key = Some(payload.key.clone());
        self.draft_mut(&payload.key).inline_error = None;
        self.pending_a2ui_submit = Some(PendingA2UiDockSubmit {
            session_id: session_id.to_string(),
            message_id: message_id.to_string(),
            block_id: block_id.to_string(),
            sent_text,
            payload,
        });
    }

    pub(crate) fn finish_a2ui_submit(
        &mut self,
        sent_text: &str,
        failed: bool,
        error_message: Option<String>,
    ) -> (bool, Option<String>) {
        self.finish_a2ui_submit_with_uncertainty(sent_text, failed, false, error_message)
    }

    pub(crate) fn finish_a2ui_submit_with_uncertainty(
        &mut self,
        sent_text: &str,
        failed: bool,
        uncertain: bool,
        error_message: Option<String>,
    ) -> (bool, Option<String>) {
        let matches = self
            .pending_a2ui_submit
            .as_ref()
            .is_some_and(|p| p.sent_text == sent_text);
        if !matches {
            return (false, None);
        }
        let pending = self.pending_a2ui_submit.take().expect("pending");
        self.clear_submitting_for_key(&pending.payload.key);
        if failed {
            self.submitted_a2ui_keys
                .remove(&(pending.message_id, pending.block_id));
            let key = pending.payload.key.clone();
            self.active_payload = Some(pending.payload);
            if uncertain {
                self.draft_mut(&key).inline_error = None;
                self.mark_outcome_uncertain(key, Some(pending.sent_text));
            } else {
                self.clear_open_outcome_notice(&key);
                self.draft_mut(&key).inline_error =
                    Some(error_message.unwrap_or_else(|| {
                        "답을 보내지 못했어요. 다시 시도해 주세요.".to_string()
                    }));
            }
            (true, None)
        } else {
            self.clear_a2ui_retry_id(&pending.session_id, &pending.message_id, &pending.block_id);
            self.clear_outcome(&pending.payload.key);
            self.submitted_a2ui_keys
                .insert((pending.message_id.clone(), pending.block_id.clone()));
            if matches!(
                &self.active_payload,
                Some(QuestionDockPayload {
                    key: QuestionDockKey::A2UiExpress {
                        message_id: m,
                        block_id: b,
                        ..
                    },
                    ..
                }) if m == &pending.message_id && b == &pending.block_id
            ) {
                self.active_payload = None;
            }
            (true, self.saved_composer_drafts.remove(&pending.session_id))
        }
    }

    pub(crate) fn prepare_session_switch(
        &mut self,
        session_id: &str,
        current_composer_text: &str,
        lock: QuestionDockEditLock,
    ) -> Option<String> {
        if self.active_payload.is_none() {
            self.clear_for_session_switch();
            return None;
        }
        self.sync_free_text(current_composer_text, lock);
        let restored = self.saved_composer_drafts.remove(session_id);
        self.clear_for_session_switch();
        restored
    }

    pub(crate) fn clear_for_session_switch(&mut self) {
        self.active_payload = None;
        self.respond_payload = None;
        self.respond_meta = None;
        self.respond_handler = None;
        self.stop_handler = None;
        self.respond_gate_blocked = false;
        self.closed_notice_session_id = None;
        self.pending_a2ui_submit = None;
        self.submitting_dock_key = None;
        let reset_keys: Vec<QuestionDockKey> = self
            .outcome_states
            .iter()
            .filter(|(_, o)| o.check_state == QuestionCheckFirstState::Checking)
            .map(|(k, _)| k.clone())
            .collect();
        for key in reset_keys {
            let generation = self.next_outcome_generation(&key);
            if let Some(state) = self.outcome_states.get_mut(&key) {
                state.check_state = QuestionCheckFirstState::Idle;
                state.generation = generation;
                state.min_thread_gen = None;
            }
        }
    }

    pub(crate) fn sync_active_payload(
        &mut self,
        session_id: &str,
        next: Option<QuestionDockPayload>,
        current_composer_text: &str,
    ) -> Option<String> {
        let prev_key = self.active_payload.as_ref().map(|p| p.key.clone());
        let next_key = next.as_ref().map(|p| p.key.clone());
        if prev_key == next_key {
            self.active_payload = next;
            if self.active_payload.is_none() && !session_id.is_empty() {
                return self.saved_composer_drafts.remove(session_id);
            }
            return None;
        }
        if prev_key.is_none() && next.is_some() && !session_id.is_empty() {
            self.saved_composer_drafts
                .entry(session_id.to_string())
                .or_insert_with(|| current_composer_text.to_string());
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
        } else if prev_key
            .as_ref()
            .is_some_and(|k| k.session_id() == session_id)
        {
            self.saved_composer_drafts.remove(session_id)
        } else {
            None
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
        if self.is_outcome_uncertain(&payload.key) {
            return;
        }
        self.clear_open_outcome_notice(&payload.key);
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
        let uncertain = self.is_outcome_uncertain(&payload.key);
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        if !uncertain
            && let Some(prev_q) = payload.questions.get(draft.current_index)
            && prev_q.allow_free_text
        {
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
        if self.is_outcome_uncertain(&payload.key) {
            return;
        }
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        if let Some(prompt) = payload.questions.get(draft.current_index)
            && prompt.allow_free_text
            && draft.free_text(&prompt.id) != text
        {
            draft.set_free_text(&prompt.id, text.to_string(), lock);
            self.clear_open_outcome_notice(&payload.key);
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
        if self.is_outcome_uncertain(&payload.key) {
            return (QuestionDockAction::Blocked, None);
        }
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        if let Some(q) = payload.questions.get(draft.current_index)
            && q.allow_free_text
        {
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
                self.submitting_dock_key = Some(payload.key.clone());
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
        if self.is_outcome_uncertain(&payload.key) {
            return false;
        }
        let draft = self.draft_mut(&payload.key);
        draft.clamp_index(payload.questions.len());
        let Some(prompt) = payload.questions.get(draft.current_index) else {
            return false;
        };
        let collapsed = draft.collapsed;
        let handled = handle_numeric_shortcut(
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
        );
        if handled {
            self.clear_open_outcome_notice(&payload.key);
        }
        handled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_payload(session_id: &str, request_id: &str) -> QuestionDockPayload {
        QuestionDockPayload {
            key: QuestionDockKey::Respond {
                session_id: session_id.to_string(),
                request_id: request_id.to_string(),
            },
            source: crate::ui_components::nara::QuestionDockSource::Respond {
                inbox_id: "inb-1".to_string(),
                request_id: request_id.to_string(),
                item_id: "item-1".to_string(),
            },
            title: None,
            questions: vec![QuestionDockPrompt {
                id: "q1".to_string(),
                question: "무엇을 할까요?".to_string(),
                multi_select: false,
                allow_free_text: true,
                options: vec![QuestionDockOption {
                    id: "a".to_string(),
                    label: "A".to_string(),
                    description: None,
                    recommended: false,
                }],
            }],
            turn_active: false,
        }
    }

    #[test]
    fn saved_composer_drafts_are_isolated_per_session() {
        let mut ctrl = QuestionDockController::default();
        let p_a = sample_payload("sess-a", "req-a");
        assert_eq!(
            ctrl.sync_active_payload("sess-a", Some(p_a.clone()), "draft A"),
            Some(String::new())
        );
        ctrl.clear_for_session_switch();
        assert_eq!(ctrl.sync_active_payload("sess-b", None, "draft B"), None);
        assert_eq!(
            ctrl.sync_active_payload("sess-a", Some(p_a), "draft A"),
            Some(String::new())
        );
        assert_eq!(
            ctrl.finish_respond("sess-a", "req-a", true, None, None),
            Some("draft A".to_string())
        );
        assert!(ctrl.is_respond_settled("sess-a", "req-a"));
    }

    #[test]
    fn respond_409_marks_settled_while_retryable_keeps_draft() {
        let mut ctrl = QuestionDockController::default();
        let p = sample_payload("sess-1", "req-1");
        let key = p.key.clone();
        let _ = ctrl.sync_active_payload("sess-1", Some(p), "hello");
        ctrl.toggle_option_for_current("a", QuestionDockEditLock::Open);

        assert_eq!(
            ctrl.finish_respond(
                "sess-1",
                "req-1",
                false,
                None,
                Some("일시 오류".to_string())
            ),
            None
        );
        assert!(ctrl.active_payload.is_some());
        assert_eq!(
            ctrl.draft_for(&key).inline_error.as_deref(),
            Some("일시 오류")
        );
        assert_eq!(ctrl.draft_for(&key).selected_ids("q1"), &["a"]);

        assert_eq!(
            ctrl.finish_respond(
                "sess-1",
                "req-1",
                false,
                Some(QuestionDockClosedReason::TurnNotActive),
                Some("closed".to_string()),
            ),
            Some("hello".to_string())
        );
        assert!(ctrl.active_payload.is_none());
        assert!(ctrl.is_respond_settled("sess-1", "req-1"));
        assert!(ctrl.should_show_closed_notice(Some("sess-1")));
    }

    #[test]
    fn session_switch_restores_normal_draft_after_question_settles_away() {
        let mut ctrl = QuestionDockController::default();
        let p_a = sample_payload("sess-a", "req-a");
        let key_a = p_a.key.clone();
        assert_eq!(
            ctrl.sync_active_payload("sess-a", Some(p_a), "original draft A"),
            Some(String::new())
        );
        let restored_for_select_chat = ctrl.prepare_session_switch(
            "sess-a",
            "question free text A",
            QuestionDockEditLock::Open,
        );
        assert_eq!(
            restored_for_select_chat.as_deref(),
            Some("original draft A")
        );
        assert_eq!(
            ctrl.draft_for(&key_a).free_text("q1"),
            "question free text A"
        );
        assert_eq!(ctrl.sync_active_payload("sess-b", None, "draft B"), None);
        ctrl.record_respond_settled("sess-a", "req-a");
        assert_eq!(
            ctrl.sync_active_payload("sess-a", None, "original draft A"),
            None
        );

        ctrl.saved_composer_drafts
            .insert("sess-a".to_string(), "leftover draft A".to_string());
        assert_eq!(
            ctrl.sync_active_payload("sess-a", None, "stale text"),
            Some("leftover draft A".to_string())
        );
    }

    #[test]
    fn submitting_request_a_does_not_lock_replacement_request_b() {
        let mut ctrl = QuestionDockController::default();
        let p_a = sample_payload("sess-1", "req-a");
        let p_b = sample_payload("sess-1", "req-b");
        let _ = ctrl.sync_active_payload("sess-1", Some(p_a), "draft");
        ctrl.toggle_option_for_current("a", QuestionDockEditLock::Open);
        let (action, _) = ctrl.advance_or_submit("", QuestionDockEditLock::Open);
        assert!(matches!(action, QuestionDockAction::Submit(_)));
        assert!(ctrl.is_submitting());

        let _ = ctrl.sync_active_payload("sess-1", Some(p_b), "");
        assert!(!ctrl.is_submitting());

        ctrl.toggle_option_for_current("a", QuestionDockEditLock::Open);
        let (action_b, _) = ctrl.advance_or_submit("", QuestionDockEditLock::Open);
        assert!(matches!(action_b, QuestionDockAction::Submit(_)));
        assert!(ctrl.is_submitting());

        let _ = ctrl.finish_respond("sess-1", "req-a", true, None, None);
        assert!(ctrl.is_submitting());
        let _ = ctrl.finish_respond("sess-1", "req-b", true, None, None);
        assert!(!ctrl.is_submitting());
    }

    #[test]
    fn closing_a2ui_express_dock_records_submitted_key() {
        let mut ctrl = QuestionDockController::default();
        let payload = QuestionDockPayload {
            key: QuestionDockKey::A2UiExpress {
                session_id: "sess-1".to_string(),
                message_id: "msg-1".to_string(),
                block_id: "msg-1:a2ui:0".to_string(),
            },
            source: crate::ui_components::nara::QuestionDockSource::A2UiExpress {
                message_id: "msg-1".to_string(),
                block_id: "msg-1:a2ui:0".to_string(),
                title: None,
            },
            title: None,
            questions: vec![QuestionDockPrompt {
                id: "q1".to_string(),
                question: "어느 쪽일까요?".to_string(),
                multi_select: false,
                allow_free_text: true,
                options: vec![QuestionDockOption {
                    id: "a".to_string(),
                    label: "A".to_string(),
                    description: None,
                    recommended: false,
                }],
            }],
            turn_active: true,
        };
        assert_eq!(
            ctrl.sync_active_payload("sess-1", Some(payload), "draft A"),
            Some(String::new())
        );
        assert_eq!(
            ctrl.mark_closed_for_session("sess-1"),
            Some("draft A".to_string())
        );
        assert!(
            ctrl.submitted_a2ui_keys
                .contains(&("msg-1".to_string(), "msg-1:a2ui:0".to_string()))
        );
    }
}
