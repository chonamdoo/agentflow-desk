use super::*;
use crate::composer::ComposerLayout;
use crate::theme::voice_toolbar as voice;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Event {
    Ready(bool),
    Draft(bool),
    Level(u8),
    Text(String),
    Error(String),
}

enum Phase {
    Starting,
    Recording,
    Finishing(Option<(String, Vec<ComposerAttachment>)>),
}

impl Phase {
    fn apply(
        &self,
        text: &str,
        composer: &mut ComposerBuffer,
        files: &[ComposerAttachment],
        can_send: bool,
    ) -> Result<bool, &'static str> {
        let Self::Finishing(snapshot) = self else {
            return Err("녹음이 중단됐습니다.");
        };
        let text = text.trim();
        if text.is_empty() {
            return Err("인식한 음성이 없습니다. 다시 말해 주세요.");
        }
        if composer.is_composing() {
            return Err("입력 중인 글자를 먼저 완성한 뒤 다시 시도하세요.");
        }
        let send = can_send
            && snapshot
                .as_ref()
                .is_some_and(|(draft, original)| draft == composer.text() && files == original);
        let separator =
            if composer.text().is_empty() || composer.text().ends_with(char::is_whitespace) {
                ""
            } else {
                " "
            };
        if separator.len() + text.len() > composer.max_bytes().saturating_sub(composer.text().len())
        {
            return Err("초안이 너무 길어 받아쓰기를 추가하지 못했습니다.");
        }
        composer.move_end();
        composer.replace_text_in_range(None, &format!("{separator}{text}"));
        Ok(send && !composer.text().trim_start().starts_with('/'))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    mode: crate::CenterMode,
    project: Option<String>,
    session: Option<String>,
    new_task: bool,
}

impl Scope {
    fn current(app: &crate::DeskApp) -> Option<Self> {
        Self::visible(
            app.center_mode,
            app.project_tab,
            app.project_overview
                .as_ref()
                .is_some_and(|(id, _)| Some(id) == app.active_project_id.as_ref()),
            app.root_modal_open(),
        )
        .then(|| Self {
            mode: app.center_mode,
            project: app.active_project_id.clone(),
            session: app.active_session_id.clone(),
            new_task: app.new_task_draft_mode,
        })
    }

