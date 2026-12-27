use desk_protocol::KillSwitchResponse;
use gpui::{Context, Div, FontWeight, IntoElement, Render, Window, div, prelude::*, px, rgb, rgba};

use crate::theme::{
    ThemeMode, ThemePalette, border, danger_pill_colors, radius, space, type_scale,
};
use crate::ui_components::nara::{
    NaraDisplayLang, NaraStopControl, PartState, UiCopyKey, nara_stop_inline,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FactoryCommand {
    Read,
    Stop,
    Resume(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FactoryRequest {
    pub connection: u64,
    pub sequence: u64,
    pub(crate) command: FactoryCommand,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StopState {
    #[default]
    Unknown,
    Reading,
    Stopping,
    Resuming,
    On(u64),
    Off,
}

impl StopState {
    pub(crate) fn label(self) -> &'static str {
        self.label_for(NaraDisplayLang::Ko)
    }

    pub(crate) fn label_for(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Unknown => UiCopyKey::FactoryStopUnknown.text(lang),
            Self::Reading => UiCopyKey::FactoryStopReading.text(lang),
            Self::Stopping => UiCopyKey::FactoryStopStopping.text(lang),
            Self::Resuming => UiCopyKey::FactoryStopResuming.text(lang),
            Self::On(_) => UiCopyKey::FactoryStopOn.text(lang),
            Self::Off => UiCopyKey::FactoryStopOff.text(lang),
        }
    }

    fn allows(self, command: FactoryCommand) -> bool {
        match command {
            FactoryCommand::Read => matches!(self, Self::Unknown | Self::On(_) | Self::Off),
            FactoryCommand::Stop => !matches!(self, Self::Stopping | Self::On(_)),
            FactoryCommand::Resume(revision) => self == Self::On(revision),
        }
    }
}

#[derive(Default)]
struct StopSession {
    connection: Option<u64>,
    sequence: u64,
    state: StopState,
    refresh_again: bool,
}

impl StopSession {
    fn reset(&mut self, connection: Option<u64>) {
        self.connection = connection;
        self.sequence += 1;
        self.state = StopState::Unknown;
        self.refresh_again = false;
    }

    fn begin(&mut self, connection: u64, command: FactoryCommand) -> Option<FactoryRequest> {
        if self.connection != Some(connection) || !self.state.allows(command) {
            return None;
        }
        self.sequence += 1;
        self.refresh_again = false;
        self.state = match command {
            FactoryCommand::Read => StopState::Reading,
            FactoryCommand::Stop => StopState::Stopping,
            FactoryCommand::Resume(_) => StopState::Resuming,
        };
        Some(FactoryRequest {
            connection,
            sequence: self.sequence,
            command,
        })
    }

    fn request_refresh(&mut self) -> Option<u64> {
        if matches!(
            self.state,
            StopState::Reading | StopState::Stopping | StopState::Resuming
        ) {
            self.refresh_again = true;
            return None;
        }
        self.connection
    }

    fn take_pending_refresh(&mut self) -> bool {
        std::mem::take(&mut self.refresh_again)
    }

    fn finish(&mut self, request: FactoryRequest, response: Option<KillSwitchResponse>) -> bool {
        if self.connection != Some(request.connection) || self.sequence != request.sequence {
            return false;
        }
        self.state = match response.filter(|response| response.ok) {
            Some(response) if response.kill_switch => StopState::On(response.revision),
            Some(_) => StopState::Off,
            None => StopState::Unknown,
        };
        true
    }
}

pub(crate) struct FactoryStopControl {
    session: StopSession,
    dispatch: Box<dyn Fn(FactoryRequest) -> bool>,
    pub(crate) theme_mode: ThemeMode,
    pub(crate) display_lang: NaraDisplayLang,
}

impl FactoryStopControl {
    pub(crate) fn new(dispatch: impl Fn(FactoryRequest) -> bool + 'static) -> Self {
        Self {
            session: StopSession::default(),
            dispatch: Box::new(dispatch),
            theme_mode: ThemeMode::Dark,
            display_lang: NaraDisplayLang::Ko,
        }
    }

    pub(crate) fn bind(&mut self, connection: Option<u64>, cx: &mut Context<Self>) {
        if self.session.connection != connection {
            self.session.reset(connection);
            self.refresh(cx);
            cx.notify();
        }
    }

    pub(crate) fn lost_transport(&mut self, cx: &mut Context<Self>) {
        self.session.reset(self.session.connection);
        cx.notify();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = self.session.request_refresh() {
            self.issue(connection, FactoryCommand::Read, cx);
        }
    }

    pub(crate) fn issue(
        &mut self,
        connection: u64,
        command: FactoryCommand,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.session.begin(connection, command) else {
            return;
        };
        if !(self.dispatch)(request) {
            self.session.reset(None);
        }
        cx.notify();
    }

    pub(crate) fn apply(
        &mut self,
        request: FactoryRequest,
        response: Option<KillSwitchResponse>,
        cx: &mut Context<Self>,
    ) {
        if self.session.finish(request, response) {
            if self.session.take_pending_refresh() {
                self.refresh(cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn state(&self) -> StopState {
        self.session.state
    }

    pub(crate) fn controls(&self, cx: &mut Context<Self>) -> Div {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let state = self.session.state;
        let connection = self.session.connection;
        let button = |id: &'static str, label: &'static str, command: FactoryCommand| {
            let (fg, bg, btn_border) = if command == FactoryCommand::Stop {
                danger_pill_colors(palette)
            } else {
                (
                    rgb(palette.fg),
                    rgb(palette.surface_elevated),
                    rgba(palette.line),
                )
            };
            let target = connection.filter(|_| state.allows(command));
            div()
                .id(id)
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::MD))
                .border(px(border::HAIRLINE))
                .border_color(btn_border)
                .bg(bg)
                .text_color(fg)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(type_scale::UI))
                .when(target.is_none(), |d| d.opacity(0.6))
                .when_some(target, |d, generation| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.issue(generation, command, cx);
                        }))
                })
                .child(label)
        };
        let part_state = match state {
            StopState::Unknown => PartState::Waiting,
            StopState::Reading | StopState::Stopping | StopState::Resuming => PartState::Running,
            StopState::On(_) => PartState::Failed,
            StopState::Off => PartState::Done,
        };
        let lang = self.display_lang;
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .child(button(
                "factory-global-stop",
                UiCopyKey::FactoryActionStop.text(lang),
                FactoryCommand::Stop,
            ))
            .when(state == StopState::Unknown, |d| {
                d.child(button(
                    "factory-global-read",
                    UiCopyKey::FactoryActionCheck.text(lang),
                    FactoryCommand::Read,
                ))
            })
            .when_some(
                match state {
                    StopState::On(revision) => Some(revision),
                    _ => None,
                },
                |d, revision| {
                    d.child(button(
                        "factory-global-resume",
                        UiCopyKey::FactoryActionResume.text(lang),
                        FactoryCommand::Resume(revision),
                    ))
                },
            )
            .into_any_element();
        nara_stop_inline(
            NaraStopControl {
                scope_label: state.label_for(lang).to_string(),
                stop_all: matches!(state, StopState::On(_) | StopState::Stopping),
                outcome_summary: None,
                state: part_state,
                lang,
                actions_slot: Some(actions),
            },
            false,
            palette,
        )
    }
}

