use super::*;
use crate::composer::ComposerLayout;
use crate::thread_pane::dictation::{self, DictationHost, Session};

pub(super) type BotDictation = Session<ScopedDraftOwnerKey>;

fn place(
    mode: crate::CenterMode,
    modal: bool,
    owner: Option<ScopedDraftOwnerKey>,
) -> Option<ScopedDraftOwnerKey> {
    owner.filter(|_| mode == crate::CenterMode::Bots && !modal)
}

pub(super) fn layout_changed(before: Option<Bounds<Pixels>>, after: Bounds<Pixels>) -> bool {
    dictation::thread_layout(before) != dictation::thread_layout(Some(after))
        || dictation::narrow_toolbar(before) != dictation::narrow_toolbar(Some(after))
}

impl BotsPane {
    pub(crate) fn clear_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn sync_dictation_place(&mut self, app: &crate::DeskApp) {
        let now = place(
            app.center_mode,
            app.root_modal_open() || self.own_modal_open(),
            self.composer_owner(),
        );
        if self
            .dictation
            .as_ref()
            .is_some_and(|session| now.as_ref() != Some(session.place()))
        {
            self.dictation = None;
        }
    }

    fn own_modal_open(&self) -> bool {
        self.pause_target.is_some() || self.profile.is_some()
    }

    pub(super) fn drop_closed_dictation(&mut self) {
        if !self.voice_kept() {
            self.dictation = None;
        }
    }

    pub(super) fn composer_microphone(
        &self,
        layout: ComposerLayout,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        self.voice_ready()
            .then(|| dictation::microphone(layout, palette, cx))
    }

    pub(super) fn composer_voice_toolbar(
        &self,
        layout: ComposerLayout,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !self.voice_kept() {
            return None;
        }
        let session = self.dictation.as_ref()?;
        Some(dictation::toolbar(self, session, layout, palette, cx))
    }

    fn composer_target_is_working(&self) -> bool {
        match self.resolved_composer_target() {
            ResolvedBotsComposerTarget::Bot(bot) => self.is_active_bot_working_turn(bot),
            ResolvedBotsComposerTarget::Room(room) => {
                room_state_is_running(&room.state)
                    || self
                        .room_progress_by_room
                        .get(&room.room_id)
                        .is_some_and(|members| members.values().any(|step| !step.finished))
            }
            ResolvedBotsComposerTarget::RoomUnresolved { .. }
            | ResolvedBotsComposerTarget::None => false,
        }
    }
}

impl DictationHost for BotsPane {
    type Place = ScopedDraftOwnerKey;

    fn voice(&self) -> Option<&BotDictation> {
        self.dictation.as_ref()
    }

    fn voice_draft(
        &mut self,
    ) -> (
        &mut Option<BotDictation>,
        &mut ComposerBuffer,
        &[ComposerAttachment],
    ) {
        (
            &mut self.dictation,
            &mut self.composer,
            &self.pending_attachments,
        )
    }

    fn voice_place(&self, cx: &App) -> Option<ScopedDraftOwnerKey> {
        let owner = self.dictation_owner.as_ref()?.upgrade()?;
        let app = owner.read(cx);
        place(
            app.center_mode,
            app.root_modal_open() || self.own_modal_open(),
            self.composer_owner(),
        )
    }

    fn voice_bounds(&self) -> Option<Bounds<Pixels>> {
        self.composer_bounds
    }

    fn voice_ready(&self) -> bool {
        cfg!(target_os = "macos")
            && !self.is_input_disabled()
            && !(self.search_open && self.search_focused)
    }

    fn voice_kept(&self) -> bool {
        !self.is_composer_closed()
            && !self.own_modal_open()
            && !(self.search_open && self.search_focused)
    }

    fn can_send_voice(&self) -> bool {
        self.voice_ready() && !self.composer_target_is_working()
    }

    fn can_stop_work(&self) -> bool {
        self.connected
            && !self.read_only_send
            && !self.estop_active
            && self.host_mode == HostMode::Normal
            && !self.scope_is_unverified()
            && self.composer_target_is_working()
    }

    fn prepare_voice(&mut self, cx: &mut Context<Self>) {
        self.close_model_picker(cx);
        self.close_room_reply_picker(cx);
        self.close_composer_tools();
        self.context_panel_for = None;
    }

    fn send_voice(&mut self, cx: &mut Context<Self>) {
        self.trigger_submit(cx);
    }

    fn stop_work(&mut self, cx: &mut Context<Self>) {
        let bot = match self.resolved_composer_target() {
            ResolvedBotsComposerTarget::Bot(bot) => bot.bot_id.clone(),
            ResolvedBotsComposerTarget::Room(room) => {
                self.dispatch_halt_room(room.room_id.clone(), None);
                return;
            }
            ResolvedBotsComposerTarget::RoomUnresolved { .. }
            | ResolvedBotsComposerTarget::None => return,
        };
        self.stop_bot_working_turn(&bot, cx);
    }

    fn voice_sync_inline(&mut self, pre_len: usize, inserted: &str, pre_sel: (usize, usize)) {
        let end = self.composer.cursor_utf8();
        self.inline_composer.apply_edit_range_with_pre_selection(
            pre_len,
            pre_len,
            inserted,
            pre_sel,
            (end, end),
        );
    }

    fn voice_added(&mut self, cx: &mut Context<Self>) {
        let bot = self.selection.selected_bot_id_owned();
        self.auto_fill.mark_manual_edit(bot.as_deref());
        self.reset_mention_nav();
        self.reset_slash_skill_nav();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
    }

    fn voice_failed(&mut self, message: &'static str) {
        self.error_message = Some(message.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CenterMode;
    use crate::project_home_starters::DraftTargetKey;

    fn owner(target: DraftTargetKey) -> ScopedDraftOwnerKey {
        ScopedDraftOwnerKey::unbound(target)
    }

    #[test]
    fn words_spoken_to_one_bot_belong_to_no_other_place() {
        let bot = owner(DraftTargetKey::Bot("bot-a".into()));
        let spoken = place(CenterMode::Bots, false, Some(bot.clone()));
        assert_eq!(spoken, Some(bot.clone()));
        for elsewhere in [
            place(
                CenterMode::Bots,
                false,
                Some(owner(DraftTargetKey::Bot("bot-b".into()))),
            ),
            place(
                CenterMode::Bots,
                false,
                Some(owner(DraftTargetKey::Room("bot-a".into()))),
            ),
            place(CenterMode::Bots, true, Some(bot.clone())),
            place(CenterMode::Project, false, Some(bot)),
            place(CenterMode::Bots, false, None),
        ] {
            assert_ne!(elsewhere, spoken);
        }
    }
}