    fn visible(
        mode: crate::CenterMode,
        tab: crate::ProjectTab,
        overview: bool,
        modal: bool,
    ) -> bool {
        !modal
            && (mode == crate::CenterMode::Home
                || (mode == crate::CenterMode::Project
                    && tab == crate::ProjectTab::Chat
                    && !overview))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Discarded,
    Listening,
    Finished(Result<bool, &'static str>),
}

pub(crate) struct Session<P = Scope> {
    scope: P,
    token: Arc<()>,
    child: Child,
    phase: Phase,
    levels: [f32; 128],
}

impl<P> Drop for Session<P> {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl<P: PartialEq> Session<P> {
    pub(crate) fn place(&self) -> &P {
        &self.scope
    }

    pub(crate) fn is_recording(&self) -> bool {
        matches!(self.phase, Phase::Recording)
    }

    fn launch(
        command: &mut Command,
        scope: P,
    ) -> std::io::Result<(Self, async_channel::Receiver<Event>)> {
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut session = Self {
            scope,
            token: Arc::new(()),
            child,
            phase: Phase::Starting,
            levels: [0.; 128],
        };
        let output = session
            .child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("stdout"))?;
        let (tx, rx) = async_channel::bounded(16);
        std::thread::Builder::new()
            .name("dictation".to_owned())
            .spawn(move || {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    let Ok(event) = serde_json::from_str(&line) else {
                        break;
                    };
                    if tx.send_blocking(event).is_err() {
                        break;
                    }
                }
            })?;
        session.write(b"start\n")?;
        Ok((session, rx))
    }

    fn receive(
        active: &mut Option<Self>,
        token: &Arc<()>,
        event: Event,
        scope: Option<&P>,
        composer: &mut ComposerBuffer,
        files: &[ComposerAttachment],
        send: bool,
    ) -> Outcome {
        let Some(session) = active.as_mut() else {
            return Outcome::Discarded;
        };
        if !Arc::ptr_eq(token, &session.token) {
            return Outcome::Discarded;
        }
        if scope != Some(&session.scope) {
            *active = None;
            return Outcome::Discarded;
        }
        let result = match event {
            Event::Ready(true) if matches!(session.phase, Phase::Starting) => {
                session.phase = Phase::Recording;
                return Outcome::Listening;
            }
            Event::Level(level) => {
                if matches!(session.phase, Phase::Recording) {
                    session.levels.rotate_left(1);
                    session.levels[127] = f32::from(level.min(100)) / 100.;
                }
                return Outcome::Listening;
            }
            Event::Draft(true) if !matches!(session.phase, Phase::Starting) => {
                session.phase = Phase::Finishing(None);
                return Outcome::Listening;
            }
            Event::Text(text) => session.phase.apply(&text, composer, files, send),
            Event::Error(code) => Err(match code.as_str() {
                "permission" => "시스템 설정에서 마이크와 음성 인식 권한을 확인하세요.",
                "unsupported" => "이 Mac에서 현재 언어의 기기 내 받아쓰기를 사용할 수 없습니다.",
                "timeout" => "받아쓰기 시간이 초과됐습니다. 다시 시도하세요.",
                "device" => "마이크를 확인하고 다시 시도하세요.",
                _ => "받아쓰기가 중단됐습니다. 다시 시도하세요.",
            }),
            _ => Err("받아쓰기가 중단됐습니다."),
        };
        *active = None;
        Outcome::Finished(result)
    }

    fn write(&mut self, command: &[u8]) -> std::io::Result<()> {
        self.child
            .stdin
            .as_mut()
            .ok_or_else(|| std::io::Error::other("stdin"))?
            .write_all(command)
    }

    fn finish(
        &mut self,
        send: bool,
        composer: &ComposerBuffer,
        files: &[ComposerAttachment],
    ) -> std::io::Result<()> {
        if matches!(self.phase, Phase::Recording) {
            self.phase =
                Phase::Finishing(send.then(|| (composer.text().to_owned(), files.to_vec())));
            self.write(b"stop\n")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Start,
    Cancel,
    Draft,
    Send,
    Interrupt,
}

pub(crate) fn thread_layout(bounds: Option<Bounds<Pixels>>) -> ComposerLayout {
    ComposerLayout::from_input(bounds.map(|mut bounds| {
        if cfg!(target_os = "macos") {
            bounds.size.width -= px(crate::theme::composer_layout::SEND + space::S2U);
        }
        bounds
    }))
}

pub(crate) fn narrow_toolbar(bounds: Option<Bounds<Pixels>>) -> bool {
    bounds.is_some_and(|bounds| ComposerLayout::card_width(bounds) <= voice::NARROW)
}

fn waveform(levels: [f32; 128], color: Hsla) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let pitch = voice::SAMPLE_WIDTH + voice::SAMPLE_GAP;
            let radius = voice::SAMPLE_WIDTH / 2.0;
            let count = ((width + voice::SAMPLE_GAP) / pitch).floor() as usize;
            for (i, level) in levels.iter().rev().take(count).enumerate() {
                let x = width - radius - pitch * i as f32;
                let height = voice::SAMPLE_HEIGHT + voice::SAMPLE_RANGE * level;
                let edge = x.min(width - x);
                let fade = (edge / (width * voice::FADE)).clamp(0., 1.);
                let center = gpui::point(bounds.origin.x + px(x), bounds.center().y);
                window.paint_quad(
                    gpui::fill(
                        Bounds::centered_at(center, size(px(voice::SAMPLE_WIDTH), px(height))),
                        color.opacity(voice::SAMPLE_OPACITY * fade),
                    )
                    .corner_radii(px(radius)),
                );
            }
        },
    )
    .size_full()
}

impl ThreadPane {
    pub(crate) fn sync_dictation_scope(&mut self, app: &crate::DeskApp) {
        if self
            .dictation
            .as_ref()
            .is_some_and(|session| Scope::current(app).as_ref() != Some(&session.scope))
        {
            self.dictation = None;
        }
    }