impl Render for FactoryStopControl {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.controls(cx)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn factory_stop_requires_current_confirmation_to_resume() {
        let on = |revision: u64| {
            Some(super::KillSwitchResponse {
                ok: true,
                kill_switch: true,
                revision,
            })
        };
        let mut session = super::StopSession::default();
        session.reset(Some(4));
        let initial_read = session.begin(4, super::FactoryCommand::Read).unwrap();
        let stop = session.begin(4, super::FactoryCommand::Stop).unwrap();
        assert_eq!(session.state, super::StopState::Stopping);
        assert!(session.begin(4, super::FactoryCommand::Read).is_none());
        assert!(!session.finish(initial_read, on(3)));
        assert!(session.finish(stop, on(4)));
        assert_eq!(session.state, super::StopState::On(4));
        assert!(session.begin(4, super::FactoryCommand::Stop).is_none());
        assert!(session.begin(4, super::FactoryCommand::Resume(3)).is_none());
        let resume = session.begin(4, super::FactoryCommand::Resume(4)).unwrap();
        let new_stop = session.begin(4, super::FactoryCommand::Stop).unwrap();
        assert!(!session.finish(resume, None));
        assert!(session.finish(new_stop, None));
        assert_eq!(session.state, super::StopState::Unknown);
        assert!(session.begin(4, super::FactoryCommand::Resume(4)).is_none());
    }

