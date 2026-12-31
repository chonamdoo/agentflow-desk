use super::*;
use desk_protocol::personal_assist::{EXAMPLE_CHARS, EXAMPLE_LIMIT, PersonalStyle, valid_example};
use desk_ui_kit::lang_format;

#[path = "settings_personal_draft.rs"]
mod settings_personal_draft;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) entered: bool,
    pub(super) input: ComposerBuffer,
    draft: settings_personal_draft::Drafting,
    style: Option<PersonalStyle>,
    owner: Option<PersonalStyle>,
    generation: Arc<()>,
    busy: bool,
    reload: bool,
    pending_reload: bool,
    submitted: Option<String>,
    task: Option<tokio::task::AbortHandle>,
    failed: bool,
    confirming_revoke: bool,
    connected: Option<(desk_protocol::SessionGate, u64)>,
    capability_blocked: bool,
    capability_generation: Arc<()>,
    capability_task: Option<tokio::task::AbortHandle>,
}

enum Action {
    Load,
    Save,
    Revoke,
}

struct Settled {
    kept: bool,
    reload: bool,
}

impl Editor {
    fn available(&self, tab: SettingsTab, caps: Option<&Capabilities>) -> bool {
        self.entered
            && tab == SettingsTab::General
            && !self.capability_blocked
            && desk_protocol::is_capability_available(caps, CapabilityId::PersonalAssistReplyStyle)
    }

    pub(super) fn is_capability_blocked(&self) -> bool {
        self.capability_blocked
    }

    pub(super) fn mask_blocked_capability(&self, mut caps: Capabilities) -> Capabilities {
        if self.capability_blocked {
            caps.items
                .remove(CapabilityId::PersonalAssistReplyStyle.id());
        }
        caps
    }

    pub(super) fn clear_capability_block(&mut self) {
        if let Some(task) = self.capability_task.take() {
            task.abort();
        }
        self.capability_generation = Arc::new(());
        self.capability_blocked = false;
    }

    fn invalidate_capability(&mut self) {
        if let Some(task) = self.capability_task.take() {
            task.abort();
        }
        self.capability_generation = Arc::new(());
        self.capability_blocked = true;
        self.reset();
    }

    fn begin_capability_refetch(&mut self) -> Arc<()> {
        if let Some(task) = self.capability_task.take() {
            task.abort();
        }
        self.capability_generation = Arc::new(());
        self.capability_blocked = true;
        self.capability_generation.clone()
    }

    fn finish_capability_refetch(
        &mut self,
        probe: &Arc<()>,
        gate_ok: bool,
        caps: Option<&Capabilities>,
    ) -> bool {
        if !Arc::ptr_eq(&self.capability_generation, probe) {
            return false;
        }
        self.capability_task = None;
        if !gate_ok {
            self.capability_blocked = true;
            return false;
        }
        let available =
            desk_protocol::is_capability_available(caps, CapabilityId::PersonalAssistReplyStyle);
        self.capability_blocked = !available;
        true
    }

    fn has_live_state(&self) -> bool {
        self.connected.is_some()
            || self.style.is_some()
            || self.owner.is_some()
            || self.busy
            || self.pending_reload
            || self.failed
            || self.confirming_revoke
            || !self.input.text().is_empty()
            || self.draft.has_live_state()
    }

    pub(super) fn editable(&self) -> bool {
        !self.confirming_revoke
            && self
                .style
                .as_ref()
                .is_some_and(|s| s.count() < EXAMPLE_LIMIT)
    }

    fn can_apply(&self) -> bool {
        !self.busy && !self.pending_reload && !self.failed && self.style.is_some()
    }

    pub(super) fn draft_buffer(&self, field: SettingsTextField) -> &ComposerBuffer {
        if field == SettingsTextField::PersonalDraftBody {
            &self.draft.body
        } else {
            &self.draft.request
        }
    }

    pub(super) fn draft_buffer_mut(
        &mut self,
        field: SettingsTextField,
    ) -> Option<&mut ComposerBuffer> {
        self.style.as_ref()?;
        if field == SettingsTextField::PersonalDraftBody {
            self.draft.body_editable().then_some(&mut self.draft.body)
        } else {
            self.draft
                .request_editable()
                .then_some(&mut self.draft.request)
        }
    }

    pub(super) fn draft_edited(&mut self) {
        self.draft.edited();
    }

    fn reset(&mut self) {
        self.draft.stop();
        if let Some(task) = self.task.take() {
            task.abort();
        }
        let entered = self.entered;
        let capability_blocked = self.capability_blocked;
        let capability_generation = self.capability_generation.clone();
        let capability_task = self.capability_task.take();
        *self = Self {
            entered,
            capability_blocked,
            capability_generation,
            capability_task,
            ..Default::default()
        };
    }

    fn matches_gate(&self, gate: &desk_protocol::SessionGate) -> bool {
        self.connected.as_ref().is_some_and(|(saved, cycle)| {
            !gate.is_revoked() && saved.same_connection(gate) && *cycle == gate.connection_cycle()
        })
    }

    fn begin(&mut self) -> Arc<()> {
        self.generation = Arc::new(());
        self.busy = true;
        self.pending_reload = false;
        self.confirming_revoke = false;
        self.failed = false;
        self.submitted = None;
        self.generation.clone()
    }

    fn request_reload(&mut self) {
        self.examples_changed();
        if !self.busy {
            self.pending_reload = true;
        }
    }

