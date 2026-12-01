use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use desk_protocol::{UpdateSessionRequest, realtime::ProviderLimitReachedNotice};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent, ScrollHandle, SharedString,
    Stateful, Window, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::model_picker::{
    ModelSelection, PickerModelOption, PickerProvider, clamp_effort_for_model, effort_label_ko,
    resolve_selected_model,
};
use crate::theme::{
    ThemePalette, danger_pill_colors, primary_action_style, radius, space, type_scale,
};
use crate::ui_components::{render_block_scroll_viewport, render_modal_scrim};
use crate::{
    DeskApp, is_active_turn_status, normalize_session_provider_id, resolve_session_model_patch,
};

const HANDOFF_NOTICE: &str = "전환 시 최근 대화 맥락이 새 모델에 자동으로 전달됩니다.";

struct LimitSwitchModalState {
    notice: ProviderLimitReachedNotice,
    limited_provider_name: String,
    session_title: Option<String>,
    alternatives: Vec<PickerProvider>,
    selection: ModelSelection,
    patch_gen: Option<u64>,
    error: Option<String>,
}

enum LimitSwitchChoice {
    Provider(String),
    Model(String),
    Effort(String),
}

impl LimitSwitchChoice {
    fn is_selected(&self, selection: &ModelSelection) -> bool {
        match self {
            Self::Provider(id) => selection.provider == *id,
            Self::Model(id) => selection.model.as_deref() == Some(id),
            Self::Effort(id) => selection.effort.as_deref() == Some(id),
        }
    }

    fn element_id(&self) -> SharedString {
        match self {
            Self::Provider(id) => format!("limit-switch-provider-{id}"),
            Self::Model(id) => format!("limit-switch-model-{id}"),
            Self::Effort(id) => format!("limit-switch-effort-{id}"),
        }
        .into()
    }
}

fn same_provider(first: &str, second: &str) -> bool {
    normalize_session_provider_id(first).eq_ignore_ascii_case(normalize_session_provider_id(second))
}

fn is_live_alternative(provider: &PickerProvider, limited: &str) -> bool {
    !same_provider(&provider.id, limited)
        && provider.discovery_status.as_deref() == Some("live")
        && !provider.models.is_empty()
}

fn selection_for_model(
    provider: &PickerProvider,
    model: &PickerModelOption,
    effort: Option<&str>,
) -> ModelSelection {
    ModelSelection {
        provider: provider.id.clone(),
        model: Some(model.id.clone()),
        effort: clamp_effort_for_model(provider, Some(&model.id), effort),
    }
}

impl LimitSwitchModalState {
    fn new(
        notice: ProviderLimitReachedNotice,
        enabled_providers: &[PickerProvider],
    ) -> Option<Self> {
        let alternatives: Vec<_> = enabled_providers
            .iter()
            .filter(|provider| is_live_alternative(provider, &notice.provider))
            .cloned()
            .collect();
        let provider = alternatives.first()?;
        let model = resolve_selected_model(provider, None)?;
        let selection = selection_for_model(provider, model, None);
        let limited_provider_name = enabled_providers
            .iter()
            .find(|provider| same_provider(&provider.id, &notice.provider))
            .map(|provider| provider.display_name.clone())
            .unwrap_or_else(|| notice.provider.clone());
        Some(Self {
            notice,
            limited_provider_name,
            session_title: None,
            alternatives,
            selection,
            patch_gen: None,
            error: None,
        })
    }

    fn selected_provider(&self) -> Option<&PickerProvider> {
        self.alternatives
            .iter()
            .find(|provider| provider.id == self.selection.provider)
    }

    fn select(&mut self, choice: &LimitSwitchChoice) -> bool {
        if self.patch_gen.is_some() || choice.is_selected(&self.selection) {
            return false;
        }
        let Some(selection) = self.selection_for(choice) else {
            return false;
        };
        self.selection = selection;
        true
    }