    fn dictation_scope(&self, cx: &App) -> Option<Scope> {
        let owner = self.dictation_owner.as_ref()?.upgrade()?;
        Scope::current(owner.read(cx))
    }

    pub(super) fn can_dictate(&self) -> bool {
        cfg!(target_os = "macos")
            && self.outbox.active.is_some()
            && !self.search_open
            && !self.draft_scope_locked
            && !self.send_held_by_modal
            && !self.is_session_archived()
    }
}

pub(crate) trait DictationHost: Sized + 'static {
    type Place: PartialEq + 'static;

    fn voice(&self) -> Option<&Session<Self::Place>>;
    fn voice_draft(
        &mut self,
    ) -> (
        &mut Option<Session<Self::Place>>,
        &mut ComposerBuffer,
        &[ComposerAttachment],
    );
    fn voice_place(&self, cx: &App) -> Option<Self::Place>;
    fn voice_bounds(&self) -> Option<Bounds<Pixels>>;
    fn voice_ready(&self) -> bool;
    fn voice_kept(&self) -> bool {
        self.voice_ready()
    }
    fn can_send_voice(&self) -> bool;
    fn can_stop_work(&self) -> bool;
    fn prepare_voice(&mut self, cx: &mut Context<Self>);
    fn send_voice(&mut self, cx: &mut Context<Self>);
    fn stop_work(&mut self, cx: &mut Context<Self>);
    fn voice_sync_inline(&mut self, _pre_len: usize, _inserted: &str, _pre_sel: (usize, usize)) {}
    fn voice_added(&mut self, cx: &mut Context<Self>);
    fn voice_failed(&mut self, message: &'static str);
}

impl DictationHost for ThreadPane {
    type Place = Scope;

    fn voice(&self) -> Option<&Session> {
        self.dictation.as_ref()
    }

    fn voice_draft(
        &mut self,
    ) -> (
        &mut Option<Session>,
        &mut ComposerBuffer,
        &[ComposerAttachment],
    ) {
        (
            &mut self.dictation,
            &mut self.composer,
            &self.pending_attachments,
        )
    }

    fn voice_place(&self, cx: &App) -> Option<Scope> {
        self.dictation_scope(cx)
    }

    fn voice_bounds(&self) -> Option<Bounds<Pixels>> {
        self.composer_bounds
    }

    fn voice_ready(&self) -> bool {
        self.can_dictate()
    }

    fn can_send_voice(&self) -> bool {
        self.can_send() && !self.is_turn_active()
    }

    fn can_stop_work(&self) -> bool {
        self.can_stop_composer_turn()
    }

    fn prepare_voice(&mut self, cx: &mut Context<Self>) {
        self.close_model_picker(cx);
        self.close_composer_tools();
    }

    fn send_voice(&mut self, cx: &mut Context<Self>) {
        self.trigger_send(cx);
    }

    fn stop_work(&mut self, cx: &mut Context<Self>) {
        self.stop_active_working_turn(cx);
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
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
    }

    fn voice_failed(&mut self, message: &'static str) {
        self.error_message = Some(message.into());
    }
}

fn start<H: DictationHost>(host: &mut H, cx: &mut Context<H>) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let contents = exe
        .parent()
        .filter(|dir| dir.ends_with("Contents/MacOS"))
        .and_then(|dir| dir.parent())
        .ok_or_else(|| std::io::Error::other("bundle"))?;
    let mut command = Command::new(contents.join("Resources/bin/af-dictation"));
    start_with(host, &mut command, cx)
}

pub(crate) fn start_with<H: DictationHost>(
    host: &mut H,
    helper: &mut Command,
    cx: &mut Context<H>,
) -> std::io::Result<()> {
    let Some(place) = host.voice_place(cx) else {
        return Ok(());
    };
    let (session, rx) = Session::launch(helper, place)?;
    host.prepare_voice(cx);
    let token = session.token.clone();
    *host.voice_draft().0 = Some(session);
    cx.spawn(async move |this, cx| {
        loop {
            let event = rx
                .recv()
                .await
                .unwrap_or_else(|_| Event::Error("interrupted".into()));
            if !matches!(
                this.update(cx, |host, cx| handle(host, &token, event, cx)),
                Ok(true)
            ) {
                break;
            }
        }
    })
    .detach();
    Ok(())
}

