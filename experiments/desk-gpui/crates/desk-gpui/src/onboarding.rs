use std::sync::atomic::Ordering;

use gpui::{
    Context, InteractiveElement, KeyDownEvent, ParentElement, Stateful, Styled, Window, div, rgb,
};

use crate::backend::BackendMsg;
use crate::settings_pane::SettingsTab;
use crate::setup_view::{SetupAction, SetupProject, SetupStep, render_onboarding};
use crate::theme::ThemePalette;
use crate::ui_components::render_modal_scrim;
use crate::{
    CenterMode, CloseWindow, DeskApp, QuitApp, ToggleTheme, begin_setup_completion, open_setup_view,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetupReturn {
    mode: CenterMode,
    settings: bool,
}

impl DeskApp {
    pub(crate) fn enter_onboarding(&mut self, reopened: bool, cx: &mut Context<Self>) {
        if self.center_mode != CenterMode::Setup {
            self.setup_return = reopened.then_some(SetupReturn {
                mode: self.center_mode,
                settings: self.settings_open,
            });
        }
        self.dismiss_settings_for_navigation(cx);
        self.setup_state.begin_onboarding(reopened);
        self.pending_setup_focus = true;
        if reopened {
            open_setup_view(&mut self.setup_state, &mut self.center_mode);
        } else {
            self.center_mode = CenterMode::Setup;
        }
        self.sync_sidebar_selection(cx);
    }

    fn close_onboarding(&mut self, cx: &mut Context<Self>) {
        let back = self.setup_return.take();
        self.center_mode = back.map_or(CenterMode::Home, |back| back.mode);
        self.sync_sidebar_selection(cx);
        if back.is_some_and(|back| back.settings) {
            self.navigate_to_settings(Some(SettingsTab::Models), cx);
        } else {
            self.schedule_workspace_focus();
        }
    }

    pub(crate) fn finish_onboarding(&mut self, start: bool) {
        if self.setup_state.completing {
            return;
        }
        self.setup_state.skipping = !start;
        let generation = self.quota_connection_generation.load(Ordering::Acquire);
        match self
            .backend
            .complete_setup(generation, self.setup_state.recovery.as_ref(), start)
        {
            Ok(()) => begin_setup_completion(&mut self.setup_state),
            Err(message) => self.setup_state.fail_save(message.to_owned()),
        }
    }

    pub(crate) fn open_finished_onboarding(&mut self, cx: &mut Context<Self>) {
        self.setup_return = None;
        self.sync_sidebar_selection(cx);
        if let Some(id) = self
            .setup_state
            .project
            .take()
            .and_then(|project| project.id)
        {
            let _ = self.backend.ui_tx.try_send(BackendMsg::SelectProject(id));
        }
    }

    pub(crate) fn add_onboarding_project(&mut self, id: String, created_path: Option<String>) {
        let known = self.projects.iter().find(|project| project.id == id);
        self.setup_state.project = Some(SetupProject {
            name: known.map_or_else(|| id.clone(), |project| project.name.clone()),
            path: created_path.unwrap_or_default(),
            id: Some(id),
        });
        self.setup_state.step = SetupStep::Project;
        self.pending_setup_focus = true;
        self.finish_onboarding(true);
    }

    pub(crate) fn navigate_onboarding(&mut self, action: SetupAction, cx: &mut Context<Self>) {
        match action {
            SetupAction::GoTo(step) => {
                self.setup_state.step = step;
                self.setup_state.existing_projects = self.projects.len();
                self.setup_scroll.set_offset(gpui::Point::default());
                self.pending_setup_focus = true;
            }
            SetupAction::AddProject => {
                let _ = self.backend.ui_tx.try_send(BackendMsg::OpenAddProjectModal);
            }
            SetupAction::Complete => self.finish_onboarding(true),
            SetupAction::Skip => self.finish_onboarding(false),
            SetupAction::Retry => self.finish_onboarding(!self.setup_state.skipping),
            SetupAction::Close => self.close_onboarding(cx),
            _ => {}
        }
    }

    fn onboarding_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        if self.non_settings_modal_open()
            || modifiers.control
            || modifiers.alt
            || modifiers.platform
        {
            return;
        }
        match event.keystroke.key.as_str() {
            "tab" if modifiers.shift => window.focus_prev(),
            "tab" => window.focus_next(),
            "escape" if self.setup_state.reopened && !self.setup_state.completing => {
                self.close_onboarding(cx);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(crate) fn render_onboarding_window(
        &mut self,
        palette: &'static ThemePalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        if std::mem::take(&mut self.pending_setup_focus) && !self.non_settings_modal_open() {
            self.setup_focus.focus(window);
        }
        let ui_tx = self.backend.ui_tx.clone();
        let mut root = div()
            .id("desk-app-root")
            .track_focus(&self.setup_focus)
            .on_key_down(cx.listener(Self::onboarding_key))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| this.toggle_theme(cx)))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|this, _: &QuitApp, _, cx| this.quit(cx)))
            .relative()
            .size_full()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .child(render_onboarding(
                &self.setup_state,
                &self.setup_scroll,
                f32::from(window.viewport_size().height),
                palette,
                move |action| {
                    let _ = ui_tx.try_send(BackendMsg::SetupUiAction(action));
                },
                None,
            ));
        if self.show_add_project_modal {
            root = root.child(render_modal_scrim(palette, self.add_project_modal.clone()));
        }
        root.children(self.render_remote_access_modals(palette, cx))
            .children(self.render_remote_attach_progress(palette))
    }
}