    fn selection_for(&self, choice: &LimitSwitchChoice) -> Option<ModelSelection> {
        match choice {
            LimitSwitchChoice::Provider(id) => {
                let provider = self
                    .alternatives
                    .iter()
                    .find(|provider| provider.id == *id)?;
                let model = resolve_selected_model(provider, None)?;
                Some(selection_for_model(provider, model, None))
            }
            LimitSwitchChoice::Model(id) => {
                let provider = self.selected_provider()?;
                let model = provider.models.iter().find(|model| model.id == *id)?;
                Some(selection_for_model(
                    provider,
                    model,
                    self.selection.effort.as_deref(),
                ))
            }
            LimitSwitchChoice::Effort(effort) => {
                let provider = self.selected_provider()?;
                let model = resolve_selected_model(provider, self.selection.model.as_deref())?;
                let selection = selection_for_model(provider, model, Some(effort));
                (selection.effort.as_deref() == Some(effort)).then_some(selection)
            }
        }
    }

    fn matches_patch(&self, session_id: &str, patch_gen: u64) -> bool {
        self.notice.session_id == session_id && self.patch_gen == Some(patch_gen)
    }

    fn selection_is_available(&self, providers: &[PickerProvider]) -> bool {
        providers.iter().any(|provider| {
            provider.id == self.selection.provider
                && is_live_alternative(provider, &self.notice.provider)
                && provider
                    .models
                    .iter()
                    .any(|model| self.selection.model.as_deref() == Some(&model.id))
                && clamp_effort_for_model(
                    provider,
                    self.selection.model.as_deref(),
                    self.selection.effort.as_deref(),
                ) == self.selection.effort
        })
    }
}

pub struct LimitSwitchModal {
    connection: u64,
    notice_revision: u64,
    state: Option<LimitSwitchModalState>,
    pending_notices: VecDeque<ProviderLimitReachedNotice>,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    pending_focus: bool,
    scroll: ScrollHandle,
}

impl LimitSwitchModal {
    pub fn new(cx: &mut Context<DeskApp>) -> Self {
        Self {
            connection: 0,
            notice_revision: 0,
            state: None,
            pending_notices: VecDeque::new(),
            focus: cx.focus_handle(),
            previous_focus: None,
            pending_focus: false,
            scroll: ScrollHandle::new(),
        }
    }

    fn update_focus(&mut self, window: &mut Window, cx: &mut Context<DeskApp>) {
        if self.state.is_none() {
            if let Some(previous_focus) = self.previous_focus.take() {
                previous_focus.focus(window);
            }
        } else if std::mem::take(&mut self.pending_focus) && !self.focus.is_focused(window) {
            self.previous_focus = window.focused(cx);
            self.focus.focus(window);
        }
    }
}

fn queue_latest_notice(queue: &mut VecDeque<ProviderLimitReachedNotice>, notice: ProviderLimitReachedNotice) {
    if let Some(queued) = queue.iter_mut().find(|queued| queued.session_id == notice.session_id) {
        *queued = notice;
    } else {
        queue.push_back(notice);
    }
}

impl DeskApp {
    pub(crate) fn open_limit_switch(
        &mut self,
        connection: u64,
        notice: ProviderLimitReachedNotice,
        cx: &mut Context<Self>,
    ) {
        self.limit_switch_modal.connection = connection;
        if let Some(state) = self.limit_switch_modal.state.as_ref() {
            if state.notice == notice { return; }
            if state.notice.session_id == notice.session_id && state.patch_gen.is_none() {
                self.limit_switch_modal.state = None;
                self.show_limit_switch(notice, cx);
                self.show_next_limit_switch(cx);
                cx.notify();
            } else {
                queue_latest_notice(&mut self.limit_switch_modal.pending_notices, notice);
            }
            return;
        }
        self.show_limit_switch(notice, cx);
    }

