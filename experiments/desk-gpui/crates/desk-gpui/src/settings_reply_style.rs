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
    owner: Option<PersonalStyle>,
    generation: Arc<()>,
    busy: bool,
    reload: bool,
    submitted: Option<String>,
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
        !self.confirming_revoke
            && self
                .style
                .as_ref()
                .is_some_and(|s| s.count() < EXAMPLE_LIMIT)
    }

    fn can_apply(&self) -> bool {
        !self.busy && !self.failed && self.style.is_some()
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
        self.submitted = None;
        self.generation.clone()
    }

    fn needs_reset(&self, gate: &desk_protocol::SessionGate, mutation: bool) -> bool {
        (mutation || self.connected.is_some()) && !self.matches_gate(gate)
    }

    fn examples_changed(&mut self) {
        self.draft.examples_changed();
        self.reload = self.busy;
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
        let mut draft = std::mem::take(&mut self.draft);
        let mut owner = self.owner.take();
        let resized = matches!(
            (&owner, &result),
            (Some(known), Some(style)) if known.count() != style.count()
        );
        if mutation || resized {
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
}

impl SettingsPane {
    fn personal_available(&self) -> bool {
        self.personal
            .available(self.active_tab, self.capabilities.as_ref())
    }

    pub(super) fn reset_personal_style(&mut self) {
        self.blur_personal_fields();
        self.personal.reset();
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
        if !self.personal_available() {
            return;
        }
        if revoked {
            self.refresh_personal_style(cx);
        } else {
            self.personal.examples_changed();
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
            self.reset_personal_style();
            cx.notify();
            return;
        };
        let style = self.personal.style.clone();
        let mutation = !matches!(action, Action::Load);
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
                    let reload = view.personal.reload;
                    let current = view
                        .backend_client_and_runtime()
                        .is_some_and(|(active, _)| view.personal.matches_gate(active.gate()));
                    if !matches!(result, Err(desk_protocol::DeskError::SessionRevoked))
                        && view.personal_available()
                        && current
                    {
                        if !view.personal.complete(&generation, result.ok(), mutation) {
                            view.blur_personal_fields();
                        }
                        view.blur_locked_personal_field();
                    } else {
                        view.reset_personal_style();
                        view.personal.connected = Some((client.gate().clone(), cycle));
                    }
                    if reload && !view.personal.failed {
                        view.run_personal_action(Action::Load, cx);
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
            card = card.child("처리 중…");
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
            if !self.personal.busy && valid_example(text) {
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
        if !self.personal.busy && count > 0 {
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

    pub(super) fn style_for(account: &str) -> PersonalStyle {
        style_with(account, 0)
    }

    pub(super) fn style_with(account: &str, count: usize) -> PersonalStyle {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let context = json!({"accountId":account,"deviceId":"d"}).to_string();
        let examples = vec![json!({"accountId":account}); count];
        let style =
            json!({"accountId":account,"styleActive":count > 0,"examples":examples}).to_string();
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