    fn needs_reset(&self, gate: &desk_protocol::SessionGate, mutation: bool) -> bool {
        (mutation || self.connected.is_some()) && !self.matches_gate(gate)
    }

    fn examples_changed(&mut self) {
        self.draft.examples_changed();
        self.reload = self.busy;
    }

    fn examples_replaced(&self, next: Option<&PersonalStyle>) -> bool {
        self.owner
            .as_ref()
            .zip(next)
            .is_some_and(|(known, style)| !known.same_examples(style))
    }

    fn complete(
        &mut self,
        generation: &Arc<()>,
        result: Option<PersonalStyle>,
        mutation: bool,
    ) -> bool {
        if !Arc::ptr_eq(&self.generation, generation) || !self.busy {
            return true;
        }
        let connected = self.connected.take();
        let reload = self.reload;
        let replaced = self.examples_replaced(result.as_ref());
        let mut draft = std::mem::take(&mut self.draft);
        let mut owner = self.owner.take();
        if mutation || replaced {
            draft.examples_changed();
        } else if result.is_none() {
            draft.authority_uncertain();
        }
        let mut input = std::mem::take(&mut self.input);
        let submitted = self.submitted.take();
        let mut kept = true;
        if let Some(style) = &result {
            kept = owner.as_ref().is_some_and(|known| known.same_owner(style));
            if !kept {
                draft.reopen(false);
            }
            if !kept || submitted.as_deref() == Some(input.text()) {
                input = ComposerBuffer::default();
            }
            owner = Some(style.clone());
        }
        self.reset();
        self.failed = result.is_none() && (mutation || draft.opened || !input.text().is_empty());
        self.input = input;
        self.draft = draft;
        self.owner = owner;
        self.connected = connected;
        self.style = result;
        if !reload && self.can_apply() {
            self.draft.release_held();
        }
        kept
    }

    fn settle(
        &mut self,
        generation: &Arc<()>,
        active: Option<&desk_protocol::SessionGate>,
        available: bool,
        result: Result<PersonalStyle, desk_protocol::DeskError>,
        mutation: bool,
    ) -> Option<Settled> {
        if !self.busy
            || !Arc::ptr_eq(&self.generation, generation)
            || !active.is_some_and(|gate| self.matches_gate(gate))
        {
            return None;
        }
        if !available || matches!(result, Err(desk_protocol::DeskError::SessionRevoked)) {
            let connected = self.connected.take();
            self.reset();
            self.connected = connected;
            return Some(Settled {
                kept: false,
                reload: false,
            });
        }
        let reload = self.reload && result.is_ok();
        let kept = self.complete(generation, result.ok(), mutation);
        Some(Settled { kept, reload })
    }
}

impl SettingsPane {
    pub(super) fn personal_available(&self) -> bool {
        self.personal
            .available(self.active_tab, self.capabilities.as_ref())
    }

    pub(super) fn reset_personal_style(&mut self) {
        self.blur_personal_fields();
        self.personal.reset();
    }

    fn discard_personal_for_capability_change(&mut self) {
        self.blur_personal_fields();
        self.personal.invalidate_capability();
        if let Some(caps) = self.capabilities.as_mut() {
            caps.items
                .remove(CapabilityId::PersonalAssistReplyStyle.id());
        }
    }

    fn blur_personal_fields(&mut self) {
        if matches!(
            self.active_field,
            Some(
                SettingsTextField::PersonalExample
                    | SettingsTextField::PersonalDraftRequest
                    | SettingsTextField::PersonalDraftBody
            )
        ) {
            self.active_field = None;
        }
    }

    pub fn personal_access_changed(&mut self, revoked: bool, cx: &mut Context<Self>) {
        if revoked {
            self.reset_personal_style();
            cx.notify();
            return;
        }
        if !self.personal_available() {
            return;
        }
        self.personal.request_reload();
        cx.notify();
    }

    pub fn personal_capability_changed(&mut self, cx: &mut Context<Self>) {
        self.discard_personal_for_capability_change();
        cx.notify();
        self.refetch_personal_capability(cx);
    }

    pub fn personal_connection_lost(&mut self, cx: &mut Context<Self>) {
        self.mark_server_connection_lost();
        self.discard_personal_for_capability_change();
        cx.notify();
    }