    fn show_limit_switch(&mut self, notice: ProviderLimitReachedNotice, cx: &mut Context<Self>) {
        if self
            .sessions_meta
            .get(&notice.session_id)
            .is_some_and(|session| !same_provider(&session.provider, &notice.provider))
        {
            return;
        }
        let Some(mut state) = LimitSwitchModalState::new(notice, &self.enabled_picker_providers())
        else {
            return;
        };
        state.session_title = self
            .projects
            .iter()
            .flat_map(|project| &project.tasks)
            .find(|task| task.session_id.as_deref() == Some(&state.notice.session_id))
            .map(|task| task.title.clone())
            .or_else(|| (state.notice.role == "orchestrator").then(|| "홈 대화".into()));
        self.limit_switch_modal.notice_revision += 1;
        self.limit_switch_modal.state = Some(state);
        self.limit_switch_modal.pending_focus = true;
        self.limit_switch_modal.scroll = ScrollHandle::new();
        cx.notify();
    }

    fn close_limit_switch(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.limit_switch_modal.state.as_mut() else {
            return;
        };
        if state.patch_gen.is_some() {
            return;
        }
        self.limit_switch_modal.state = None;
        self.show_next_limit_switch(cx);
        cx.notify();
    }

    fn show_next_limit_switch(&mut self, cx: &mut Context<Self>) {
        while self.limit_switch_modal.state.is_none() {
            let Some(notice) = self.limit_switch_modal.pending_notices.pop_front() else {
                return;
            };
            self.show_limit_switch(notice, cx);
        }
    }

    fn confirm_limit_switch(&mut self, connection: u64, revision: u64, cx: &mut Context<Self>) {
        if self.limit_switch_modal.connection != connection || self.limit_switch_modal.notice_revision != revision {
            return;
        }
        let enabled_providers = self.enabled_picker_providers();
        let Some(state) = self.limit_switch_modal.state.as_mut() else {
            return;
        };
        if self.limit_switch_modal.pending_notices.iter().any(|notice| notice.session_id == state.notice.session_id) && state.patch_gen.is_none() {
            self.limit_switch_modal.state = None;
            self.show_next_limit_switch(cx);
            cx.notify();
            return;
        }
        if state.patch_gen.is_some() {
            return;
        }

        let session_id = &state.notice.session_id;
        let current_provider = self
            .sessions_meta
            .get(session_id)
            .map(|session| session.provider.as_str());
        if current_provider.is_some_and(|provider| !same_provider(provider, &state.notice.provider))
        {
            state.error = Some("이미 이 대화의 프로바이더가 변경됐습니다.".into());
            cx.notify();
            return;
        }
        if !state.selection_is_available(&enabled_providers) {
            state.error = Some("선택한 모델을 지금 사용할 수 없습니다.".into());
            cx.notify();
            return;
        }

        let mut pending = self
            .pending_session_model_patches
            .lock()
            .expect("pending_model_patches");
        if pending.contains_key(session_id) {
            state.error =
                Some("이 대화의 모델을 변경 중입니다. 잠시 후 다시 시도해 주세요.".into());
            cx.notify();
            return;
        }
        let patch_gen = self.session_model_patch_gen.fetch_add(1, Ordering::Relaxed) + 1;
        pending.insert(session_id.clone(), (patch_gen, state.selection.clone()));
        drop(pending);

        let (provider, account_id) = resolve_session_model_patch(
            Some(&state.notice.provider),
            &state.selection,
            &self
                .provider_accounts_slot
                .lock()
                .expect("provider_accounts"),
        );
        state.patch_gen = Some(patch_gen);
        state.error = None;
        self.backend.update_session_model(
            connection,
            session_id.clone(),
            patch_gen,
            UpdateSessionRequest {
                provider,
                model: Some(state.selection.model.clone()),
                effort: Some(state.selection.effort.clone()),
                account_id,
            },
            Some(state.notice.provider.clone()),
        );
        cx.notify();
    }

