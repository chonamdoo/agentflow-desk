use gpui::{
    App, Context, Div, FocusHandle, InteractiveElement, KeyDownEvent, Stateful,
    StatefulInteractiveElement, Styled, Window, rgb,
};

use crate::theme::ThemePalette;
use crate::{CenterMode, DeskApp};

pub(crate) struct AddProjectEntry {
    pub(crate) empty_screen: FocusHandle,
    pub(crate) empty_button: FocusHandle,
    pub(crate) return_to: Option<FocusHandle>,
    on_empty_screen: bool,
}

impl AddProjectEntry {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            empty_screen: cx.focus_handle(),
            empty_button: add_button_focus(cx),
            return_to: None,
            on_empty_screen: false,
        }
    }
}

pub(crate) fn add_button_focus(cx: &App) -> FocusHandle {
    cx.focus_handle().tab_stop(true)
}

pub(crate) fn add_project_button(
    button: Stateful<Div>,
    focus: &FocusHandle,
    palette: &'static ThemePalette,
    open: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let pressed = focus.clone();
    button
        .track_focus(focus)
        .focus(|s| s.border_color(rgb(palette.ring)))
        .on_key_down(|event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
            }
        })
        .on_click(move |_, window, cx| {
            pressed.focus(window);
            open(window, cx);
        })
}

impl DeskApp {
    fn empty_screen_takes_keys(&self) -> bool {
        self.center_mode == CenterMode::WorkspaceEmpty && !self.root_modal_open()
    }

    pub(crate) fn hold_focus_on_empty_screen(
        &mut self,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        if self.empty_screen_takes_keys() {
            self.add_project_entry.empty_screen.focus(window);
        }
    }

    pub(crate) fn tab_from_target_bar(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = event.keystroke.modifiers;
        if event.keystroke.key != "tab"
            || held.control
            || held.alt
            || held.platform
            || self.root_modal_open()
            || self.open_subscription.is_some()
        {
            return;
        }
        if held.shift {
            window.focus_prev();
        } else {
            window.focus_next();
        }
        cx.stop_propagation();
    }

    fn sidebar_has_focus(&self, window: &Window, cx: &App) -> bool {
        let sidebar = self.task_pane.read(cx);
        sidebar.focus_handle.contains_focused(window, cx)
    }

    pub(crate) fn tab_reaches_add_project(&self, window: &Window, cx: &App) -> bool {
        self.center_mode == CenterMode::WorkspaceEmpty || self.sidebar_has_focus(window, cx)
    }

    pub(crate) fn settle_add_project_focus(&mut self, window: &mut Window, cx: &App) {
        let on_empty_screen = self.empty_screen_takes_keys();
        if on_empty_screen
            && !self.add_project_entry.on_empty_screen
            && !self.sidebar_has_focus(window, cx)
        {
            self.add_project_entry.empty_screen.focus(window);
        }
        self.add_project_entry.on_empty_screen = on_empty_screen;
        if self.pending_add_project_focus {
            self.pending_add_project_focus = false;
            self.add_project_entry.return_to = [
                &self.task_pane.read(cx).add_project_focus,
                &self.add_project_entry.empty_button,
            ]
            .into_iter()
            .find(|button| button.is_focused(window))
            .cloned();
            self.add_project_modal.read(cx).focus(window);
        }
        if self.show_add_project_modal {
            return;
        }
        if let Some(button) = self.add_project_entry.return_to.take() {
            let shown = if button == self.add_project_entry.empty_button {
                self.center_mode == CenterMode::WorkspaceEmpty
            } else {
                self.center_mode != CenterMode::Settings
                    && self.workspace_rail_width(f32::from(window.viewport_size().width)) > 0.
            };
            if shown {
                button.focus(window);
            } else {
                self.schedule_workspace_focus();
            }
        }
    }
}
