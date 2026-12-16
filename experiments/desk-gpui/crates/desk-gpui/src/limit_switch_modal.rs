use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use desk_protocol::{ProviderRegistry, UpdateSessionRequest, realtime::ProviderLimitReachedNotice};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, KeyDownEvent, ScrollHandle,
    SharedString, Stateful, Window, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::model_picker::{
    ModelSelection, PickerModelOption, PickerProvider, clamp_effort_for_model, effort_label_ko,
    resolve_selected_model,
};
use crate::theme::{
    ThemePalette, danger_pill_colors, modal_layout, primary_action_style, radius, space, type_scale,
};
use crate::ui_components::{render_block_scroll_viewport, render_modal_scrim};
use crate::{
    DeskApp, is_active_turn_status, normalize_session_provider_id, resolve_session_model_patch,
};

const HANDOFF_NOTICE: &str = "전환 시 최근 대화 맥락이 새 모델에 자동으로 전달됩니다.";

pub(crate) struct LimitSwitchModalState {
    registry: ProviderRegistry,
    notice: ProviderLimitReachedNotice,
    limited_provider_name: String,
    pub(crate) session_title: Option<String>,
    alternatives: Vec<PickerProvider>,
    selection: ModelSelection,
    pub(crate) patch_gen: Option<u64>,
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
pub(crate) enum LimitSwitchChoice {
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

fn same_provider(registry: &ProviderRegistry, first: &str, second: &str) -> bool {
    normalize_session_provider_id(registry, first)
        .eq_ignore_ascii_case(&normalize_session_provider_id(registry, second))
}

fn is_live_alternative(
    registry: &ProviderRegistry,
    provider: &PickerProvider,
    limited: &str,
) -> bool {
    !same_provider(registry, &provider.id, limited)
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
    pub(crate) fn new(
        registry: ProviderRegistry,
        notice: ProviderLimitReachedNotice,
        enabled_providers: &[PickerProvider],
    ) -> Option<Self> {
        let alternatives: Vec<_> = enabled_providers
            .iter()
            .filter(|provider| is_live_alternative(&registry, provider, &notice.provider))
            .cloned()
            .collect();
        let provider = alternatives.first()?;
        let model = resolve_selected_model(provider, None)?;
        let selection = selection_for_model(provider, model, None);
        let limited_provider_name = enabled_providers
            .iter()
            .find(|provider| same_provider(&registry, &provider.id, &notice.provider))
            .map(|provider| provider.display_name.clone())
            .unwrap_or_else(|| notice.provider.clone());
        Some(Self {
            registry,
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
                && is_live_alternative(&self.registry, provider, &self.notice.provider)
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

#[derive(Default)]
struct LimitSwitchInbox {
    active: Option<LimitSwitchModalState>,
    pending: VecDeque<ProviderLimitReachedNotice>,
    revision: u64,
}

enum LimitSwitchReply {
    Ignored,
    Failed,
    Superseded,
    Confirmed(ProviderLimitReachedNotice),
}

impl LimitSwitchInbox {
    fn receive(
        &mut self,
        notice: ProviderLimitReachedNotice,
    ) -> Option<ProviderLimitReachedNotice> {
        if let Some(queued) = self
            .pending
            .iter_mut()
            .find(|queued| queued.session_id == notice.session_id)
        {
            *queued = notice;
            return None;
        }
        let Some(active) = &self.active else {
            return Some(notice);
        };
        if active.notice == notice {
            return None;
        }
        if active.notice.session_id == notice.session_id && active.patch_gen.is_none() {
            self.active = None;
            return Some(notice);
        }
        self.pending.push_back(notice);
        None
    }

    fn present(&mut self, state: LimitSwitchModalState) {
        self.revision += 1;
        self.active = Some(state);
    }

    fn next(&mut self) -> Option<ProviderLimitReachedNotice> {
        if self.active.is_some() {
            return None;
        }
        self.pending.pop_front()
    }

    fn editable(&mut self, revision: u64) -> Option<&mut LimitSwitchModalState> {
        self.active
            .as_mut()
            .filter(|state| self.revision == revision && state.patch_gen.is_none())
    }

    fn dismiss(&mut self, revision: u64) -> bool {
        if self.editable(revision).is_none() {
            return false;
        }
        self.active = None;
        true
    }

    fn fail_patch(&mut self, session_id: &str, patch_gen: u64, message: &str) -> bool {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|state| state.matches_patch(session_id, patch_gen))
        else {
            return false;
        };
        if self
            .pending
            .iter()
            .any(|notice| notice.session_id == session_id)
        {
            self.active = None;
        } else {
            active.patch_gen = None;
            active.error = Some(message.into());
        }
        true
    }

    fn resolve_patch(
        &mut self,
        patch: &crate::ConfirmedSessionModelPatch<'_>,
        matched: bool,
    ) -> LimitSwitchReply {
        let Some(state) = self
            .active
            .as_ref()
            .filter(|state| state.matches_patch(patch.session_id, patch.patch_gen))
        else {
            return LimitSwitchReply::Ignored;
        };
        if !matched
            || !same_provider(&state.registry, patch.provider, &state.selection.provider)
            || patch.model != state.selection.model
            || patch.effort != state.selection.effort
        {
            self.fail_patch(
                patch.session_id,
                patch.patch_gen,
                "선택한 모델로 전환을 확인할 수 없습니다.",
            );
            return LimitSwitchReply::Failed;
        }
        let state = self.active.take().expect("matching switch");
        if self
            .pending
            .iter()
            .any(|notice| notice.session_id == patch.session_id)
        {
            LimitSwitchReply::Superseded
        } else {
            LimitSwitchReply::Confirmed(state.notice)
        }
    }
}

pub struct LimitSwitchModal {
    connection: u64,
    inbox: LimitSwitchInbox,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    pending_focus: bool,
    scroll: ScrollHandle,
}

impl LimitSwitchModal {
    pub(crate) fn is_open(&self) -> bool {
        self.inbox.active.is_some()
    }

    pub fn new(cx: &mut Context<DeskApp>) -> Self {
        Self {
            connection: 0,
            inbox: LimitSwitchInbox::default(),
            focus: cx.focus_handle(),
            previous_focus: None,
            pending_focus: false,
            scroll: ScrollHandle::new(),
        }
    }

    fn update_focus(&mut self, window: &mut Window, cx: &mut Context<DeskApp>) {
        if self.inbox.active.is_none() {
            if let Some(previous_focus) = self.previous_focus.take() {
                previous_focus.focus(window);
            }
        } else if std::mem::take(&mut self.pending_focus) && !self.focus.is_focused(window) {
            self.previous_focus = window.focused(cx);
            self.focus.focus(window);
        }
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
        if let Some(notice) = self.limit_switch_modal.inbox.receive(notice) {
            self.show_limit_switch(notice, cx);
            self.show_next_limit_switch(cx);
            cx.notify();
        }
    }

    fn show_limit_switch(&mut self, notice: ProviderLimitReachedNotice, cx: &mut Context<Self>) {
        if self
            .sessions_meta
            .get(&notice.session_id)
            .is_some_and(|session| {
                !same_provider(&self.provider_registry, &session.provider, &notice.provider)
            })
        {
            return;
        }
        let Some(mut state) = LimitSwitchModalState::new(
            self.provider_registry.clone(),
            notice,
            &self.enabled_picker_providers(),
        ) else {
            return;
        };
        state.session_title = self
            .projects
            .iter()
            .flat_map(|project| &project.tasks)
            .find(|task| task.session_id.as_deref() == Some(&state.notice.session_id))
            .map(|task| task.title.clone())
            .or_else(|| (state.notice.role == "orchestrator").then(|| "홈 대화".into()));
        self.limit_switch_modal.inbox.present(state);
        self.limit_switch_modal.pending_focus = true;
        self.limit_switch_modal.scroll = ScrollHandle::new();
        cx.notify();
    }

    fn close_limit_switch(&mut self, connection: u64, revision: u64, cx: &mut Context<Self>) {
        if self.limit_switch_modal.connection != connection
            || !self.limit_switch_modal.inbox.dismiss(revision)
        {
            return;
        }
        self.show_next_limit_switch(cx);
        cx.notify();
    }

    fn show_next_limit_switch(&mut self, cx: &mut Context<Self>) {
        while let Some(notice) = self.limit_switch_modal.inbox.next() {
            self.show_limit_switch(notice, cx);
        }
    }

    fn confirm_limit_switch(&mut self, connection: u64, revision: u64, cx: &mut Context<Self>) {
        if self.limit_switch_modal.connection != connection {
            return;
        }
        let enabled_providers = self.enabled_picker_providers();
        let Some(state) = self.limit_switch_modal.inbox.editable(revision) else {
            return;
        };

        let session_id = &state.notice.session_id;
        let current_provider = self
            .sessions_meta
            .get(session_id)
            .map(|session| session.provider.as_str());
        if current_provider.is_some_and(|provider| {
            !same_provider(&self.provider_registry, provider, &state.notice.provider)
        }) {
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
            &self.provider_registry,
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
                ..Default::default()
            },
            Some(state.notice.provider.clone()),
            self.provider_registry.clone(),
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
        match self.limit_switch_modal.inbox.resolve_patch(patch, matched) {
            LimitSwitchReply::Ignored => return false,
            LimitSwitchReply::Failed => {}
            LimitSwitchReply::Superseded => {
                self.action_notice = Some((
                    "새 한도 알림이 도착해 이전 요청은 다시 보내지 않았습니다.".into(),
                    true,
                ));
            }
            LimitSwitchReply::Confirmed(notice) => {
                if idle
                    && !self
                        .sessions_meta
                        .get(patch.session_id)
                        .is_some_and(|session| is_active_turn_status(&session.status))
                {
                    let connection = self.limit_switch_modal.connection;
                    let retried = self.thread_pane.update(cx, |pane, cx| {
                        pane.retry_session_prompt(
                            connection,
                            &notice.session_id,
                            notice.last_prompt,
                            cx,
                        )
                    });
                    if !retried {
                        self.action_notice = Some((
                            "모델을 전환했지만 이전 요청은 다시 보내지 않았습니다.".into(),
                            true,
                        ));
                    }
                } else {
                    self.action_notice = Some((
                        "모델을 전환했습니다. 이 대화에서 다른 응답을 처리 중입니다.".into(),
                        true,
                    ));
                }
            }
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
        if !self
            .limit_switch_modal
            .inbox
            .fail_patch(session_id, patch_gen, message)
        {
            return false;
        }
        self.show_next_limit_switch(cx);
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
        let state = self.limit_switch_modal.inbox.active.as_ref()?;
        let connection = self.limit_switch_modal.connection;
        let revision = self.limit_switch_modal.inbox.revision;
        let app = cx.entity();
        let close_app = app.clone();
        let confirm_app = app.clone();
        let select_app = app;
        let handlers = LimitSwitchDialogHandlers {
            on_close: Some(Rc::new(move |_, cx| {
                close_app.update(cx, |this, cx| {
                    this.close_limit_switch(connection, revision, cx);
                });
            })),
            on_confirm: Some(Rc::new(move |_, cx| {
                confirm_app.update(cx, |this, cx| {
                    this.confirm_limit_switch(connection, revision, cx);
                });
            })),
            on_select: Some(Rc::new(move |choice, _, cx| {
                select_app.update(cx, |this, cx| {
                    if let Some(state) = this.limit_switch_modal.inbox.active.as_mut()
                        && state.select(&choice)
                    {
                        cx.notify();
                    }
                });
            })),
        };
        Some(render_limit_switch_dialog(
            state,
            &self.limit_switch_modal.scroll,
            Some(&self.limit_switch_modal.focus),
            palette,
            handlers,
        ))
    }
}

type DialogAction = Rc<dyn Fn(&mut Window, &mut App)>;
type SelectChoiceHandler = Rc<dyn Fn(LimitSwitchChoice, &mut Window, &mut App)>;

#[derive(Clone, Default)]
pub(crate) struct LimitSwitchDialogHandlers {
    pub on_close: Option<DialogAction>,
    pub on_confirm: Option<DialogAction>,
    pub on_select: Option<SelectChoiceHandler>,
}

pub(crate) fn render_limit_switch_dialog(
    state: &LimitSwitchModalState,
    scroll: &ScrollHandle,
    focus: Option<&FocusHandle>,
    palette: &'static ThemePalette,
    handlers: LimitSwitchDialogHandlers,
) -> AnyElement {
    let enabled = state.patch_gen.is_none();
    let (action_bg, action_fg) = primary_action_style(palette, enabled);
    let close_key = handlers.on_close.clone();
    let close_btn = handlers.on_close.clone();
    let confirm_btn = handlers.on_confirm.clone();
    let mut dialog = div()
        .id("limit-switch-dialog")
        .when_some(focus, |el, handle| el.track_focus(handle))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && let Some(on_close) = &close_key
            {
                on_close(window, cx);
                cx.stop_propagation();
            }
        })
        .w_full()
        .max_w(px(modal_layout::LIMIT_SWITCH_MAX_WIDTH_PX))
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
        .child(LimitSwitchModal::render_limit_switch_body(
            state,
            scroll,
            palette,
            handlers.on_select.as_ref(),
        ))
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
                                .on_click(move |_, window, cx| {
                                    if let Some(on_close) = &close_btn {
                                        on_close(window, cx);
                                    }
                                })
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
                            button.cursor_pointer().on_click(move |_, window, cx| {
                                if let Some(on_confirm) = &confirm_btn {
                                    on_confirm(window, cx);
                                }
                            })
                        })
                        .child(if enabled {
                            "전환 후 계속"
                        } else {
                            "전환 중…"
                        }),
                ),
        );
    if focus.is_none() {
        dialog = dialog.occlude();
    }
    render_modal_scrim(palette, dialog).into_any_element()
}