    fn refetch_personal_capability(&mut self, cx: &mut Context<Self>) {
        let Some((client, runtime)) = self
            .backend_client_and_runtime()
            .filter(|(c, _)| !c.is_session_revoked())
        else {
            return;
        };
        let gate = client.gate().clone();
        let cycle = gate.connection_cycle();
        let realtime_slot = self.realtime_slot.clone();
        let fetch_epoch = realtime_slot
            .as_ref()
            .and_then(|slot| slot.lock().ok())
            .and_then(|guard| {
                guard
                    .as_ref()
                    .filter(|handle| handle.same_connection(&gate))
                    .map(desk_protocol::RealtimeHandle::begin_snapshot_fetch)
            });
        let probe = self.personal.begin_capability_refetch();
        let (tx, rx) = async_channel::bounded(1);
        let worker = client;
        let task = runtime.spawn(async move {
            if cycle != worker.gate().connection_cycle() || worker.is_session_revoked() {
                let _ = tx.send(None).await;
                return;
            }
            let result = worker.get_snapshot().await.ok();
            if cycle != worker.gate().connection_cycle() || worker.is_session_revoked() {
                let _ = tx.send(None).await;
                return;
            }
            let capabilities = if let Some(snap) = result {
                let caps = snap.capabilities.clone();
                if let Some(slot) = realtime_slot.as_ref()
                    && let Ok(guard) = slot.lock()
                    && let Some(handle) = guard.as_ref()
                    && handle.same_connection(worker.gate())
                {
                    match fetch_epoch {
                        Some(epoch) => {
                            let _ = handle.replace_snapshot_for_epoch(epoch, snap);
                        }
                        None => {
                            let _ = handle.replace_snapshot(snap);
                        }
                    }
                }
                caps
            } else {
                None
            };
            let _ = tx.send(capabilities).await;
        });
        self.personal.capability_task = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let Ok(refetched) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let active = view
                    .backend_client_and_runtime()
                    .filter(|(c, _)| !c.is_session_revoked())
                    .map(|(c, _)| c.gate().clone());
                let gate_ok = active.as_ref().is_some_and(|current| {
                    !current.is_revoked()
                        && current.same_connection(&gate)
                        && current.connection_cycle() == cycle
                });
                if !view
                    .personal
                    .finish_capability_refetch(&probe, gate_ok, refetched.as_ref())
                {
                    return;
                }
                view.apply_refetched_personal_capability(refetched, cx);
            });
        })
        .detach();
    }

    fn apply_refetched_personal_capability(
        &mut self,
        refetched: Option<Capabilities>,
        cx: &mut Context<Self>,
    ) {
        if let Some(caps) = refetched {
            let id = CapabilityId::PersonalAssistReplyStyle.id();
            if let Some(existing) = self.capabilities.as_mut() {
                if caps.schema == desk_protocol::CAPABILITIES_SCHEMA {
                    match caps.items.get(id).cloned() {
                        Some(state) => {
                            existing.items.insert(id.to_string(), state);
                        }
                        None => {
                            existing.items.remove(id);
                        }
                    }
                } else {
                    existing.items.remove(id);
                }
            } else {
                self.capabilities = Some(caps);
            }
        } else if let Some(existing) = self.capabilities.as_mut() {
            existing
                .items
                .remove(CapabilityId::PersonalAssistReplyStyle.id());
        }
        if !self.personal_available() {
            self.reset_personal_style();
        }
        cx.notify();
    }

    #[cfg(feature = "test-support")]
    pub fn personal_capability_blocked(&self) -> bool {
        self.personal.is_capability_blocked()
    }

    #[cfg(feature = "test-support")]
    pub fn personal_capability_refetch_pending(&self) -> bool {
        self.personal.capability_task.is_some()
    }

    #[cfg(feature = "test-support")]
    pub fn personal_style_task_pending(&self) -> bool {
        self.personal.busy
    }

    #[cfg(feature = "test-support")]
    pub fn personal_has_live_state(&self) -> bool {
        self.personal.has_live_state()
    }

    #[cfg(feature = "test-support")]
    pub fn personal_seed_open_state_for_test(&mut self, input: &str, request: &str, body: &str) {
        self.personal.input = ComposerBuffer::default();
        self.personal.input.replace_text_in_range(None, input);
        self.personal.confirming_revoke = true;
        self.personal.draft.seed_open_for_test(request, body);
        self.active_field = Some(SettingsTextField::PersonalDraftBody);
    }

    fn refresh_personal_style(&mut self, cx: &mut Context<Self>) {
        self.reset_personal_style();
        if self.personal_available() {
            self.run_personal_action(Action::Load, cx);
        }
    }

    pub(super) fn reconcile_personal_connection(&mut self, cx: &mut Context<Self>) {
        if !self.personal_available() {
            return;
        }
        let current = self
            .backend_client_and_runtime()
            .filter(|(client, _)| !client.is_session_revoked());
        let changed = match &current {
            Some((client, _)) => !self.personal.matches_gate(client.gate()),
            None => self.personal.has_live_state(),
        };
        if changed {
            self.refresh_personal_style(cx);
        } else if self.personal.pending_reload {
            self.run_personal_action(Action::Load, cx);
        }
    }

    fn run_personal_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let mutation = !matches!(action, Action::Load);
        if !self.personal_available()
            || self.personal.busy
            || (mutation && self.personal.pending_reload)
        {
            return;
        }
        let Some((client, runtime)) = self
            .backend_client_and_runtime()
            .filter(|(c, _)| !c.is_session_revoked())
        else {
            self.reset_personal_style();
            cx.notify();
            return;
        };
        let style = self.personal.style.clone();
        let cycle = client.gate().connection_cycle();
        if self.personal.needs_reset(client.gate(), mutation) {
            self.refresh_personal_style(cx);
            return;
        }
        self.personal.connected = Some((client.gate().clone(), cycle));
        let text = match action {
            Action::Load => None,
            Action::Save
                if self.personal.editable() && valid_example(self.personal.input.text()) =>
            {
                Some(self.personal.input.text().to_owned())
            }
            Action::Revoke
                if self.personal.confirming_revoke
                    && style.as_ref().is_some_and(|s| s.count() > 0) =>
            {
                None
            }
            _ => return,
        };
        let generation = self.personal.begin();
        if mutation {
            self.personal.draft.examples_changed();
            self.personal.submitted = text.clone();
        }
        self.blur_locked_personal_field();
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        let worker = client;
        let task = runtime.spawn(async move {
            if cycle != worker.gate().connection_cycle() || worker.is_session_revoked() {
                let _ = tx.send(Err(desk_protocol::DeskError::SessionRevoked)).await;
                return;
            }
            let result = match (action, style, text) {
                (Action::Load, _, _) => worker.personal_style().await,
                (Action::Save, Some(style), Some(text)) => {
                    worker.save_personal_example(&style, &text).await
                }
                (Action::Revoke, Some(style), _) => worker.revoke_personal_style(&style).await,
                _ => return,
            };
            let _ = tx.send(result).await;
        });
        self.personal.task = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    let active = view
                        .backend_client_and_runtime()
                        .map(|(active, _)| active.gate().clone());
                    let available = view.personal_available();
                    if let Some(settled) = view.personal.settle(
                        &generation,
                        active.as_ref(),
                        available,
                        result,
                        mutation,
                    ) {
                        if !settled.kept {
                            view.blur_personal_fields();
                        }
                        view.blur_locked_personal_field();
                        if settled.reload {
                            view.run_personal_action(Action::Load, cx);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn render_personal_style(
        &self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let lang = self.display_lang;
        if !self.personal_available()
            || !self
                .backend_client_and_runtime()
                .is_some_and(|(c, _)| !c.is_session_revoked())
        {
            return None;
        }
        if self.personal.failed {
            return Some(
                Self::render_section_card(
                    palette,
                    lang.text("개인 말투 예문", "Personal style examples"),
                    Some(lang.text(
                        "처리 결과를 확인하지 못했어요. 저장 상태를 다시 확인하세요.",
                        "Couldn't confirm the result. Check the saved state again.",
                    )),
                )
                .child(Self::render_action_button(
                    "personal-reload",
                    lang.text("다시 확인", "Check again"),
                    false,
                    palette,
                    |this, _, cx| this.run_personal_action(Action::Load, cx),
                    cx,
                )),
            );
        }
        let count = self.personal.style.as_ref()?.count();
        let mut card = Self::render_section_card(
            palette,
            lang.text("개인 말투 예문", "Personal style examples"),
            Some(
                lang.text("저장한 예문은 이 계정에 연결된 모든 기기에 적용돼요. 철회하면 예문을 모두 삭제해요.", "Saved examples apply to every device linked to this account. Withdrawing deletes all of them."),
            ),
        );
        if self.personal.busy || self.personal.pending_reload {
            card = card.child(lang.text("처리 중…", "Working…"));
        }
        card = card.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang_format!(
                    lang,
                    "저장한 예문 {count} / {EXAMPLE_LIMIT}개",
                    "Saved examples {count} / {EXAMPLE_LIMIT}"
                )),
        );
        let mut row = render_wrap_row();
        if self.personal.confirming_revoke {
            let current = self.personal.generation.clone();
            let cancel = current.clone();
            row = row
                .child(Self::render_action_button(
                    "personal-revoke-cancel",
                    lang.text("취소", "Cancel"),
                    false,
                    palette,
                    move |this, _, cx| {
                        if Arc::ptr_eq(&cancel, &this.personal.generation)
                            && !this.personal.busy
                            && !this.personal.pending_reload
                        {
                            this.personal.confirming_revoke = false;
                            cx.notify();
                        }
                    },
                    cx,
                ))
                .child(Self::render_action_button(
                    "personal-revoke-confirm",
                    lang.text("모든 예문 삭제", "Delete all examples"),
                    true,
                    palette,
                    move |this, _, cx| {
                        if Arc::ptr_eq(&current, &this.personal.generation) {
                            this.run_personal_action(Action::Revoke, cx);
                        }
                    },
                    cx,
                ));
            return Some(
                card.child(lang.text("이 계정의 모든 기기에서 저장한 예문을 삭제할까요? 되돌릴 수 없어요.", "Delete the saved examples from every device on this account? You can't undo this."))
                    .child(row),
            );
        }
        if self.personal.editable() {
            card = card.child(self.render_input_box(
                SettingsInputSpec {
                    id: "personal-example",
                    field: SettingsTextField::PersonalExample,
                    placeholder: lang.text(
                        "내 말투로 작성한 예문을 입력하세요.",
                        "Enter an example written in your own style.",
                    ),
                    masked: false,
                },
                palette,
                is_focused,
                caret_visible,
                cx,
            ));
            let text = self.personal.input.text();
            let len = text.trim().chars().count();
            row = row.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang_format!(
                        lang,
                        "{len} / {EXAMPLE_CHARS}자",
                        "{len} / {EXAMPLE_CHARS} characters"
                    )),
            );
            if !self.personal.busy && !self.personal.pending_reload && valid_example(text) {
                let current = self.personal.generation.clone();
                row = row.child(Self::render_action_button(
                    "personal-save",
                    lang.text("예문 저장", "Save example"),
                    true,
                    palette,
                    move |this, _, cx| {
                        if Arc::ptr_eq(&current, &this.personal.generation) {
                            this.run_personal_action(Action::Save, cx);
                        }
                    },
                    cx,
                ));
            }
        }
        if !self.personal.busy && !self.personal.pending_reload && count > 0 {
            let current = self.personal.generation.clone();
            row = row.child(Self::render_action_button(
                "personal-revoke",
                lang.text("모든 예문 철회", "Withdraw all examples"),
                false,
                palette,
                move |this, _, cx| {
                    if Arc::ptr_eq(&current, &this.personal.generation)
                        && !this.personal.busy
                        && !this.personal.pending_reload
                    {
                        this.personal.confirming_revoke = true;
                        if this.active_field == Some(SettingsTextField::PersonalExample) {
                            this.active_field = None;
                        }
                        cx.notify();
                    }
                },
                cx,
            ));
        }
        Some(card.child(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_style_requires_enabled_capability_while_general_tab_is_active() {
        let mut editor = Editor::default();
        let mut caps = Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: Default::default(),
            ..Default::default()
        };
        let id = CapabilityId::PersonalAssistReplyStyle.id();
        let tab = SettingsTab::General;
        editor.entered = true;
        assert!(!editor.available(tab, None));
        assert!(!editor.available(tab, Some(&caps)));
        caps.items.insert(
            id.into(),
            CapabilityState::Unavailable {
                reason: desk_protocol::CapabilityUnavailableReason::Disabled,
            },
        );
        assert!(!editor.available(tab, Some(&caps)));
        caps.items.insert(id.into(), CapabilityState::Available);
        assert!(editor.available(tab, Some(&caps)));
        assert!(!editor.available(SettingsTab::Models, Some(&caps)));
        caps.schema += 1;
        assert!(!editor.available(tab, Some(&caps)));
        caps.schema = desk_protocol::CAPABILITIES_SCHEMA;
        editor.entered = false;
        assert!(!editor.available(tab, Some(&caps)));
    }

    #[test]
    fn saved_confirmation_does_not_cross_client_or_connection_cycles() {
        let gate = desk_protocol::SessionGate::open();
        let mut editor = Editor {
            connected: Some((gate.clone(), gate.connection_cycle())),
            confirming_revoke: true,
            ..Default::default()
        };
        assert!(editor.matches_gate(&gate));
        assert!(!editor.matches_gate(&desk_protocol::SessionGate::open()));
        gate.advance_connection_cycle();
        assert!(!editor.matches_gate(&gate));
        editor.reset();
        assert!(!editor.confirming_revoke);
        assert!(!editor.matches_gate(&gate));
    }

    pub(super) fn style_for(account: &str) -> PersonalStyle {
        style_with(account, 0)
    }

    pub(super) fn style_with(account: &str, count: usize) -> PersonalStyle {
        style_from(account, vec![json!({"accountId":account}); count])
    }

    fn style_ids(account: &str, ids: &[&str]) -> PersonalStyle {
        let examples = ids
            .iter()
            .map(|id| json!({"accountId":account,"exampleId":id}))
            .collect();
        style_from(account, examples)
    }

    fn style_from(account: &str, examples: Vec<serde_json::Value>) -> PersonalStyle {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let context = json!({"accountId":account,"deviceId":"d"}).to_string();
        let active = !examples.is_empty();
        let style =
            json!({"accountId":account,"styleActive":active,"examples":examples}).to_string();
        let server = std::thread::spawn(move || {
            for payload in [&context, &style, &context] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut byte = [0_u8];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                )
                .unwrap();
            }
        });
        let client =
            DeskClient::new(desk_protocol::DeskConfig::new(url, "test-personal-owner").unwrap())
                .unwrap();
        let style = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(client.personal_style())
            .unwrap();
        server.join().unwrap();
        style
    }

    #[test]
    fn a_refresh_detects_same_count_replacements_but_ignores_order() {
        let mut editor = Editor::default();
        let first = style_ids("a", &["e1", "e2"]);
        assert!(!editor.examples_replaced(Some(&first)));
        let load = editor.begin();
        editor.complete(&load, Some(first), false);
        assert!(!editor.examples_replaced(None));
        assert!(!editor.examples_replaced(Some(&style_ids("a", &["e2", "e1"]))));
        assert!(editor.examples_replaced(Some(&style_with("a", 2))));

        let next = style_ids("a", &["e1", "e3"]);
        assert!(editor.examples_replaced(Some(&next)));
        let load = editor.begin();
        assert!(editor.complete(&load, Some(next), false));
        assert!(!editor.examples_replaced(Some(&style_ids("a", &["e3", "e1"]))));
        assert!(editor.examples_replaced(Some(&style_ids("a", &["e1", "e2"]))));
    }

    #[test]
    fn uncertain_authority_hides_the_draft_until_the_same_owner_is_confirmed() {
        for (next, kept) in [("a", true), ("b", false)] {
            let field = SettingsTextField::PersonalDraftRequest;
            let mut editor = Editor::default();
            let load = editor.begin();
            editor.complete(&load, Some(style_for("a")), false);
            editor.draft.reopen(true);
            editor
                .draft_buffer_mut(field)
                .unwrap()
                .replace_text_in_range(None, "감사 인사");

            let load = editor.begin();
            editor.complete(&load, None, false);
            assert!(editor.style.is_none());
            assert!(editor.failed);
            assert!(editor.draft_buffer_mut(field).is_none());

            let load = editor.begin();
            editor.complete(&load, Some(style_for(next)), false);
            assert!(!editor.failed);
            assert_eq!(editor.draft.opened, kept);
            assert_eq!(
                editor.draft_buffer(field).text(),
                if kept { "감사 인사" } else { "" }
            );
        }
    }

    fn typed(account: &str, text: &str) -> Editor {
        let mut editor = Editor::default();
        let load = editor.begin();
        editor.complete(&load, Some(style_for(account)), false);
        editor.input.replace_text_in_range(None, text);
        editor
    }

    #[test]
    fn a_transient_failure_hides_the_sample_and_returns_it_only_to_the_same_owner() {
        for mutation in [false, true] {
            for (next, expected) in [("a", "작성 중"), ("b", "")] {
                let mut editor = typed("a", "작성 중");
                let run = editor.begin();
                if mutation {
                    editor.submitted = Some("작성 중".into());
                }
                assert!(editor.complete(&run, None, mutation));
                assert!(editor.failed);
                assert!(!editor.editable());
                assert_eq!(editor.input.text(), "작성 중");

                let retry = editor.begin();
                assert!(!editor.editable());
                let kept = editor.complete(&retry, Some(style_for(next)), false);
                assert_eq!(kept, next == "a");
                assert!(editor.editable());
                assert_eq!(editor.input.text(), expected);
            }
        }
    }

    #[test]
    fn typing_during_a_refresh_is_kept_for_the_same_owner_only() {
        for (next, expected) in [("a", "작성 중 계속"), ("b", "")] {
            let mut editor = typed("a", "작성 중");
            let load = editor.begin();
            assert!(editor.editable());
            editor.input.replace_text_in_range(None, " 계속");
            let kept = editor.complete(&load, Some(style_for(next)), false);
            assert_eq!(kept, next == "a");
            assert_eq!(editor.input.text(), expected);
        }
    }

    #[test]
    fn a_successful_save_clears_only_the_submitted_text() {
        for (added, expected) in [("", ""), (" 새 문장", "예문 새 문장")] {
            let mut editor = typed("a", "예문");
            let save = editor.begin();
            editor.submitted = Some("예문".into());
            editor.input.replace_text_in_range(None, added);
            assert!(editor.complete(&save, Some(style_for("a")), true));
            assert_eq!(editor.input.text(), expected);
            assert!(editor.submitted.is_none());
        }
    }

    #[test]
    fn an_old_save_reply_never_touches_the_next_owner() {
        let mut editor = typed("a", "이전 예문");
        let save = editor.begin();
        editor.submitted = Some("이전 예문".into());
        editor.reset();
        let load = editor.begin();
        editor.complete(&load, Some(style_for("b")), false);
        editor.input.replace_text_in_range(None, "이전 예문");
        for result in [Some(style_for("a")), None] {
            editor.complete(&save, result, true);
            assert!(!editor.failed);
            assert_eq!(editor.input.text(), "이전 예문");
            assert!(editor.owner.as_ref().unwrap().same_owner(&style_for("b")));
        }
    }

    #[test]
    fn a_resumed_or_swapped_connection_discards_the_editor_before_loading() {
        let gate = desk_protocol::SessionGate::open();
        let mut editor = Editor::default();
        assert!(!editor.needs_reset(&gate, false));
        assert!(editor.needs_reset(&gate, true));
        editor.connected = Some((gate.clone(), gate.connection_cycle()));
        assert!(!editor.needs_reset(&gate, false));
        assert!(!editor.needs_reset(&gate, true));
        assert!(editor.needs_reset(&desk_protocol::SessionGate::open(), false));
        gate.advance_connection_cycle();
        assert!(editor.needs_reset(&gate, false));
    }

    #[test]
    fn a_change_notice_during_work_requests_one_more_refresh() {
        let mut editor = typed("a", "작성 중");
        editor.examples_changed();
        assert!(!editor.reload);
        let load = editor.begin();
        editor.examples_changed();
        assert!(editor.reload);
        editor.complete(&load, Some(style_for("a")), false);
        assert!(!editor.reload);
        assert_eq!(editor.input.text(), "작성 중");
    }

    fn saving(gate: &desk_protocol::SessionGate) -> (Editor, Arc<()>) {
        let mut editor = typed("a", "작성 중");
        editor.connected = Some((gate.clone(), gate.connection_cycle()));
        let run = editor.begin();
        editor.submitted = Some("작성 중".into());
        editor.examples_changed();
        (editor, run)
    }

    fn assert_untouched(editor: &Editor, run: &Arc<()>, gate: &desk_protocol::SessionGate) {
        assert!(editor.busy);
        assert!(editor.reload);
        assert!(!editor.failed);
        assert!(Arc::ptr_eq(&editor.generation, run));
        assert_eq!(editor.submitted.as_deref(), Some("작성 중"));
        assert_eq!(editor.input.text(), "작성 중");
        assert!(editor.style.is_some());
        assert!(editor.owner.as_ref().unwrap().same_owner(&style_for("a")));
        assert!(editor.connected.as_ref().unwrap().0.same_connection(gate));
    }

    fn replies() -> [Result<PersonalStyle, desk_protocol::DeskError>; 3] {
        [
            Ok(style_for("b")),
            Err(desk_protocol::DeskError::Transport("test".into())),
            Err(desk_protocol::DeskError::SessionRevoked),
        ]
    }

    #[test]
    fn a_stale_reply_leaves_the_pending_refresh_to_the_active_run() {
        let gate = desk_protocol::SessionGate::open();
        for available in [true, false] {
            for reply in replies() {
                let (mut editor, active) = saving(&gate);
                let stale = Arc::new(());
                assert!(
                    editor
                        .settle(&stale, Some(&gate), available, reply, true)
                        .is_none()
                );
                assert_untouched(&editor, &active, &gate);

                let settled = editor
                    .settle(&active, Some(&gate), true, Ok(style_for("a")), true)
                    .unwrap();
                assert!(settled.kept);
                assert!(settled.reload);
            }
        }
    }

    #[test]
    fn a_reply_from_a_replaced_connection_changes_nothing() {
        for case in ["swapped", "missing", "resumed", "revoked"] {
            for reply in replies() {
                let gate = desk_protocol::SessionGate::open();
                let (mut editor, run) = saving(&gate);
                let active = match case {
                    "swapped" => Some(desk_protocol::SessionGate::open()),
                    "missing" => None,
                    "resumed" => {
                        gate.advance_connection_cycle();
                        Some(gate.clone())
                    }
                    _ => {
                        gate.revoke();
                        Some(gate.clone())
                    }
                };
                assert!(
                    editor
                        .settle(&run, active.as_ref(), true, reply, true)
                        .is_none(),
                    "{case}"
                );
                assert_untouched(&editor, &run, &gate);
            }
        }
    }

    #[test]
    fn a_pending_refresh_is_consumed_once_after_success() {
        let gate = desk_protocol::SessionGate::open();
        let (mut editor, run) = saving(&gate);
        let settled = editor
            .settle(&run, Some(&gate), true, Ok(style_for("a")), true)
            .unwrap();
        assert!(settled.reload);
        assert!(!editor.reload);
        assert!(!editor.busy);
        assert!(editor.matches_gate(&gate));
        assert!(
            editor
                .settle(&run, Some(&gate), true, Ok(style_for("a")), true)
                .is_none()
        );

        let load = editor.begin();
        let settled = editor
            .settle(&load, Some(&gate), true, Ok(style_for("a")), false)
            .unwrap();
        assert!(!settled.reload);
    }

    #[test]
    fn an_unsuccessful_current_reply_does_not_start_the_pending_refresh() {
        for (reply, failed) in [
            (desk_protocol::DeskError::Transport("test".into()), true),
            (desk_protocol::DeskError::SessionRevoked, false),
        ] {
            let gate = desk_protocol::SessionGate::open();
            let (mut editor, run) = saving(&gate);
            let settled = editor
                .settle(&run, Some(&gate), true, Err(reply), true)
                .unwrap();
            assert!(!settled.reload);
            assert!(!editor.busy);
            assert!(!editor.reload);
            assert_eq!(editor.failed, failed);
            assert!(editor.style.is_none());
            assert!(editor.matches_gate(&gate));
        }
    }

    #[test]
    fn one_time_apply_is_locked_until_the_style_is_confirmed() {
        let mut editor = Editor::default();
        assert!(!editor.can_apply());
        let load = editor.begin();
        editor.complete(&load, Some(style_for("a")), false);
        assert!(editor.can_apply());
        editor.draft.reopen(true);

        let load = editor.begin();
        assert!(!editor.can_apply());
        editor.complete(&load, None, false);
        assert!(editor.failed);
        assert!(!editor.can_apply());

        let load = editor.begin();
        editor.complete(&load, Some(style_for("a")), false);
        assert!(editor.can_apply());
    }

    #[test]
    fn pending_reload_locks_apply_until_reload_begins_and_completes() {
        let mut editor = Editor::default();
        let load = editor.begin();
        editor.complete(&load, Some(style_for("a")), false);
        assert!(editor.can_apply());
        assert!(!editor.pending_reload);

        editor.request_reload();
        assert!(editor.pending_reload);
        assert!(!editor.reload);
        assert!(!editor.can_apply());

        let reload = editor.begin();
        assert!(!editor.pending_reload);
        assert!(editor.busy);
        assert!(!editor.can_apply());

        editor.request_reload();
        assert!(!editor.pending_reload);
        assert!(editor.reload);

        editor.complete(&reload, Some(style_for("a")), false);
        assert!(!editor.pending_reload);
        assert!(!editor.reload);
        assert!(editor.can_apply());
    }

    #[test]
    fn reentry_and_disconnect_discard_old_results_and_input() {
        let mut editor = Editor::default();
        editor.input.replace_text_in_range(None, "작성 중");
        let first = editor.begin();
        editor.reset();
        assert!(editor.input.text().is_empty());
        let next = editor.begin();
        editor.complete(&first, None, true);
        assert!(editor.busy);
        assert!(!editor.failed);
        editor.reset();
        editor.complete(&next, None, true);
        assert!(!editor.busy);
        assert!(!editor.failed);
        assert!(!editor.editable());
    }

    fn available_caps() -> Capabilities {
        let mut caps = Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: Default::default(),
            ..Default::default()
        };
        caps.items.insert(
            CapabilityId::PersonalAssistReplyStyle.id().into(),
            CapabilityState::Available,
        );
        caps
    }

    #[test]
    fn capability_invalidation_discards_immediately_and_masks_stale_snapshots() {
        let gate = desk_protocol::SessionGate::open();
        let caps = available_caps();
        let (mut editor, in_flight) = saving(&gate);
        editor.entered = true;
        editor.confirming_revoke = true;
        assert!(editor.available(SettingsTab::General, Some(&caps)));

        editor.invalidate_capability();
        assert!(editor.is_capability_blocked());
        assert!(!editor.available(SettingsTab::General, Some(&caps)));
        assert!(!editor.has_live_state());
        assert!(editor.input.text().is_empty());
        assert!(editor.style.is_none());
        assert!(editor.owner.is_none());
        assert!(!editor.confirming_revoke);

        let masked = editor.mask_blocked_capability(caps.clone());
        assert!(!desk_protocol::is_capability_available(
            Some(&masked),
            CapabilityId::PersonalAssistReplyStyle
        ));

        assert!(
            editor
                .settle(&in_flight, Some(&gate), true, Ok(style_for("a")), true)
                .is_none()
        );
        assert!(!editor.has_live_state());
    }

    #[test]
    fn capability_refetch_stays_blocked_on_failure_unavailable_missing_or_stale_probe() {
        let mut editor = Editor {
            entered: true,
            ..Default::default()
        };
        let avail = available_caps();

        let probe_fail = editor.begin_capability_refetch();
        assert!(editor.finish_capability_refetch(&probe_fail, true, None));
        assert!(editor.is_capability_blocked());
        assert!(!editor.available(SettingsTab::General, Some(&avail)));

        let mut disabled = Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: Default::default(),
            ..Default::default()
        };
        disabled.items.insert(
            CapabilityId::PersonalAssistReplyStyle.id().into(),
            CapabilityState::Unavailable {
                reason: desk_protocol::CapabilityUnavailableReason::Disabled,
            },
        );
        let probe_disabled = editor.begin_capability_refetch();
        assert!(editor.finish_capability_refetch(&probe_disabled, true, Some(&disabled)));
        assert!(editor.is_capability_blocked());

        let missing = Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: Default::default(),
            ..Default::default()
        };
        let probe_missing = editor.begin_capability_refetch();
        assert!(editor.finish_capability_refetch(&probe_missing, true, Some(&missing)));
        assert!(editor.is_capability_blocked());

        let mut wrong_schema = avail.clone();
        wrong_schema.schema += 1;
        let probe_schema = editor.begin_capability_refetch();
        assert!(editor.finish_capability_refetch(&probe_schema, true, Some(&wrong_schema)));
        assert!(editor.is_capability_blocked());

        let stale = editor.begin_capability_refetch();
        let current = editor.begin_capability_refetch();
        assert!(!editor.finish_capability_refetch(&stale, true, Some(&avail)));
        assert!(editor.is_capability_blocked());

        assert!(!editor.finish_capability_refetch(&current, false, Some(&avail)));
        assert!(editor.is_capability_blocked());

        let valid = editor.begin_capability_refetch();
        assert!(editor.finish_capability_refetch(&valid, true, Some(&avail)));
        assert!(!editor.is_capability_blocked());
        assert!(editor.available(SettingsTab::General, Some(&avail)));
        assert!(editor.style.is_none());
        assert!(!editor.can_apply());
    }

    #[test]
    fn reset_preserves_capability_block_and_refetch_while_connection_reset_clears_it() {
        let mut editor = Editor {
            entered: true,
            ..Default::default()
        };
        let avail = available_caps();
        let probe = editor.begin_capability_refetch();
        editor.reset();
        assert!(editor.is_capability_blocked());
        assert!(Arc::ptr_eq(&editor.capability_generation, &probe));
        let masked = editor.mask_blocked_capability(avail.clone());
        assert!(!desk_protocol::is_capability_available(
            Some(&masked),
            CapabilityId::PersonalAssistReplyStyle
        ));
        assert!(editor.finish_capability_refetch(&probe, true, Some(&avail)));
        assert!(!editor.is_capability_blocked());

        let stale_probe = editor.begin_capability_refetch();
        editor.clear_capability_block();
        assert!(!editor.is_capability_blocked());
        assert!(!editor.finish_capability_refetch(&stale_probe, true, Some(&avail)));
        let unmasked = editor.mask_blocked_capability(avail);
        assert!(desk_protocol::is_capability_available(
            Some(&unmasked),
            CapabilityId::PersonalAssistReplyStyle
        ));
    }

    #[test]
    fn confirmed_available_refetch_keeps_open_input_when_subsequent_available_snapshot_arrives() {
        let gate = desk_protocol::SessionGate::open();
        let avail = available_caps();
        let mut editor = Editor {
            entered: true,
            ..Default::default()
        };
        let probe = editor.begin_capability_refetch();
        assert!(editor.finish_capability_refetch(&probe, true, Some(&avail)));
        assert!(editor.available(SettingsTab::General, Some(&avail)));

        editor.connected = Some((gate.clone(), gate.connection_cycle()));
        let load = editor.begin();
        editor.complete(&load, Some(style_for("a")), false);
        editor.input.replace_text_in_range(None, "작성 중 예문");
        editor.draft.reopen(true);
        editor
            .draft_buffer_mut(SettingsTextField::PersonalDraftRequest)
            .unwrap()
            .replace_text_in_range(None, "작성 중 요청");

        let subsequent = editor.mask_blocked_capability(avail.clone());
        assert!(desk_protocol::is_capability_available(
            Some(&subsequent),
            CapabilityId::PersonalAssistReplyStyle
        ));
        assert!(editor.available(SettingsTab::General, Some(&subsequent)));
        assert_eq!(editor.input.text(), "작성 중 예문");
        assert_eq!(
            editor
                .draft_buffer(SettingsTextField::PersonalDraftRequest)
                .text(),
            "작성 중 요청"
        );
    }
}