    #[test]
    fn factory_stop_uses_adr0003_stop_labels_and_rejects_duplicate_stop_when_already_on() {
        assert_eq!(super::StopState::Stopping.label(), "전체 정지 요청 중");
        assert_eq!(super::StopState::Resuming.label(), "전체 정지 해제 요청 중");
        assert_eq!(super::StopState::On(1).label(), "전체 정지 상태");
        assert!(!super::StopState::On(1).allows(super::FactoryCommand::Stop));
        assert!(!super::StopState::Stopping.allows(super::FactoryCommand::Stop));
        assert!(super::StopState::Resuming.allows(super::FactoryCommand::Stop));
        assert!(super::StopState::Off.allows(super::FactoryCommand::Stop));
    }

    #[test]
    fn factory_stop_invalidates_old_controls_and_replies_on_reconnect() {
        let on = |revision: u64| {
            Some(super::KillSwitchResponse {
                ok: true,
                kill_switch: true,
                revision,
            })
        };
        let mut session = super::StopSession::default();
        session.reset(Some(9));
        let stop = session.begin(9, super::FactoryCommand::Stop).unwrap();
        session.reset(Some(9));
        assert!(!session.finish(stop, on(3)));
        assert_eq!(session.state, super::StopState::Unknown);
        let read = session.begin(9, super::FactoryCommand::Read).unwrap();
        session.reset(Some(10));
        assert!(!session.finish(read, on(8)));
        assert!(session.begin(9, super::FactoryCommand::Stop).is_none());
        assert!(
            session
                .begin(10, super::FactoryCommand::Resume(8))
                .is_none()
        );
        let new_read = session.begin(10, super::FactoryCommand::Read).unwrap();
        assert!(session.finish(
            new_read,
            Some(super::KillSwitchResponse {
                ok: true,
                kill_switch: false,
                revision: 2
            })
        ));
        assert_eq!(session.state, super::StopState::Off);
    }

    #[test]
    fn factory_stop_queues_one_refresh_when_change_arrives_during_read() {
        let mut session = super::StopSession::default();
        session.reset(Some(1));
        let read = session.begin(1, super::FactoryCommand::Read).unwrap();
        assert_eq!(session.request_refresh(), None);
        assert!(session.finish(
            read,
            Some(super::KillSwitchResponse {
                ok: true,
                kill_switch: false,
                revision: 0,
            })
        ));
        assert!(session.take_pending_refresh());
        assert!(!session.take_pending_refresh());

        let read2 = session.begin(1, super::FactoryCommand::Read).unwrap();
        assert_eq!(session.request_refresh(), None);
        let stop = session.begin(1, super::FactoryCommand::Stop).unwrap();
        assert!(!session.finish(read2, None));
        assert!(session.finish(
            stop,
            Some(super::KillSwitchResponse {
                ok: true,
                kill_switch: true,
                revision: 1,
            })
        ));
        assert!(!session.take_pending_refresh());
    }

    #[test]
    fn factory_stop_queues_one_refresh_when_change_arrives_during_stop_or_resume() {
        let mut session = super::StopSession::default();
        session.reset(Some(2));
        let stop = session.begin(2, super::FactoryCommand::Stop).unwrap();
        assert_eq!(session.request_refresh(), None);
        assert!(!session.finish(
            super::FactoryRequest {
                connection: 2,
                sequence: stop.sequence.wrapping_sub(1),
                command: super::FactoryCommand::Read,
            },
            None,
        ));
        assert!(session.finish(
            stop,
            Some(super::KillSwitchResponse {
                ok: true,
                kill_switch: true,
                revision: 4,
            })
        ));
        assert!(session.take_pending_refresh());
        assert!(!session.take_pending_refresh());

        let resume = session.begin(2, super::FactoryCommand::Resume(4)).unwrap();
        assert_eq!(session.request_refresh(), None);
        assert!(session.finish(
            resume,
            Some(super::KillSwitchResponse {
                ok: true,
                kill_switch: false,
                revision: 5,
            })
        ));
        assert!(session.take_pending_refresh());
        assert!(!session.take_pending_refresh());
    }
}
