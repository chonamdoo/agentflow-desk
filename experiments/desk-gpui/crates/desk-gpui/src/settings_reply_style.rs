use super::*;
use desk_protocol::personal_assist::{EXAMPLE_CHARS, EXAMPLE_LIMIT, PersonalStyle, valid_example};

#[path = "settings_personal_draft.rs"]
mod settings_personal_draft;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) entered: bool,
    pub(super) input: ComposerBuffer,
    draft: settings_personal_draft::Drafting,
    style: Option<PersonalStyle>,
    generation: Arc<()>,
    busy: bool,
    task: Option<tokio::task::AbortHandle>,
    failed: bool,
    confirming_revoke: bool,
    connected: Option<(desk_protocol::SessionGate, u64)>,
}

enum Action {
    Load,
    Save,
    Revoke,
}

impl Editor {
    fn available(&self, tab: SettingsTab, caps: Option<&Capabilities>) -> bool {
        self.entered
            && tab == SettingsTab::General
            && desk_protocol::is_capability_available(caps, CapabilityId::PersonalAssistReplyStyle)
    }

    pub(super) fn editable(&self) -> bool {
        !self.busy
            && !self.confirming_revoke
            && self
                .style
                .as_ref()
                .is_some_and(|s| s.count() < EXAMPLE_LIMIT)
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
        if field == SettingsTextField::PersonalDraftBody {
            self.draft.body_editable().then_some(&mut self.draft.body)
        } else {
            self.draft
                .request_editable()
                .then_some(&mut self.draft.request)
        }
    }

    fn reset(&mut self) {
        self.draft.stop();
        if let Some(task) = self.task.take() {
            task.abort();
        }
        *self = Self {
            entered: self.entered,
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
        self.confirming_revoke = false;
        self.failed = false;
        self.generation.clone()
    }

    fn complete(&mut self, generation: &Arc<()>, result: Option<PersonalStyle>, mutation: bool) {
        if !Arc::ptr_eq(&self.generation, generation) || !self.busy {
            return;
        }
        let connected = self.connected.take();
        let mut draft = std::mem::take(&mut self.draft);
        if mutation {
            draft.examples_changed();
        }
        let input = std::mem::take(&mut self.input);
        self.reset();
        if !mutation && result.is_some() {
            self.input = input;
        }
        self.draft = draft;
        self.connected = connected;
        self.failed = mutation && result.is_none();
        self.style = result;
    }
}

impl SettingsPane {
    fn personal_available(&self) -> bool {
        self.personal
            .available(self.active_tab, self.capabilities.as_ref())
    }

    pub(super) fn reset_personal_style(&mut self) {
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
        self.personal.reset();
    }

    pub fn personal_access_changed(&mut self, revoked: bool, cx: &mut Context<Self>) {
        if !self.personal_available() {
            return;
        }
        if revoked {
            self.refresh_personal_style(cx);
        } else {
            self.personal.draft.examples_changed();
            self.run_personal_action(Action::Load, cx);
        }
        cx.notify();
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
            None => self.personal.connected.is_some(),
        };
        if changed {
            self.refresh_personal_style(cx);
        }
    }

    fn run_personal_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if !self.personal_available() || self.personal.busy {
            return;
        }
        let Some((client, runtime)) = self
            .backend_client_and_runtime()
            .filter(|(c, _)| !c.is_session_revoked())
        else {
            self.personal.reset();
            cx.notify();
            return;
        };
        let style = self.personal.style.clone();
        let mutation = !matches!(action, Action::Load);
        let cycle = client.gate().connection_cycle();
        if mutation && !self.personal.matches_gate(client.gate()) {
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
            self.personal.input = ComposerBuffer::default();
        }
        if self.active_field == Some(SettingsTextField::PersonalExample) {
            self.active_field = None;
        }
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        let worker = client.clone();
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
                    if !Arc::ptr_eq(&view.personal.generation, &generation) {
                        return;
                    }
                    if !matches!(result, Err(desk_protocol::DeskError::SessionRevoked))
                        && view.personal_available()
                        && !client.is_session_revoked()
                        && cycle == client.gate().connection_cycle()
                    {
                        view.personal.complete(&generation, result.ok(), mutation);
                    } else {
                        view.personal.reset();
                        view.personal.connected = Some((client.gate().clone(), cycle));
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
                    "개인 말투 예문",
                    Some("처리 결과를 확인하지 못했어요. 저장 상태를 다시 확인하세요."),
                )
                .child(Self::render_action_button(
                    "personal-reload",
                    "다시 확인",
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
            "개인 말투 예문",
            Some(
                "저장한 예문은 이 계정에 연결된 모든 기기에 적용돼요. 철회하면 예문을 모두 삭제해요.",
            ),
        );
        if self.personal.busy {
            return Some(card.child("처리 중…"));
        }
        card = card.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(format!("저장한 예문 {count} / {EXAMPLE_LIMIT}개")),
        );
        let mut row = render_wrap_row();
        if self.personal.confirming_revoke {
            let current = self.personal.generation.clone();
            let cancel = current.clone();
            row = row
                .child(Self::render_action_button(
                    "personal-revoke-cancel",
                    "취소",
                    false,
                    palette,
                    move |this, _, cx| {
                        if Arc::ptr_eq(&cancel, &this.personal.generation) && !this.personal.busy {
                            this.personal.confirming_revoke = false;
                            cx.notify();
                        }
                    },
                    cx,
                ))
                .child(Self::render_action_button(
                    "personal-revoke-confirm",
                    "모든 예문 삭제",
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
                card.child("이 계정의 모든 기기에서 저장한 예문을 삭제할까요? 되돌릴 수 없어요.")
                    .child(row),
            );
        }
        if self.personal.editable() {
            card = card.child(self.render_input_box(
                SettingsInputSpec {
                    id: "personal-example",
                    field: SettingsTextField::PersonalExample,
                    placeholder: "내 말투로 작성한 예문을 입력하세요.",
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
                    .child(format!("{len} / {EXAMPLE_CHARS}자")),
            );
            if valid_example(text) {
                let current = self.personal.generation.clone();
                row = row.child(Self::render_action_button(
                    "personal-save",
                    "예문 저장",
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
        if count > 0 {
            let current = self.personal.generation.clone();
            row = row.child(Self::render_action_button(
                "personal-revoke",
                "모든 예문 철회",
                false,
                palette,
                move |this, _, cx| {
                    if Arc::ptr_eq(&current, &this.personal.generation) && !this.personal.busy {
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
}
