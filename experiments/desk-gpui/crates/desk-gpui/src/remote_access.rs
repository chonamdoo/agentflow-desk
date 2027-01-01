use std::path::PathBuf;
use std::sync::atomic::Ordering;

use gpui::prelude::*;
use gpui::{Context, Div, Entity, Window, div, px, rgb};

use crate::backend::BackendMsg;
use crate::cloud_targets::{CloudHostProfile, normalized_ssh_port};
use crate::host_onboarding_modal::{
    HostOnboardingEvent, HostOnboardingModal, HostOnboardingRequest,
};
use crate::remote_login_modal::{
    CANCELLED_NOTICE, HostAccounts, LoginAccount, LoginChoice, LoginHost, LoginOrigin,
    RemoteLoginEvent, RemoteLoginModal, RemoteLoginRequest, StartReadiness, login_account_for,
    login_session_available, start_readiness,
};
use crate::theme::{ThemePalette, dim, radius, space, type_scale};
use crate::ui_components::{render_modal_scrim, render_primary_button};
use crate::{CenterMode, DeskApp, ProjectTab};

pub(crate) const DRAFT_CARRIED_NOTICE: &str =
    "쓰던 글은 그대로 뒀어요. 첨부와 프로젝트 선택은 새 컴퓨터에서 다시 골라 주세요.";
const LOGIN_INTERRUPTED_NOTICE: &str = "연결이 바뀌어 로그인을 멈췄어요. 다시 시작해 주세요.";
const NO_LOGIN_PROVIDER_NOTICE: &str =
    "이 컴퓨터에는 로그인할 수 있는 AI가 없어요. 설정에서 계정을 확인해 주세요.";
const LOGIN_UNSUPPORTED_NOTICE: &str = "이 컴퓨터의 Nara 버전에서는 여기서 로그인할 수 없어요. 그 컴퓨터에서 직접 로그인하거나 Nara를 업데이트해 주세요.";
const LOCAL_HOST_LABEL: &str = "이 Mac";

pub(crate) struct RemoteAccess {
    pub(crate) login: Entity<RemoteLoginModal>,
    pub(crate) onboarding: Entity<HostOnboardingModal>,
    pub(crate) login_session_supported: Option<bool>,
    pub(crate) keeps_new_draft: bool,
    pending_focus: bool,
    modal_open: bool,
    carried: Option<CarriedDraft>,
}

struct CarriedDraft {
    text: String,
    left_connection: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComposerStart {
    host_label: String,
    is_remote: bool,
    readiness: StartReadiness,
}

pub(crate) fn host_place_label(remote: bool, computer: Option<&str>) -> String {
    if !remote {
        return "로컬 · 이 Mac".to_string();
    }
    computer.map_or_else(|| "원격".to_string(), |name| format!("원격 · {name}"))
}

impl ComposerStart {
    pub(crate) fn new(host: LoginHost, readiness: StartReadiness) -> Self {
        Self {
            is_remote: host.is_remote(),
            host_label: host.label,
            readiness,
        }
    }

    pub(crate) fn locks_send(&self) -> bool {
        self.readiness.locks_send()
    }

    pub(crate) fn shows_banner(&self) -> bool {
        self.readiness.shows_banner(self.is_remote)
    }

    pub(crate) fn banner(
        &self,
        palette: &'static ThemePalette,
        tx: async_channel::Sender<BackendMsg>,
    ) -> Option<Div> {
        self.shows_banner().then(|| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S3U))
                .px(px(space::S3_5U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D180))
                        .flex()
                        .flex_col()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .child(
                            div()
                                .text_color(rgb(palette.fg))
                                .child("이 컴퓨터에 로그인된 AI 계정이 없어요"),
                        )
                        .child(
                            div()
                                .text_color(rgb(palette.fg3))
                                .child("로그인하면 바로 시작할 수 있어요."),
                        ),
                )
                .child(
                    render_primary_button("composer-login-now", "지금 로그인", palette, true)
                        .on_click(move |_, _, _| {
                            let _ = tx.try_send(BackendMsg::OpenComposerLogin);
                        }),
                )
        })
    }
}

pub(crate) fn in_use_label(palette: &'static ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg3))
        .child("사용 중")
}

impl RemoteAccess {
    pub(crate) fn is_modal_open(&self) -> bool {
        self.modal_open
    }