fn handle<H: DictationHost>(
    host: &mut H,
    token: &Arc<()>,
    event: Event,
    cx: &mut Context<H>,
) -> bool {
    let place = host.voice_place(cx).filter(|_| host.voice_kept());
    let send = host.can_send_voice();
    let (active, composer, files) = host.voice_draft();
    let pre_len = composer.text().len();
    let pre_sel = (composer.anchor_utf8(), composer.cursor_utf8());
    let outcome = Session::receive(active, token, event, place.as_ref(), composer, files, send);
    let inserted = match &outcome {
        Outcome::Finished(Ok(_)) => {
            let text = composer.text();
            (text.len() >= pre_len).then(|| text[pre_len..].to_string())
        }
        _ => None,
    };
    cx.notify();
    match outcome {
        Outcome::Discarded => return false,
        Outcome::Listening => return true,
        Outcome::Finished(Ok(true)) => {
            if let Some(appended) = inserted.as_deref()
                && !appended.is_empty()
            {
                host.voice_sync_inline(pre_len, appended, pre_sel);
            }
            host.send_voice(cx);
        }
        Outcome::Finished(Ok(false)) => {
            if let Some(appended) = inserted.as_deref()
                && !appended.is_empty()
            {
                host.voice_sync_inline(pre_len, appended, pre_sel);
            }
            host.voice_added(cx);
        }
        Outcome::Finished(Err(message)) => host.voice_failed(message),
    }
    false
}

pub(crate) fn dictate<H: DictationHost>(host: &mut H, action: Action, cx: &mut Context<H>) {
    match action {
        Action::Cancel => *host.voice_draft().0 = None,
        Action::Start if host.voice().is_none() && host.voice_ready() => {
            if start(host, cx).is_err() {
                host.voice_failed("앱에서 받아쓰기를 시작할 수 없습니다.");
            }
        }
        Action::Draft | Action::Send if host.voice_kept() => {
            let send = matches!(action, Action::Send);
            if send && !host.can_send_voice() {
                return;
            }
            let (active, composer, files) = host.voice_draft();
            if active
                .as_mut()
                .is_some_and(|session| session.finish(send, composer, files).is_err())
            {
                *active = None;
                host.voice_failed("녹음을 마치지 못했습니다.");
            }
        }
        Action::Interrupt if host.can_stop_work() => host.stop_work(cx),
        _ => {}
    }
    cx.notify();
}

fn voice_button<H: DictationHost>(
    action: Action,
    narrow: bool,
    layout: ComposerLayout,
    palette: &'static ThemePalette,
    cx: &mut Context<H>,
) -> gpui::Stateful<Div> {
    let (id, hint) = match action {
        Action::Start => (
            "voice-start",
            "이 Mac 기기 내 받아쓰기 시작 (시스템 언어 · 기기 밖 전송 안 함)",
        ),
        Action::Cancel => ("voice-cancel", "받아쓰기 취소"),
        Action::Draft => ("voice-draft", "녹음을 멈추고 초안에 추가"),
        Action::Send => ("voice-send", "녹음을 멈추고 변환 후 전송"),
        Action::Interrupt => ("voice-interrupt", "에이전트 작업 중지"),
    };
    let button = layout
        .submit()
        .id(id)
        .rounded_full()
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .tooltip(crate::ui_components::build_room_hint_tooltip(hint, palette))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            dictate(this, action, cx)
        }))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                dictate(this, action, cx)
            }
        }));
    let colors = voice::colors(palette.mode);
    let fg = Hsla::from(rgb(colors.foreground));
    let (fill, raised) = if matches!(action, Action::Send) {
        (colors.foreground, colors.foreground)
    } else {
        (colors.chip, palette.s3)
    };
    let button = button.when(!matches!(action, Action::Start), |button| {
        button
            .size(px(voice::CONTROL))
            .bg(rgb(fill))
            .hover(move |style| style.bg(rgb(raised)))
            .focus(move |style| style.bg(rgb(raised)))
    });
    match action {
        Action::Start => button
            .hover(move |style| style.bg(rgb(palette.s2)))
            .focus(move |style| style.bg(rgb(palette.s2)))
            .child(icon_svg(
                IconName::Mic,
                component_size::ICON_LG,
                rgb(palette.fg3).into(),
            )),
        Action::Cancel => button.child(icon_svg(IconName::Close, voice::ICON, fg)),
        Action::Draft => button.child(
            div()
                .size(px(voice::STOP))
                .rounded(px(radius::legacy::R2))
                .bg(fg),
        ),
        Action::Send => button.child(icon_svg(
            IconName::ArrowUp,
            voice::ICON,
            rgb(colors.panel).into(),
        )),
        Action::Interrupt => button
            .w(px(if narrow {
                voice::TASK_COMPACT
            } else {
                voice::TASK
            }))
            .ml(px(space::legacy::PX3))
            .text_size(px(if narrow {
                type_scale::legacy::T12
            } else {
                type_scale::legacy::T13
            }))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .whitespace_nowrap()
            .child("작업 중지"),
    }
}