impl LimitSwitchModal {
    fn render_limit_switch_body(
        state: &LimitSwitchModalState,
        scroll: &ScrollHandle,
        palette: &'static ThemePalette,
        on_select: Option<&SelectChoiceHandler>,
    ) -> impl IntoElement {
        let body = div()
            .w_full()
            .min_w(px(space::S8U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .w_full()
                    .min_w(px(space::S8U))
                    .flex()
                    .items_start()
                    .gap(px(space::S2U))
                    .child(div().flex_shrink_0().child(icon_svg(
                        IconName::Alert,
                        type_scale::H2,
                        rgb(palette.ember).into(),
                    )))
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
            .child(Self::render_limit_switch_providers(
                state, palette, on_select,
            ))
            .when_some(state.selected_provider(), |body, provider| {
                body.child(Self::render_limit_switch_models(
                    state, provider, palette, on_select,
                ))
                .children(Self::render_limit_switch_efforts(
                    state, provider, palette, on_select,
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
        render_block_scroll_viewport("limit-switch-body", scroll, body)
    }

    fn render_limit_switch_providers(
        state: &LimitSwitchModalState,
        palette: &'static ThemePalette,
        on_select: Option<&SelectChoiceHandler>,
    ) -> Div {
        div()
            .w_full()
            .min_w(px(space::S8U))
            .flex()
            .flex_wrap()
            .gap(px(space::S1U))
            .children(state.alternatives.iter().map(|provider| {
                Self::render_limit_switch_choice(
                    state,
                    LimitSwitchChoice::Provider(provider.id.clone()),
                    provider.display_name.clone(),
                    palette,
                    on_select,
                )
            }))
    }

    fn render_limit_switch_models(
        state: &LimitSwitchModalState,
        provider: &PickerProvider,
        palette: &'static ThemePalette,
        on_select: Option<&SelectChoiceHandler>,
    ) -> Div {
        div()
            .w_full()
            .min_w(px(space::S8U))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .children(provider.models.iter().map(|model| {
                Self::render_limit_switch_choice(
                    state,
                    LimitSwitchChoice::Model(model.id.clone()),
                    model.label.clone(),
                    palette,
                    on_select,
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
        on_select: Option<&SelectChoiceHandler>,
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
                            on_select,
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
        on_select: Option<&SelectChoiceHandler>,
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
        let on_select = on_select.cloned();
        div()
            .id(choice.element_id())
            .min_w(px(space::S8U))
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
                button.cursor_pointer().on_click(move |_, window, cx| {
                    if let Some(cb) = &on_select {
                        cb(choice.clone(), window, cx);
                    }
                })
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

    fn prompt(session_id: &str, text: &str) -> ProviderLimitReachedNotice {
        ProviderLimitReachedNotice {
            session_id: session_id.into(),
            last_prompt: text.into(),
            ..notice()
        }
    }

    fn present(inbox: &mut LimitSwitchInbox, notice: ProviderLimitReachedNotice) {
        inbox.present(
            LimitSwitchModalState::new(
                ProviderRegistry::default(),
                notice,
                &[provider("alternative", "live")],
            )
            .unwrap(),
        );
    }

    fn patch(patch_gen: u64) -> crate::ConfirmedSessionModelPatch<'static> {
        crate::ConfirmedSessionModelPatch {
            session_id: "session-1",
            patch_gen,
            provider: "alternative",
            model: Some("default".into()),
            effort: Some("high".into()),
            account_id: None,
        }
    }

    #[test]
    fn a_newer_notice_replaces_only_its_sessions_queued_retry() {
        let mut inbox = LimitSwitchInbox::default();
        present(&mut inbox, prompt("visible", "visible"));
        let other = prompt("other", "other prompt");
        let latest = prompt("session-1", "latest prompt");
        assert!(inbox.receive(notice()).is_none());
        assert!(inbox.receive(other.clone()).is_none());
        assert!(inbox.receive(latest.clone()).is_none());
        assert!(inbox.dismiss(inbox.revision));
        assert_eq!(inbox.next(), Some(latest));
        assert_eq!(inbox.next(), Some(other));
        assert_eq!(inbox.next(), None);
    }

    #[test]
    fn failed_switch_never_revives_an_older_prompt_after_confirm_or_close() {
        for confirm in [false, true] {
            let mut inbox = LimitSwitchInbox::default();
            let first = inbox.receive(notice()).unwrap();
            present(&mut inbox, first);
            let first_revision = inbox.revision;
            inbox.editable(first_revision).unwrap().patch_gen = Some(1);
            let second = prompt("session-1", "second");
            let third = prompt("session-1", "third");
            let b = prompt("b", "b");
            let c = prompt("c", "c");
            for queued in [second.clone(), b.clone(), c.clone()] {
                assert!(inbox.receive(queued).is_none());
            }
            assert!(!inbox.dismiss(first_revision));
            assert!(!inbox.fail_patch("b", 1, "wrong session"));
            assert!(inbox.fail_patch("session-1", 1, "failed"));
            let next = inbox.next().unwrap();
            assert_eq!(next, second);
            present(&mut inbox, next);
            let second_revision = inbox.revision;
            let next = inbox.receive(third.clone()).unwrap();
            present(&mut inbox, next);
            assert!(inbox.editable(first_revision).is_none());
            assert!(!inbox.dismiss(second_revision));
            let revision = inbox.revision;
            let current = inbox.editable(revision).unwrap();
            assert_eq!(current.notice, third);
            if confirm {
                current.patch_gen = Some(2);
            }
            assert!(!inbox.fail_patch("session-1", 1, "late failure"));
            assert!(matches!(
                inbox.resolve_patch(&patch(1), true),
                LimitSwitchReply::Ignored
            ));
            if confirm {
                let LimitSwitchReply::Confirmed(retry) = inbox.resolve_patch(&patch(2), true)
                else {
                    panic!("latest switch did not confirm");
                };
                assert_eq!(retry, third);
            } else {
                assert!(inbox.dismiss(revision));
            }
            assert_eq!(inbox.next(), Some(b));
            assert_eq!(inbox.next(), Some(c));
            assert_eq!(inbox.next(), None);
        }
    }

    #[test]
    fn a_superseded_patch_cannot_retry_and_pending_sessions_keep_their_order() {
        for matched in [false, true] {
            let mut inbox = LimitSwitchInbox::default();
            present(&mut inbox, notice());
            inbox.editable(inbox.revision).unwrap().patch_gen = Some(1);
            let b = prompt("b", "b");
            let c = prompt("c", "c");
            let latest = prompt("session-1", "latest");
            for queued in [
                b.clone(),
                prompt("session-1", "older"),
                c.clone(),
                latest.clone(),
            ] {
                assert!(inbox.receive(queued).is_none());
            }
            let reply = inbox.resolve_patch(&patch(1), matched);
            assert!(matches!(
                (matched, reply),
                (true, LimitSwitchReply::Superseded) | (false, LimitSwitchReply::Failed)
            ));
            assert_eq!(inbox.next(), Some(b));
            assert_eq!(inbox.next(), Some(latest));
            assert_eq!(inbox.next(), Some(c));
            assert_eq!(inbox.next(), None);
        }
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
        let state =
            LimitSwitchModalState::new(ProviderRegistry::default(), notice(), &providers).unwrap();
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
        assert!(
            LimitSwitchModalState::new(ProviderRegistry::default(), notice(), &providers[..3])
                .is_none()
        );
    }

    #[test]
    fn provider_tabs_select_the_default_model_or_first_model_and_clamp_effort() {
        let mut with_default = provider("with-default", "live");
        with_default.models[1].efforts = vec!["low".into(), "medium".into()];
        let mut without_default = provider("without-default", "live");
        without_default.models[1].is_default = false;
        without_default.supports_effort = false;
        let mut state = LimitSwitchModalState::new(
            ProviderRegistry::default(),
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
        let mut state =
            LimitSwitchModalState::new(ProviderRegistry::default(), notice(), &[alternative])
                .unwrap();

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
            ProviderRegistry::default(),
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
        let mut state = LimitSwitchModalState::new(
            ProviderRegistry::default(),
            notice(),
            &[provider("alternative", "live")],
        )
        .unwrap();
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