    pub(crate) fn new(cx: &mut Context<DeskApp>) -> Self {
        let login = cx.new(RemoteLoginModal::new);
        cx.subscribe(&login, |app, _, event: &RemoteLoginEvent, cx| {
            app.on_remote_login_event(event, cx);
        })
        .detach();
        let onboarding = cx.new(HostOnboardingModal::new);
        cx.subscribe(&onboarding, |app, _, event: &HostOnboardingEvent, cx| {
            app.on_host_onboarding_event(event, cx);
        })
        .detach();
        Self {
            login,
            onboarding,
            login_session_supported: None,
            keeps_new_draft: false,
            pending_focus: false,
            modal_open: false,
            carried: None,
        }
    }
}

impl DeskApp {
    fn note_remote_access_modals(&mut self, cx: &gpui::App) {
        let access = &mut self.remote_access;
        access.modal_open = access.login.read(cx).is_open() || access.onboarding.read(cx).is_open();
    }

    pub(crate) fn render_add_host_rows(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .id("header-target-add-host")
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(palette.surface_elevated)))
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg))
                    .on_click(cx.listener(|this, _, _, cx| this.open_host_onboarding(cx)))
                    .child("+ 실행 컴퓨터 추가"),
            )
            .child(
                div()
                    .px(px(space::S2_5U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child("바꾸면 그 컴퓨터의 프로젝트와 대화가 보여요."),
            )
    }

    pub(crate) fn render_remote_access_modals(
        &self,
        palette: &'static ThemePalette,
        cx: &gpui::App,
    ) -> Vec<Div> {
        let access = &self.remote_access;
        let onboarding = access
            .onboarding
            .read(cx)
            .is_open()
            .then(|| render_modal_scrim(palette, access.onboarding.clone()));
        let login = access
            .login
            .read(cx)
            .is_open()
            .then(|| render_modal_scrim(palette, access.login.clone()));
        onboarding.into_iter().chain(login).collect()
    }

    pub(crate) fn sync_remote_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.remote_access.pending_focus) {
            let access = &self.remote_access;
            if access.login.read(cx).is_open() {
                access.login.read(cx).focus(window);
            } else if access.onboarding.read(cx).is_open() {
                access.onboarding.read(cx).focus(window);
            }
        }
        self.note_remote_access_modals(cx);
        self.restore_carried_draft(cx);
        self.sync_composer_start(cx);
    }

    pub(crate) fn sync_remote_access_theme(&mut self, cx: &mut Context<Self>) {
        let theme = self.theme_mode;
        self.remote_access
            .login
            .update(cx, |modal, cx| modal.set_theme(theme, cx));
        self.remote_access
            .onboarding
            .update(cx, |modal, cx| modal.set_theme(theme, cx));
    }

    pub(crate) fn stop_remote_login(&mut self, cx: &mut Context<Self>) {
        self.remote_access.login_session_supported = None;
        let login = self.remote_access.login.clone();
        if login.read(cx).is_open() {
            login.update(cx, |modal, cx| modal.discard(cx));
            self.note_remote_access_modals(cx);
            self.action_notice = Some((LOGIN_INTERRUPTED_NOTICE.to_string(), false));
            cx.notify();
        }
    }

    pub(crate) fn active_host_destination(&self) -> Option<&str> {
        self.connection_mode
            .remote_destination()
            .or(self.args.remote_ssh.as_deref())
            .map(str::trim)
            .filter(|destination| !destination.is_empty())
    }

    pub(crate) fn active_host_profile(&self) -> Option<&CloudHostProfile> {
        if !self.is_cloud_target_selected() {
            return None;
        }
        let registry = &self.cloud_hosts_registry;
        match self.active_host_destination() {
            Some(destination) => registry.profile_for_host(destination, self.args.ssh_port),
            None => registry.active_cloud_profile(),
        }
    }

    fn login_host(&self) -> LoginHost {
        if !self.is_cloud_target_selected() {
            return LoginHost {
                label: LOCAL_HOST_LABEL.to_string(),
                terms_id: None,
            };
        }
        let destination = self
            .active_host_destination()
            .unwrap_or_default()
            .to_string();
        match self.active_host_profile() {
            Some(profile) => LoginHost {
                label: profile.label.clone(),
                terms_id: Some(profile.id.clone()),
            },
            None => LoginHost {
                terms_id: Some(format!(
                    "{destination}:{}",
                    normalized_ssh_port(self.args.ssh_port)
                )),
                label: destination,
            },
        }
    }

    fn login_sessions_available(&self) -> bool {
        login_session_available(
            self.remote_access.login_session_supported,
            self.connection_mode.is_remote(),
        )
    }

    pub(crate) fn open_login(
        &mut self,
        origin: LoginOrigin,
        choices: Vec<LoginChoice>,
        cx: &mut Context<Self>,
    ) -> bool {
        let connection = self.quota_connection_generation.load(Ordering::Acquire);
        let Some(client) = self.backend.client_for_view(connection) else {
            return false;
        };
        if choices.is_empty() {
            return false;
        }
        let request = RemoteLoginRequest {
            origin,
            host: self.login_host(),
            choices,
            registry_path: self.cloud_registry_path.clone(),
            first_login: self.backend.first_login_checks(connection),
            client,
            runtime: self.backend.runtime.handle().clone(),
        };
        self.sync_remote_access_theme(cx);
        self.remote_access
            .login
            .update(cx, |modal, cx| modal.open(request, cx));
        self.remote_access.pending_focus = true;
        self.note_remote_access_modals(cx);
        cx.notify();
        true
    }

    pub(crate) fn open_account_login(&mut self, account_id: &str, cx: &mut Context<Self>) -> bool {
        if !self.login_sessions_available() {
            return false;
        }
        let Some(provider_id) = self
            .provider_accounts_state
            .accounts
            .iter()
            .find(|item| item.account.id == account_id)
            .map(|item| {
                self.provider_registry
                    .normalize_or_raw(&item.account.provider_kind)
            })
        else {
            return false;
        };
        let choice = LoginChoice {
            display_name: self.provider_registry.display_name(&provider_id),
            provider_id,
            account: LoginAccount::Existing(account_id.to_string()),
        };
        self.open_login(LoginOrigin::Settings, vec![choice], cx)
    }

    fn login_choices(&self) -> Vec<LoginChoice> {
        self.provider_accounts_state
            .account_capabilities_by_provider
            .iter()
            .filter(|(id, caps)| caps.official_login && !self.is_provider_disabled(id))
            .map(|(id, caps)| LoginChoice {
                provider_id: id.clone(),
                display_name: self.provider_registry.display_name(id),
                account: login_account_for(
                    id,
                    *caps,
                    &self.provider_accounts_state.accounts,
                    |raw| self.provider_registry.normalize_or_raw(raw),
                ),
            })
            .collect()
    }

    pub(crate) fn open_named_account_for_login(
        &mut self,
        provider_id: String,
        origin: LoginOrigin,
        cx: &mut Context<Self>,
    ) {
        let connection = self.quota_connection_generation.load(Ordering::Acquire);
        self.provider_accounts_state.accounts_collapsed = false;
        self.add_account_modal = Self::new_account_modal(&self.backend, connection, cx);
        let display_lang = self.display_lang;
        let host_kind = self.provider_accounts_state.host_kind;
        let account_registry = self.provider_registry.clone();
        let existing_accounts = self.provider_accounts_state.accounts.clone();
        let account_capabilities = self
            .provider_accounts_state
            .account_capabilities_by_provider
            .clone();
        let theme_mode = self.theme_mode;
        cx.subscribe(
            &self.add_account_modal,
            move |app, modal, named: &crate::add_account_modal::NamedLogin, cx| {
                if !app.show_add_account_modal
                    || app.add_account_modal != modal
                    || app.quota_connection_generation.load(Ordering::Acquire) != connection
                {
                    return;
                }
                let provider_id = app
                    .provider_registry
                    .normalize_or_raw(&named.0.provider_kind);
                let choice = LoginChoice {
                    display_name: app.provider_registry.display_name(&provider_id),
                    provider_id,
                    account: LoginAccount::Create(named.0.clone()),
                };
                if app.login_sessions_available() && app.open_login(origin, vec![choice], cx) {
                    app.show_add_account_modal = false;
                    app.pending_add_account_focus = false;
                } else {
                    modal.update(cx, |m, cx| {
                        m.state.submitting = false;
                        m.state.error_message = Some(LOGIN_INTERRUPTED_NOTICE.to_string());
                        cx.notify();
                    });
                }
                cx.notify();
            },
        )
        .detach();
        self.show_add_account_modal = true;
        self.pending_add_account_focus = true;
        self.add_account_modal.update(cx, |m, cx| {
            m.state.display_lang = display_lang;
            m.state.set_registry(account_registry);
            m.state.reset_with_accounts(host_kind, existing_accounts);
            m.state.account_capabilities = account_capabilities;
            m.state.preset_for_login(
                &provider_id,
                desk_protocol::ProviderAccountAuthMode::SubscriptionCli,
            );
            m.theme_mode = theme_mode;
            cx.notify();
        });
        cx.notify();
    }

    pub(crate) fn open_composer_login(&mut self, cx: &mut Context<Self>) {
        let mut choices = self.login_choices();
        if let Some(provider) = self.thread_pane.read(cx).chosen_provider_id() {
            let provider = self.provider_registry.normalize_or_raw(&provider);
            if choices.iter().any(|choice| choice.provider_id == provider) {
                choices.retain(|choice| choice.provider_id == provider);
            }
        }
        if self.login_sessions_available()
            && choices.len() == 1
            && matches!(choices[0].account, LoginAccount::Create(_))
        {
            self.open_named_account_for_login(
                choices[0].provider_id.clone(),
                LoginOrigin::Composer,
                cx,
            );
            return;
        }
        let opened =
            self.login_sessions_available() && self.open_login(LoginOrigin::Composer, choices, cx);
        if !opened {
            let notice = if self.connection_mode.is_remote() && !self.login_sessions_available() {
                LOGIN_UNSUPPORTED_NOTICE
            } else {
                NO_LOGIN_PROVIDER_NOTICE
            };
            self.navigate_to_settings(Some(crate::settings_pane::SettingsTab::Models), cx);
            self.action_notice = Some((notice.to_string(), false));
            cx.notify();
        }
    }

    fn on_remote_login_event(&mut self, event: &RemoteLoginEvent, cx: &mut Context<Self>) {
        self.note_remote_access_modals(cx);
        match event {
            RemoteLoginEvent::TermsAccepted => self.reload_cloud_hosts_registry(),
            RemoteLoginEvent::NameRequired {
                origin,
                provider_id,
                conflict,
            } => {
                self.open_named_account_for_login(provider_id.clone(), *origin, cx);
                if *conflict {
                    self.add_account_modal.update(cx, |modal, cx| {
                        modal.state.error_message = Some(
                            crate::provider_accounts_view::account_name_conflict(self.display_lang),
                        );
                        cx.notify();
                    });
                    self.backend.refresh_provider_accounts();
                }
            }
            RemoteLoginEvent::Connected(account_id) => {
                self.provider_accounts_state
                    .clear_account_auth_expired(account_id);
                self.pending_account_reauth_recheck = Some(account_id.clone());
                if self.refresh_login_state() {
                    self.setup_state.loading = true;
                }
            }
            RemoteLoginEvent::Closed { origin, cancelled } => {
                self.refresh_login_state();
                if *cancelled {
                    self.action_notice = Some((CANCELLED_NOTICE.to_string(), false));
                }
                if *origin == LoginOrigin::Composer {
                    self.pending_thread_focus = true;
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn refresh_login_state(&mut self) -> bool {
        self.backend.refresh_provider_accounts();
        let connection = self.quota_connection_generation.load(Ordering::Acquire);
        self.backend.fetch_setup_status(connection, true)
    }

    pub(crate) fn open_host_onboarding(&mut self, cx: &mut Context<Self>) {
        self.show_target_switcher_menu = false;
        let request = HostOnboardingRequest {
            registry_path: self.cloud_registry_path.clone(),
            known_hosts: std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".ssh").join("known_hosts")),
            ssh_bin: self.args.ssh_bin.clone(),
            device_label: crate::remote_attach::default_device_label(),
            runtime: self.backend.runtime.handle().clone(),
        };
        self.sync_remote_access_theme(cx);
        self.remote_access
            .onboarding
            .update(cx, |modal, cx| modal.open(request, cx));
        self.remote_access.pending_focus = true;
        self.note_remote_access_modals(cx);
        cx.notify();
    }

    fn on_host_onboarding_event(&mut self, event: &HostOnboardingEvent, cx: &mut Context<Self>) {
        self.note_remote_access_modals(cx);
        match event {
            HostOnboardingEvent::Saved {
                registry,
                profile,
                switch,
            } => {
                self.cloud_hosts_registry = registry.clone();
                self.cloud_hosts_load_error = None;
                if *switch {
                    self.leave_host(cx);
                    self.switch_to_cloud_profile(profile.as_ref().clone(), cx);
                } else {
                    self.remote_access.keeps_new_draft = false;
                    self.action_notice =
                        Some((format!("{} 컴퓨터를 저장했어요", profile.label), false));
                    self.schedule_workspace_focus();
                }
            }
            HostOnboardingEvent::AskPm(prompt) => {
                self.remote_access.keeps_new_draft = false;
                self.put_in_new_conversation(prompt, cx);
            }
            HostOnboardingEvent::Closed => {
                self.remote_access.keeps_new_draft = false;
                self.schedule_workspace_focus();
            }
        }
        cx.notify();
    }

    fn put_in_new_conversation(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if !self.new_conversation_visible(cx) && !self.begin_new_project_task(None, None, cx) {
            return false;
        }
        self.thread_pane
            .update(cx, |pane, cx| pane.merge_composer_prefill(text, cx));
        self.pending_thread_focus = true;
        true
    }

    fn new_conversation_visible(&self, cx: &gpui::App) -> bool {
        let chat_shown = match self.center_mode {
            CenterMode::Home => true,
            CenterMode::Project => self.project_tab == ProjectTab::Chat,
            _ => false,
        };
        let started_session = self.active_session_id.is_some()
            && self.active_session_id != self.orchestrator_session_id;
        chat_shown
            && !started_session
            && (self.starter_surface_visible(cx)
                || (self.new_task_draft_mode && self.active_session_id.is_none()))
    }

    pub(crate) fn open_host_picker(&mut self, cx: &mut Context<Self>) {
        self.reload_cloud_hosts_registry();
        self.remote_access.keeps_new_draft = self.new_conversation_visible(cx);
        self.show_target_switcher_menu = true;
        cx.notify();
    }

    pub(crate) fn leave_host(&mut self, cx: &mut Context<Self>) {
        let keeps_draft = std::mem::take(&mut self.remote_access.keeps_new_draft);
        let text = self.thread_pane.read(cx).composer.text();
        self.remote_access.carried =
            (keeps_draft && !text.trim().is_empty()).then(|| CarriedDraft {
                text: text.to_string(),
                left_connection: self.backend.connection_generation(),
            });
    }

    pub(crate) fn forget_carried_draft(&mut self) {
        self.remote_access.carried = None;
    }

    pub(crate) fn keep_carried_draft_current(&mut self, cx: &gpui::App) {
        let typed = self.thread_pane.read(cx).composer.text();
        if let Some(carried) = &mut self.remote_access.carried
            && !typed.trim().is_empty()
        {
            carried.text = typed.to_string();
        }
    }

    fn restore_carried_draft(&mut self, cx: &mut Context<Self>) {
        let Some(carried) = &self.remote_access.carried else {
            return;
        };
        let pane = self.thread_pane.read(cx);
        let connection = self.backend.connection_generation();
        if connection == carried.left_connection
            || !self.surface_state.connection.connected
            || self.remote_attach_progress.is_some()
            || pane.send_connection() != Some(connection)
            || pane.draft_scope_locked
            || !self.surface_state.can_start_work()
        {
            return;
        }
        let Some(carried) = self.remote_access.carried.take() else {
            return;
        };
        if self.new_conversation_visible(cx)
            && self.thread_pane.read(cx).composer.text() == carried.text
        {
            self.action_notice = Some((DRAFT_CARRIED_NOTICE.to_string(), false));
            return;
        }
        if self.put_in_new_conversation(&carried.text, cx) {
            self.action_notice = Some((DRAFT_CARRIED_NOTICE.to_string(), false));
        } else {
            self.remote_access.carried = Some(carried);
        }
    }

    pub(crate) fn sync_composer_start(&mut self, cx: &mut Context<Self>) {
        let start = self
            .new_conversation_visible(cx)
            .then(|| self.composer_start());
        self.thread_pane.update(cx, |pane, cx| {
            if pane.start != start {
                pane.start = start;
                cx.notify();
            }
        });
    }

    fn composer_start(&self) -> ComposerStart {
        let state = &self.provider_accounts_state;
        let knows_accounts = self.surface_state.connection.connected
            && state.account_list_loaded == Some(true)
            && !state.is_b_off;
        let readiness = if knows_accounts {
            let capabilities = &state.account_capabilities_by_provider;
            start_readiness(
                &HostAccounts {
                    accounts: &state.accounts,
                    capabilities,
                    checks: self
                        .setup_state
                        .status
                        .as_ref()
                        .map(|status| status.checks.as_slice()),
                    live_without_login: self.enabled_picker_providers().iter().any(|provider| {
                        provider.discovery_status.as_deref() == Some("live")
                            && !provider.models.is_empty()
                            && !capabilities
                                .get(&self.provider_registry.normalize_or_raw(&provider.id))
                                .is_some_and(|caps| caps.official_login)
                    }),
                },
                |raw| self.provider_registry.normalize_or_raw(raw),
            )
        } else {
            StartReadiness::Checking
        };
        ComposerStart::new(self.login_host(), readiness)
    }
}