pub(crate) fn microphone<H: DictationHost>(
    layout: ComposerLayout,
    palette: &'static ThemePalette,
    cx: &mut Context<H>,
) -> gpui::Stateful<Div> {
    voice_button(Action::Start, false, layout, palette, cx)
}

pub(crate) fn toolbar<H: DictationHost>(
    host: &H,
    session: &Session<H::Place>,
    layout: ComposerLayout,
    palette: &'static ThemePalette,
    cx: &mut Context<H>,
) -> Div {
    let recording = session.is_recording();
    let narrow = narrow_toolbar(host.voice_bounds());
    let secondary = Hsla::from(rgb(voice::colors(palette.mode).secondary));
    let center = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(type_scale::BODY))
        .line_height(px(type_scale::legacy::LH_21))
        .text_color(secondary);
    let center = match session.phase {
        Phase::Starting => center.child("마이크 준비 중…"),
        Phase::Finishing(_) => center.child("글자로 바꾸는 중…"),
        Phase::Recording => center
            .mx(px(space::S3U))
            .h(px(voice::WAVE_HEIGHT))
            .child(waveform(session.levels, secondary)),
    };
    layout
        .toolbar()
        .min_h(px(voice::CONTROL))
        .gap(px(if narrow { space::S1U } else { space::S1_5U }))
        .child(voice_button(Action::Cancel, narrow, layout, palette, cx))
        .child(center)
        .when(recording, |bar| {
            bar.child(voice_button(Action::Draft, narrow, layout, palette, cx))
        })
        .when(host.can_stop_work(), |bar| {
            bar.child(voice_button(Action::Interrupt, narrow, layout, palette, cx))
        })
        .when(recording && host.can_send_voice(), |bar| {
            bar.child(voice_button(Action::Send, narrow, layout, palette, cx))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(text: &str) -> ComposerBuffer {
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, text);
        composer
    }

    fn attachment() -> ComposerAttachment {
        ComposerAttachment {
            path: "a.txt".into(),
            name: "a.txt".into(),
            size_bytes: 1,
            kind: crate::composer::ComposerAttachmentKind::File,
            media_type: "text/plain".into(),
        }
    }

    #[test]
    fn narrow_layout_reserves_an_extra_control() {
        use crate::theme::composer_layout as layout;
        let width = layout::FULL;
        let input = |w| Bounds::new(gpui::point(px(0.), px(0.)), size(px(w), px(0.)));
        let original = input(width);
        assert!(ComposerLayout::from_input(Some(original)).full);
        assert_eq!(
            thread_layout(Some(original)).full,
            !cfg!(target_os = "macos")
        );
        assert!(thread_layout(Some(input(width + layout::SEND + space::S2U))).full);
    }

    #[test]
    fn toolbar_breakpoint_counts_card_and_field_padding() {
        let bounds = |width| {
            Some(Bounds::new(
                gpui::point(px(0.), px(0.)),
                size(px(width), px(0.)),
            ))
        };
        assert!(narrow_toolbar(bounds(460.)));
        assert!(!narrow_toolbar(bounds(461.)));
        assert!(!narrow_toolbar(None));
    }

    #[test]
    fn only_explicit_finish_on_unchanged_input_can_send() {
        let files = vec![attachment()];
        for (explicit, can_send, changed, expected) in [
            (true, true, false, true),
            (false, true, false, false),
            (true, false, false, false),
            (true, true, true, false),
        ] {
            let mut composer = draft("기존 초안");
            let phase = Phase::Finishing(explicit.then(|| (composer.text().into(), files.clone())));
            if changed {
                composer.replace_text_in_range(None, " 수정");
            }
            assert_eq!(
                phase.apply(" 받아쓰기 ", &mut composer, &files, can_send),
                Ok(expected)
            );
            assert_eq!(
                composer.text(),
                if changed {
                    "기존 초안 수정 받아쓰기"
                } else {
                    "기존 초안 받아쓰기"
                }
            );
        }
        let mut composer = draft("초안");
        assert_eq!(
            Phase::Finishing(Some(("초안".into(), files))).apply("음성", &mut composer, &[], true),
            Ok(false)
        );
        assert_eq!(composer.text(), "초안 음성");
    }

    #[test]
    fn no_premature_or_empty_or_truncated_send() {
        for phase in [Phase::Starting, Phase::Recording] {
            let mut composer = draft("초안");
            assert!(
                phase
                    .apply("잘못된 최종 결과", &mut composer, &[], true)
                    .is_err()
            );
            assert_eq!(composer.text(), "초안");
        }
        let mut composer = ComposerBuffer::with_max_bytes(9);
        composer.replace_text_in_range(None, "초안");
        let phase = Phase::Finishing(Some(("초안".into(), vec![])));
        for result in ["  ", "한국어"] {
            assert!(phase.apply(result, &mut composer, &[], true).is_err());
            assert_eq!(composer.text(), "초안");
        }
        let mut composer = draft("");
        assert_eq!(
            Phase::Finishing(Some(("".into(), vec![]))).apply("/clear", &mut composer, &[], true),
            Ok(false)
        );
        assert_eq!(composer.text(), "/clear");
    }

    #[test]
    fn ime_composition_is_never_replaced() {
        let mut composer = draft("한");
        composer.replace_and_mark_text_in_range(None, "ㄱ", None);
        assert!(
            Phase::Finishing(None)
                .apply("결과", &mut composer, &[], true)
                .is_err()
        );
        assert!(composer.is_composing());
        assert_eq!(composer.text(), "한ㄱ");
    }

    #[test]
    fn helper_protocol_converts_once_after_stop_without_microphone() {
        let (mut session, rx) = Session::launch(
            Command::new("/bin/sh").args([
                "-c",
                r#"
            read -r a && [ "$a" = "start" ] || exit 1
            echo '{"ready":true}'
            echo '{"level":74}'
            read -r a && [ "$a" = "stop" ] || exit 1
            echo '{"text":"받아쓰기"}'
        "#,
            ]),
            scope(),
        )
        .unwrap();
        assert!(matches!(rx.recv_blocking(), Ok(Event::Ready(true))));
        session.phase = Phase::Recording;
        assert!(matches!(rx.recv_blocking(), Ok(Event::Level(74))));
        let mut composer = draft("기존");
        session.finish(false, &composer, &[]).unwrap();
        session.finish(true, &composer, &[]).unwrap();
        let Event::Text(text) = rx.recv_blocking().unwrap() else {
            panic!()
        };
        assert_eq!(
            session.phase.apply(&text, &mut composer, &[], true),
            Ok(false)
        );
        assert_eq!(composer.text(), "기존 받아쓰기");
        assert!(rx.recv_blocking().is_err());
    }

    fn scope() -> Scope {
        Scope {
            mode: crate::CenterMode::Project,
            project: Some("project".into()),
            session: Some("chat".into()),
            new_task: false,
        }
    }

    fn queued(composer: &ComposerBuffer, text: &str) -> (Session, Event) {
        let (mut capture, rx) = Session::launch(
            Command::new("/bin/sh").args([
                "-c",
                r#"
            read -r a && [ "$a" = "start" ] || exit 1
            echo '{"ready":true}'
            read -r a && [ "$a" = "stop" ] || exit 1
            printf '{"text":"%s"}\n' "$1"
        "#,
                "fixture",
                text,
            ]),
            scope(),
        )
        .unwrap();
        assert!(matches!(rx.recv_blocking(), Ok(Event::Ready(true))));
        capture.phase = Phase::Recording;
        capture.finish(true, composer, &[]).unwrap();
        let event = rx.recv_blocking().unwrap();
        assert!(matches!(event, Event::Text(_)));
        (capture, event)
    }

    #[test]
    fn queued_transcript_after_cancel_cannot_reach_replacement() {
        let mut composer = draft("원래");
        let (old, late) = queued(&composer, "이전");
        let token = old.token.clone();
        drop(old);
        let (new, now) = queued(&composer, "새 음성");
        let current = new.token.clone();
        let mut active = Some(new);
        assert_eq!(
            Session::receive(
                &mut active,
                &token,
                late,
                Some(&scope()),
                &mut composer,
                &[],
                true
            ),
            Outcome::Discarded
        );
        assert_eq!(composer.text(), "원래");
        assert_eq!(
            Session::receive(
                &mut active,
                &current,
                now,
                Some(&scope()),
                &mut composer,
                &[],
                true
            ),
            Outcome::Finished(Ok(true))
        );
        assert_eq!(composer.text(), "원래 새 음성");
        assert!(active.is_none());
    }

    #[test]
    fn changed_scope_before_render_rejects_queued_send() {
        use crate::{CenterMode, ProjectTab};
        for (mode, tab, overview, modal) in [
            (CenterMode::Bots, ProjectTab::Chat, false, false),
            (CenterMode::Project, ProjectTab::Qa, false, false),
            (CenterMode::Project, ProjectTab::Chat, true, false),
            (CenterMode::Project, ProjectTab::Chat, false, true),
            (CenterMode::Home, ProjectTab::Chat, false, true),
            (CenterMode::Home, ProjectTab::Chat, false, false),
        ] {
            let mut composer = draft("초안");
            let (old, event) = queued(&composer, "전송하면 안 됨");
            let token = old.token.clone();
            let mut active = Some(old);
            let changed =
                Scope::visible(mode, tab, overview, modal).then(|| Scope { mode, ..scope() });
            assert_eq!(
                Session::receive(
                    &mut active,
                    &token,
                    event,
                    changed.as_ref(),
                    &mut composer,
                    &[],
                    true
                ),
                Outcome::Discarded
            );
            assert_eq!(composer.text(), "초안");
            assert!(active.is_none());
        }
    }

    #[test]
    fn timeout_transcript_becomes_a_draft_even_when_send_races() {
        for race in [false, true] {
            let (capture, rx) = Session::launch(
                Command::new("/bin/sh").args([
                    "-c",
                    r#"
                read -r a && [ "$a" = "start" ] || exit 1
                echo '{"ready":true}'
                echo '{"draft":true}'
                echo '{"text":"제한 시간까지 말한 내용"}'
                read -r a
            "#,
                ]),
                scope(),
            )
            .unwrap();
            let token = capture.token.clone();
            let mut active = Some(capture);
            let mut composer = draft("초안");
            for index in 0..3 {
                let event = rx.recv_blocking().unwrap();
                let outcome = Session::receive(
                    &mut active,
                    &token,
                    event,
                    Some(&scope()),
                    &mut composer,
                    &[],
                    true,
                );
                if index == 0 && race {
                    active
                        .as_mut()
                        .unwrap()
                        .finish(true, &composer, &[])
                        .unwrap();
                }
                if index < 2 {
                    assert_eq!(outcome, Outcome::Listening)
                } else {
                    assert_eq!(outcome, Outcome::Finished(Ok(false)))
                }
            }
            assert_eq!(composer.text(), "초안 제한 시간까지 말한 내용");
            assert!(active.is_none());
        }
    }
}