    pub(crate) fn resolve_limit_switch_patch(
        &mut self,
        patch: &crate::ConfirmedSessionModelPatch<'_>,
        matched: bool,
        idle: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.limit_switch_modal.state.as_mut() else {
            return false;
        };
        if !state.matches_patch(patch.session_id, patch.patch_gen) {
            return false;
        }
        if !matched
            || !same_provider(patch.provider, &state.selection.provider)
            || patch.model != state.selection.model
            || patch.effort != state.selection.effort
        {
            state.patch_gen = None;
            state.error = Some("선택한 모델로 전환을 확인할 수 없습니다.".into());
            cx.notify();
            return true;
        }
        let state = self
            .limit_switch_modal
            .state
            .take()
            .expect("matching switch");
        if self.limit_switch_modal.pending_notices.iter().any(|notice| notice.session_id == state.notice.session_id) {
            self.action_notice = Some(("새 한도 알림이 도착해 이전 요청은 다시 보내지 않았습니다.".into(), true));
        } else if idle
            && !self
                .sessions_meta
                .get(patch.session_id)
                .is_some_and(|session| is_active_turn_status(&session.status))
        {
            self.backend
                .send_message(self.limit_switch_modal.connection, state.notice.session_id, state.notice.last_prompt);
        } else {
            self.action_notice = Some((
                "모델을 전환했습니다. 이 대화에서 다른 응답을 처리 중입니다.".into(),
                true,
            ));
        }
        self.show_next_limit_switch(cx);
        cx.notify();
        true
    }

    pub(crate) fn fail_limit_switch_patch(
        &mut self,
        session_id: &str,
        patch_gen: u64,
        message: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.limit_switch_modal.state.as_mut() else {
            return false;
        };
        if !state.matches_patch(session_id, patch_gen) {
            return false;
        }
        state.patch_gen = None;
        state.error = Some(message.to_string());
        cx.notify();
        true
    }

    pub(crate) fn render_limit_switch_modal(
        &mut self,
        palette: &'static ThemePalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.limit_switch_modal.update_focus(window, cx);
        let state = self.limit_switch_modal.state.as_ref()?;
        let connection = self.limit_switch_modal.connection;
        let revision = self.limit_switch_modal.notice_revision;
        let enabled = state.patch_gen.is_none();
        let (action_bg, action_fg) = primary_action_style(palette, enabled);
        let dialog = div()
            .id("limit-switch-dialog")
            .track_focus(&self.limit_switch_modal.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_limit_switch(cx);
                    cx.stop_propagation();
                }
            }))
            .w_full()
            .max_w(px(480.0))
            .max_h_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .p(px(space::S6U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_2())
            .child(self.render_limit_switch_body(state, palette, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_shrink_0()
                    .justify_end()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("limit-switch-close")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S4U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(if enabled { palette.fg2 } else { palette.fg4 }))
                            .bg(rgb(palette.s2))
                            .when(enabled, |button| {
                                button
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(palette.s3)))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.close_limit_switch(cx)),
                                    )
                            })
                            .child("닫기"),
                    )
                    .child(
                        div()
                            .id("limit-switch-confirm")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S4U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .bg(action_bg)
                            .when(enabled, |button| {
                                button.cursor_pointer().on_click(
                                    cx.listener(move |this, _, _, cx| this.confirm_limit_switch(connection, revision, cx)),
                                )
                            })
                            .child(if enabled {
                                "전환 후 계속"
                            } else {
                                "전환 중…"
                            }),
                    ),
            );

        Some(render_modal_scrim(palette, dialog).into_any_element())
    }

    fn render_limit_switch_body(
        &self,
        state: &LimitSwitchModalState,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let body = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(space::S2U))
                    .child(
                        div().flex_shrink_0().child(icon_svg(
                            IconName::Alert,
                            type_scale::H2,
                            rgb(palette.ember).into(),
                        )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::H2))
                            .line_height(px(type_scale::LH_H2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("{} 사용 한도 도달", state.limited_provider_name)),
                    ),
            )
            .when_some(state.session_title.as_ref(), |body, title| {
                body.child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg3))
                        .child(title.clone()),
                )
            })
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .line_height(px(type_scale::LH_BODY))
                    .text_color(rgb(palette.fg2))
                    .child(state.notice.message.clone()),
            )
            .when_some(state.notice.resets_at.as_ref(), |body, reset| {
                body.child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg3))
                        .child(format!("한도 초기화 예정 · {reset}")),
                )
            })
            .child(Self::render_limit_switch_providers(state, palette, cx))
            .when_some(state.selected_provider(), |body, provider| {
                body.child(Self::render_limit_switch_models(
                    state, provider, palette, cx,
                ))
                .children(Self::render_limit_switch_efforts(
                    state, provider, palette, cx,
                ))
            })
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg3))
                    .child(HANDOFF_NOTICE),
            )
            .when_some(state.error.as_ref(), |body, error| {
                body.child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(danger_pill_colors(palette).0)
                        .child(error.clone()),
                )
            });
        render_block_scroll_viewport("limit-switch-body", &self.limit_switch_modal.scroll, body)
    }

    fn render_limit_switch_providers(
        state: &LimitSwitchModalState,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1U))
            .children(state.alternatives.iter().map(|provider| {
                Self::render_limit_switch_choice(
                    state,
                    LimitSwitchChoice::Provider(provider.id.clone()),
                    provider.display_name.clone(),
                    palette,
                    cx,
                )
            }))
    }

    fn render_limit_switch_models(
        state: &LimitSwitchModalState,
        provider: &PickerProvider,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .children(provider.models.iter().map(|model| {
                Self::render_limit_switch_choice(
                    state,
                    LimitSwitchChoice::Model(model.id.clone()),
                    model.label.clone(),
                    palette,
                    cx,
                )
                .w_full()
                .min_w_0()
                .when_some(
                    model.description.as_ref().or(model.resolved_id.as_ref()),
                    |row, description| {
                        row.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(if state.patch_gen.is_some() {
                                    palette.fg4
                                } else {
                                    palette.fg3
                                }))
                                .child(description.clone()),
                        )
                    },
                )
            }))
    }

    fn render_limit_switch_efforts(
        state: &LimitSwitchModalState,
        provider: &PickerProvider,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let model = resolve_selected_model(provider, state.selection.model.as_deref())?;
        if !provider.supports_effort || model.efforts.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg3))
                        .child("추론 강도"),
                )
                .child(div().flex().flex_wrap().gap(px(space::S1U)).children(
                    model.efforts.iter().map(|effort| {
                        Self::render_limit_switch_choice(
                            state,
                            LimitSwitchChoice::Effort(effort.clone()),
                            effort_label_ko(effort),
                            palette,
                            cx,
                        )
                    }),
                )),
        )
    }

    fn render_limit_switch_choice(
        state: &LimitSwitchModalState,
        choice: LimitSwitchChoice,
        label: String,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = choice.is_selected(&state.selection);
        let enabled = state.patch_gen.is_none();
        let (background, border) = if selected {
            (
                palette.tint_bg(palette.ember),
                palette.tint_border(palette.ember),
            )
        } else {
            (rgb(palette.s2), rgba(palette.line))
        };
        div()
            .id(choice.element_id())
            .min_w_0()
            .max_w_full()
            .px(px(space::S2U))
            .py(px(space::S1U))
            .rounded(px(radius::SM))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(rgb(if enabled { palette.fg } else { palette.fg4 }))
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(state) = this.limit_switch_modal.state.as_mut()
                            && state.select(&choice)
                        {
                            cx.notify();
                        }
                    }))
            })
            .when(enabled && !selected, |button| {
                button.hover(|style| style.bg(rgb(palette.s3)))
            })
            .child(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;

    fn notice() -> ProviderLimitReachedNotice {
        ProviderLimitReachedNotice {
            session_id: "session-1".into(),
            project_id: None,
            provider: "primary".into(),
            model: None,
            role: "agent".into(),
            message: "사용 한도에 도달했습니다.".into(),
            resets_at: None,
            last_prompt: "이어서 진행해 주세요.".into(),
        }
    }

    fn provider(id: &str, status: &str) -> PickerProvider {
        let model = |id: &str, is_default| PickerModelOption {
            id: id.into(),
            label: id.into(),
            resolved_id: None,
            description: None,
            efforts: vec!["low".into(), "high".into()],
            default_effort: Some("high".into()),
            is_default,
        };
        PickerProvider {
            id: id.into(),
            display_name: format!("Provider {id}"),
            supports_effort: true,
            discovery_status: Some(status.into()),
            discovery_error: None,
            models: vec![model("first", false), model("default", true)],
        }
    }

    #[test]
    fn a_newer_notice_replaces_only_its_sessions_queued_retry() {
        let mut queue = VecDeque::new();
        let other = ProviderLimitReachedNotice { session_id: "other".into(), ..notice() };
        queue_latest_notice(&mut queue, notice());
        queue_latest_notice(&mut queue, other.clone());
        let latest = ProviderLimitReachedNotice { last_prompt: "new prompt".into(), ..notice() };
        queue_latest_notice(&mut queue, latest.clone());
        assert_eq!(queue.into_iter().collect::<Vec<_>>(), [latest, other]);
    }

    #[test]
    fn selects_first_live_alternative_default_model_and_effort() {
        let providers = [
            provider("primary", "live"),
            provider("waiting", "pending"),
            PickerProvider {
                models: vec![],
                ..provider("empty", "live")
            },
            provider("alternative", "live"),
            provider("another", "live"),
        ];
        let state = LimitSwitchModalState::new(notice(), &providers).unwrap();
        assert_eq!(state.limited_provider_name, "Provider primary");
        assert_eq!(state.alternatives, providers[3..]);
        assert_eq!(
            state.selection,
            ModelSelection {
                provider: "alternative".into(),
                model: Some("default".into()),
                effort: Some("high".into()),
            }
        );
        assert!(state.selection_is_available(&providers));
        assert!(!state.selection_is_available(&providers[..3]));
        assert!(LimitSwitchModalState::new(notice(), &providers[..3]).is_none());
    }

    #[test]
    fn provider_tabs_select_the_default_model_or_first_model_and_clamp_effort() {
        let mut with_default = provider("with-default", "live");
        with_default.models[1].efforts = vec!["low".into(), "medium".into()];
        let mut without_default = provider("without-default", "live");
        without_default.models[1].is_default = false;
        without_default.supports_effort = false;
        let mut state = LimitSwitchModalState::new(
            notice(),
            &[
                provider("alternative", "live"),
                with_default,
                without_default,
            ],
        )
        .unwrap();

        assert!(state.select(&LimitSwitchChoice::Provider("with-default".into())));
        assert_eq!(state.selection.provider, "with-default");
        assert_eq!(state.selection.model.as_deref(), Some("default"));
        assert_eq!(state.selection.effort.as_deref(), Some("medium"));

        assert!(state.select(&LimitSwitchChoice::Provider("without-default".into())));
        assert_eq!(state.selection.provider, "without-default");
        assert_eq!(state.selection.model.as_deref(), Some("first"));
        assert_eq!(state.selection.effort, None);
        assert!(!state.select(&LimitSwitchChoice::Effort("low".into())));
        assert!(!state.select(&LimitSwitchChoice::Provider("primary".into())));
    }

    #[test]
    fn inline_model_and_effort_choices_preserve_supported_effort_and_clamp_others() {
        let mut alternative = provider("alternative", "live");
        alternative.models[0].efforts = vec!["low".into(), "medium".into()];
        alternative.models[0].default_effort = Some("medium".into());
        let mut state = LimitSwitchModalState::new(notice(), &[alternative]).unwrap();

        assert!(state.select(&LimitSwitchChoice::Model("first".into())));
        assert_eq!(state.selection.model.as_deref(), Some("first"));
        assert_eq!(state.selection.effort.as_deref(), Some("medium"));
        assert!(!state.select(&LimitSwitchChoice::Effort("high".into())));
        assert!(!state.select(&LimitSwitchChoice::Model("missing".into())));
        assert_eq!(state.selection.model.as_deref(), Some("first"));
        assert_eq!(state.selection.effort.as_deref(), Some("medium"));

        assert!(state.select(&LimitSwitchChoice::Effort("low".into())));
        assert_eq!(state.selection.model.as_deref(), Some("first"));
        assert_eq!(state.selection.effort.as_deref(), Some("low"));
        assert!(!state.select(&LimitSwitchChoice::Provider("alternative".into())));
        assert!(state.select(&LimitSwitchChoice::Model("default".into())));
        assert_eq!(state.selection.model.as_deref(), Some("default"));
        assert_eq!(state.selection.effort.as_deref(), Some("low"));
        assert_eq!(state.selection.provider, "alternative");
    }

    #[test]
    fn inline_choices_stay_disabled_until_the_patch_finishes() {
        let mut state = LimitSwitchModalState::new(
            notice(),
            &[provider("alternative", "live"), provider("another", "live")],
        )
        .unwrap();
        let before = state.selection.clone();
        let effort = LimitSwitchChoice::Effort("low".into());
        state.patch_gen = Some(2);

        assert!(!state.select(&LimitSwitchChoice::Provider("another".into())));
        assert!(!state.select(&LimitSwitchChoice::Model("first".into())));
        assert!(!state.select(&effort));
        assert_eq!(state.selection, before);

        state.patch_gen = None;
        assert!(state.select(&effort));
        assert_eq!(state.selection.effort.as_deref(), Some("low"));
    }

    #[test]
    fn correlates_retry_with_confirmed_session_and_patch_generation() {
        let mut state =
            LimitSwitchModalState::new(notice(), &[provider("alternative", "live")]).unwrap();
        assert!(!state.matches_patch("session-1", 1));
        state.patch_gen = Some(2);
        assert!(!state.matches_patch("session-1", 1));
        assert!(!state.matches_patch("session-2", 2));
        assert!(state.matches_patch("session-1", 2));
    }

    #[test]
    fn modal_uses_shared_dark_and_light_tokens_and_own_copy() {
        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        let light = ThemePalette::for_mode(ThemeMode::Light);
        assert_ne!(dark.s1, light.s1);
        assert_ne!(dark.fg, light.fg);
        for palette in [dark, light] {
            assert_eq!(
                primary_action_style(palette, true),
                (rgb(palette.action_bg), rgb(palette.action_fg))
            );
            assert_eq!(
                primary_action_style(palette, false),
                (rgb(palette.s2), rgb(palette.fg4))
            );
        }
        let source = include_str!("limit_switch_modal.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        assert!(source.contains("render_modal_scrim(palette, dialog)"));
        assert!(source.contains("primary_action_style(palette, enabled)"));
        assert!(source.contains("palette.tint_bg(palette.ember)"));
        assert!(source.contains("palette.tint_border(palette.ember)"));
        assert!(!source.contains("0x"));
        let source = source.to_ascii_lowercase();
        for [prefix, suffix] in [["or", "ca"], ["open", "bot"], ["code", "den"], ["e", "go"]] {
            let name = format!("{prefix}{suffix}");
            assert!(
                !source
                    .split(|ch: char| !ch.is_alphanumeric())
                    .any(|word| word == name)
            );
        }
    }

    #[test]
    fn picker_controls_share_the_modal_body_scroll_viewport() {
        let source = include_str!("limit_switch_modal.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        let (_, body) = source.split_once("fn render_limit_switch_body(").unwrap();
        let (body, _) = body
            .split_once("fn render_limit_switch_providers(")
            .unwrap();
        let (_, picker) = body.split_once("let body = div()").unwrap();
        let (controls, _) = picker.split_once("render_block_scroll_viewport(").unwrap();
        for control in ["providers", "models", "efforts"] {
            assert!(controls.contains(&format!("Self::render_limit_switch_{control}(")));
        }
        assert_eq!(source.matches("render_block_scroll_viewport(").count(), 1);
        assert!(!source.contains(".overflow_"));
    }
}
