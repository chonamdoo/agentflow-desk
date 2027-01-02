use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use desk_protocol::provider_accounts::ProviderAccountCapabilities;
use desk_protocol::secret_requests::wipe_string;
use desk_protocol::{
    AccountAuthState, CapturedLoopbackCallback, CreateProviderAccountRequest, DeskClient,
    DeskError, LoopbackCallbackListener, LoopbackListenerError, ProviderAccountAuthMode,
    ProviderAccountWithStatus, ProviderLoginAttemptState, ProviderLoginInteraction,
    ProviderLoginSessionResponse, ProviderLoginVerificationState, SetupCheck,
    parse_expected_loopback_target,
};
use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    SharedString, Stateful, Task, Window, div, px, rgb, rgba,
};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::cloud_targets::{
    is_host_subscription_terms_acknowledged, mark_host_subscription_terms_acknowledged,
};
use crate::features::qa::browser_field::{BrowserField, FieldSubmitted};
use crate::icons::{IconName, icon_svg};
use crate::provider_accounts_view::ProviderAccountsViewState;
use crate::theme::{ThemeMode, ThemePalette, dim, radius, space, type_scale};
use crate::ui_components::{render_primary_button, render_secondary_button, render_sunk_section};

const POLL_INTERVAL: Duration = Duration::from_millis(1_500);
const MAX_POLL_FAILURES: u32 = 10;
const RELAY_TRIES: u32 = 2;
const RELAY_RETRY_DELAY: Duration = Duration::from_millis(700);
const PREVIOUS_RUN_GRACE: Duration = Duration::from_secs(5);
const FALLBACK_LOGIN_WINDOW: Duration = Duration::from_secs(300);
const RELAY_ALREADY_RECEIVED: [&str; 2] =
    ["callback_already_relayed", "callback_relay_in_progress"];
struct WipedUrl(String);

impl Drop for WipedUrl {
    fn drop(&mut self) {
        wipe_string(&mut self.0);
    }
}

pub(crate) const CANCELLED_NOTICE: &str = "로그인을 취소했어요";
const PASTE_PLACEHOLDER: &str = "http://127.0.0.1:…";

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn login_session_available(supported: Option<bool>, is_remote: bool) -> bool {
    supported.unwrap_or(!is_remote)
}

pub fn safe_login_url(raw: Option<&str>) -> Option<String> {
    let raw = raw?;
    let rest = raw.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let unsafe_char = raw
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\');
    (!authority.is_empty() && !authority.contains('@') && !unsafe_char).then(|| raw.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginOrigin {
    Settings,
    Composer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginHost {
    pub label: String,
    pub terms_id: Option<String>,
}

impl LoginHost {
    pub fn is_remote(&self) -> bool {
        self.terms_id.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginAccount {
    Existing(String),
    Create(CreateProviderAccountRequest),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginChoice {
    pub provider_id: String,
    pub display_name: String,
    pub account: LoginAccount,
}

pub fn login_account_for(
    provider_id: &str,
    capabilities: ProviderAccountCapabilities,
    accounts: &[ProviderAccountWithStatus],
    normalize: impl Fn(&str) -> String,
) -> LoginAccount {
    accounts
        .iter()
        .map(|item| &item.account)
        .find(|account| {
            account.enabled
                && account.archived_at.is_none()
                && account.auth_mode == ProviderAccountAuthMode::SubscriptionCli
                && normalize(&account.provider_kind) == provider_id
        })
        .map(|account| LoginAccount::Existing(account.id.clone()))
        .unwrap_or_else(|| {
            LoginAccount::Create(CreateProviderAccountRequest {
                provider_kind: provider_id.to_string(),
                label: None,
                display_alias: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: Some(
                    if capabilities.supports_multi_account() {
                        "isolated_dir"
                    } else {
                        "host_default"
                    }
                    .to_string(),
                ),
                api_key: None,
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            })
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayStatus {
    Sending,
    Received,
    Invalid,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerStatus {
    Waiting,
    PasteNeeded,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LoginUpdate {
    Account(String),
    Session(Box<ProviderLoginSessionResponse>),
    Listener(ListenerStatus),
    Relay(RelayStatus),
    Command(String),
    StartFailed,
    NameConflict,
    Gone,
    Rechecked(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginView {
    Pick,
    Terms,
    Starting,
    DeviceLink,
    DeviceCode,
    Authorize,
    Command,
    HostWait,
    Verifying,
    Connected,
    Unconfirmed,
    Failed,
    Expired,
    Cancelled,
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginAction {
    AcceptTerms,
    OpenDevicePage,
    CopyCode,
    CopyCommand,
    OpenAuthorizePage,
    SendPaste,
    Retry,
    Recheck,
    Cancel,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogButton<A> {
    pub action: A,
    pub id: &'static str,
    pub label: &'static str,
    pub primary: bool,
}

impl<A> DialogButton<A> {
    pub const fn primary(action: A, id: &'static str, label: &'static str) -> Self {
        Self {
            action,
            id,
            label,
            primary: true,
        }
    }

    pub const fn plain(action: A, id: &'static str, label: &'static str) -> Self {
        Self {
            action,
            id,
            label,
            primary: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoginFlow {
    session: Option<ProviderLoginSessionResponse>,
    listener: Option<ListenerStatus>,
    relay: Option<RelayStatus>,
    command: Option<String>,
    paste_open: bool,
    start_failed: bool,
    gone: bool,
    rechecking: bool,
    confirmed: bool,
}

impl LoginFlow {
    pub fn apply(&mut self, update: LoginUpdate) {
        match update {
            LoginUpdate::Account(_) => {}
            LoginUpdate::Session(session) => {
                self.session = Some(*session);
            }
            LoginUpdate::Listener(status) => {
                self.listener = Some(status);
                if status == ListenerStatus::PasteNeeded {
                    self.paste_open = true;
                }
            }
            LoginUpdate::Relay(status) => {
                self.relay = Some(status);
                if matches!(status, RelayStatus::Invalid | RelayStatus::Failed) {
                    self.paste_open = true;
                }
            }
            LoginUpdate::Command(command) => self.command = Some(command),
            LoginUpdate::StartFailed | LoginUpdate::NameConflict => self.start_failed = true,
            LoginUpdate::Gone => self.gone = true,
            LoginUpdate::Rechecked(confirmed) => {
                self.rechecking = false;
                self.confirmed = confirmed;
                if !confirmed && self.command.is_some() {
                    self.gone = false;
                }
            }
        }
    }

    pub fn begin_recheck(&mut self) {
        self.rechecking = true;
        self.gone = self.command.is_none();
    }

    pub fn paste_open(&self) -> bool {
        self.paste_open
    }

    pub fn device_url(&self) -> Option<String> {
        safe_login_url(self.session.as_ref()?.device_verification_url.as_deref())
    }

    pub fn authorize_url(&self) -> Option<String> {
        safe_login_url(self.session.as_ref()?.authorization_url.as_deref())
    }

    pub fn device_code(&self) -> Option<&str> {
        self.session
            .as_ref()?
            .device_user_code
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty())
    }

    pub fn view(&self) -> LoginView {
        if self.confirmed {
            return LoginView::Connected;
        }
        if self.rechecking {
            return LoginView::Verifying;
        }
        if self.gone {
            return LoginView::Stale;
        }
        if self.start_failed {
            return LoginView::Failed;
        }
        let Some(session) = &self.session else {
            return LoginView::Starting;
        };
        match session.state {
            ProviderLoginAttemptState::Starting => LoginView::Starting,
            ProviderLoginAttemptState::Verifying => LoginView::Verifying,
            ProviderLoginAttemptState::Failed => LoginView::Failed,
            ProviderLoginAttemptState::Expired => LoginView::Expired,
            ProviderLoginAttemptState::Cancelled => LoginView::Cancelled,
            ProviderLoginAttemptState::Succeeded => {
                if session.verification_state == ProviderLoginVerificationState::Verified {
                    LoginView::Connected
                } else {
                    LoginView::Unconfirmed
                }
            }
            ProviderLoginAttemptState::AwaitingUser | ProviderLoginAttemptState::Unknown => {
                self.awaiting_view()
            }
        }
    }

    fn awaiting_view(&self) -> LoginView {
        if matches!(
            self.relay,
            Some(RelayStatus::Sending | RelayStatus::Received)
        ) {
            return LoginView::Verifying;
        }
        if self.device_code().is_some() {
            return if self.device_url().is_some() {
                LoginView::DeviceLink
            } else {
                LoginView::DeviceCode
            };
        }
        if self.authorize_url().is_some() {
            return LoginView::Authorize;
        }
        if self.command.is_some() {
            return LoginView::Command;
        }
        LoginView::HostWait
    }
}

pub fn login_buttons(
    view: LoginView,
    paste_open: bool,
    origin: LoginOrigin,
) -> Vec<DialogButton<LoginAction>> {
    use LoginAction as A;
    let cancel = DialogButton::plain(A::Cancel, "remote-login-cancel", "취소");
    let close = DialogButton::plain(A::Close, "remote-login-close", "닫기");
    let retry = DialogButton::primary(A::Retry, "remote-login-retry", "다시 시도");
    let recheck = DialogButton::primary(A::Recheck, "remote-login-recheck", "다시 확인");
    let open_page = "브라우저에서 로그인";
    match view {
        LoginView::Pick | LoginView::Starting | LoginView::HostWait | LoginView::Verifying => {
            vec![cancel]
        }
        LoginView::Terms => vec![
            DialogButton::primary(
                A::AcceptTerms,
                "remote-login-accept-terms",
                "확인하고 로그인",
            ),
            cancel,
        ],
        LoginView::DeviceLink => vec![
            DialogButton::primary(
                A::OpenDevicePage,
                "remote-login-open-device",
                "코드 복사하고 열기",
            ),
            DialogButton::plain(A::CopyCode, "remote-login-copy-code", "코드만 복사"),
            cancel,
        ],
        LoginView::DeviceCode => vec![
            DialogButton::primary(A::CopyCode, "remote-login-copy-code", "코드만 복사"),
            cancel,
        ],
        LoginView::Authorize if paste_open => vec![
            DialogButton::primary(A::SendPaste, "remote-login-send-paste", "주소 보내기"),
            DialogButton::plain(A::OpenAuthorizePage, "remote-login-open-page", open_page),
            cancel,
        ],
        LoginView::Authorize => vec![
            DialogButton::primary(A::OpenAuthorizePage, "remote-login-open-page", open_page),
            cancel,
        ],
        LoginView::Command => vec![
            DialogButton::primary(A::CopyCommand, "remote-login-copy-command", "명령 복사"),
            DialogButton::plain(A::Recheck, "remote-login-recheck", "다시 확인"),
            cancel,
        ],
        LoginView::Connected => vec![DialogButton::primary(
            A::Close,
            "remote-login-done",
            match origin {
                LoginOrigin::Settings => "닫기",
                LoginOrigin::Composer => "대화로 돌아가기",
            },
        )],
        LoginView::Unconfirmed => vec![recheck, close],
        LoginView::Failed | LoginView::Expired => vec![retry, close],
        LoginView::Stale => vec![
            retry,
            DialogButton::plain(A::Recheck, "remote-login-recheck", "다시 확인"),
            close,
        ],
        LoginView::Cancelled => vec![close],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartReadiness {
    Checking,
    Ready,
    Unverified,
    Missing,
}

impl StartReadiness {
    pub fn locks_send(self) -> bool {
        self == Self::Missing
    }

    pub fn shows_banner(self, is_remote: bool) -> bool {
        self == Self::Missing || (self == Self::Unverified && is_remote)
    }
}

pub struct HostAccounts<'a> {
    pub accounts: &'a [ProviderAccountWithStatus],
    pub capabilities: &'a BTreeMap<String, ProviderAccountCapabilities>,
    pub checks: Option<&'a [SetupCheck]>,
    pub live_without_login: bool,
}

pub fn start_readiness(
    host: &HostAccounts<'_>,
    normalize: impl Fn(&str) -> String,
) -> StartReadiness {
    if host.live_without_login
        || host
            .accounts
            .iter()
            .any(ProviderAccountsViewState::is_account_usable)
    {
        return StartReadiness::Ready;
    }
    let Some(checks) = host.checks else {
        return StartReadiness::Checking;
    };
    let mut login_checks = checks.iter().filter(|check| {
        check.installed
            && host
                .capabilities
                .get(&normalize(&check.id))
                .is_some_and(|caps| caps.official_login)
    });
    if login_checks
        .clone()
        .any(|check| check.is_provider_ready() || check.logged_in == Some(true))
    {
        return StartReadiness::Ready;
    }
    let unknown_account = host.accounts.iter().any(|item| {
        item.account.enabled
            && item.account.archived_at.is_none()
            && item.status.auth_state == AccountAuthState::Unknown
    });
    if unknown_account || login_checks.any(|check| check.logged_in.is_none()) {
        StartReadiness::Unverified
    } else {
        StartReadiness::Missing
    }
}

pub fn is_attempt_gone(err: &DeskError) -> bool {
    match err {
        DeskError::HttpStatus {
            status: 403 | 404, ..
        } => true,
        DeskError::HttpStatus { status: 409, .. } => {
            err.api_error_code().as_deref() == Some("login_attempt_stale")
        }
        DeskError::SessionRevoked => true,
        _ => false,
    }
}

fn relay_update<T>(result: Result<T, DeskError>) -> LoginUpdate {
    let err = match result {
        Ok(_) => return LoginUpdate::Relay(RelayStatus::Received),
        Err(err) => err,
    };
    if err
        .api_error_code()
        .is_some_and(|code| RELAY_ALREADY_RECEIVED.contains(&code.as_str()))
    {
        return LoginUpdate::Relay(RelayStatus::Received);
    }
    if is_attempt_gone(&err) {
        return LoginUpdate::Gone;
    }
    LoginUpdate::Relay(match err {
        DeskError::HttpStatus { status: 400, .. }
        | DeskError::InvalidConfig(_)
        | DeskError::Protocol(_) => RelayStatus::Invalid,
        _ => RelayStatus::Failed,
    })
}

type CallbackWait =
    Pin<Box<dyn Future<Output = Result<CapturedLoopbackCallback, LoopbackListenerError>> + Send>>;

async fn open_listener(session: &ProviderLoginSessionResponse) -> Option<CallbackWait> {
    let url = safe_login_url(session.authorization_url.as_deref())?;
    let target = parse_expected_loopback_target(&url).ok()?;
    let window = remaining_secs(&session.expires_at, chrono::Utc::now())
        .map(Duration::from_secs)
        .unwrap_or(FALLBACK_LOGIN_WINDOW);
    let listener = tokio::task::spawn_blocking(move || LoopbackCallbackListener::bind(target))
        .await
        .ok()?
        .ok()?;
    Some(Box::pin(
        listener.wait_for_callback(window, std::future::pending()),
    ))
}

fn remaining_secs(expires_at: &str, now: chrono::DateTime<chrono::Utc>) -> Option<u64> {
    let expires = chrono::DateTime::parse_from_rfc3339(expires_at.trim()).ok()?;
    let left = (expires.with_timezone(&chrono::Utc) - now).num_seconds();
    u64::try_from(left).ok().filter(|secs| *secs > 0)
}

pub fn remaining_label(expires_at: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let left = remaining_secs(expires_at, now)?;
    let (minutes, seconds) = (left / 60, left % 60);
    Some(if minutes > 0 {
        format!("{minutes}분 {seconds}초 남음")
    } else {
        format!("{seconds}초 남음")
    })
}

async fn cancelled(signal: &mut watch::Receiver<bool>) {
    let _ = signal.wait_for(|stop| *stop).await;
}

#[derive(Clone, Default)]
pub struct FirstLoginChecks(std::sync::Arc<tokio::sync::Mutex<FirstLoginState>>);

#[derive(Default)]
struct FirstLoginState {
    attempts: BTreeMap<(String, String), AccountAttempt>,
    unchecked: HashSet<String>,
}

struct AccountAttempt {
    id: String,
    confirmed: bool,
}

impl FirstLoginState {
    fn observe(&mut self, id: &str) {
        if let Some(attempt) = self.attempts.values_mut().find(|attempt| attempt.id == id) {
            attempt.confirmed = true;
        }
    }

    fn reconcile(&mut self, items: &[ProviderAccountWithStatus]) {
        self.attempts.retain(|key, attempt| {
            let Some(item) = items.iter().find(|item| item.account.id == attempt.id) else {
                return !attempt.confirmed;
            };
            attempt.confirmed = true;
            Self::same_name(item, key)
        });
    }

    fn same_name(item: &ProviderAccountWithStatus, key: &(String, String)) -> bool {
        let account = &item.account;
        let alias = account.display_alias.as_deref().unwrap_or(&account.label);
        account.archived_at.is_none()
            && account.provider_kind.eq_ignore_ascii_case(&key.0)
            && crate::provider_accounts_view::normalize_account_name(alias).to_lowercase() == key.1
    }

    async fn prepare(
        &mut self,
        client: &DeskClient,
        request: &CreateProviderAccountRequest,
        name: String,
        stop: &watch::Receiver<bool>,
    ) -> Result<String, LoginUpdate> {
        use base64::Engine;
        use ring::rand::{SecureRandom, SystemRandom};
        let provider = request.provider_kind.trim().to_ascii_lowercase();
        let key = (provider, name.to_lowercase());
        if self.attempts.contains_key(&key) {
            let list = client
                .list_provider_accounts()
                .await
                .map_err(|_| LoginUpdate::StartFailed)?;
            self.reconcile(&list.accounts);
            if let Some(item) = list
                .accounts
                .iter()
                .find(|item| Self::same_name(item, &key))
            {
                if item.account.enabled
                    && item.account.auth_mode == ProviderAccountAuthMode::SubscriptionCli
                    && self
                        .attempts
                        .get(&key)
                        .is_some_and(|attempt| attempt.id == item.account.id)
                {
                    return Ok(item.account.id.clone());
                }
                return Err(LoginUpdate::NameConflict);
            }
        }
        if *stop.borrow() {
            return Err(LoginUpdate::StartFailed);
        }
        let mut random = [0; 16];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| LoginUpdate::StartFailed)?;
        let id = format!(
            "acct_{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random)
        );
        self.attempts.insert(
            key.clone(),
            AccountAttempt {
                id: id.clone(),
                confirmed: false,
            },
        );
        self.unchecked.insert(id.clone());
        match client
            .create_provider_account_with_id(request, Some(&id))
            .await
        {
            Ok(created) => {
                let created_id = created.account.id;
                if created_id != id {
                    self.unchecked.remove(&id);
                    self.unchecked.insert(created_id.clone());
                }
                self.attempts.insert(
                    key,
                    AccountAttempt {
                        id: created_id.clone(),
                        confirmed: true,
                    },
                );
                Ok(created_id)
            }
            Err(error) if error.api_error_code().as_deref() == Some("account_alias_conflict") => {
                self.attempts.remove(&key);
                self.unchecked.remove(&id);
                Err(LoginUpdate::NameConflict)
            }
            Err(_) => Err(LoginUpdate::StartFailed),
        }
    }

    async fn probe(
        &mut self,
        client: &DeskClient,
        id: &str,
    ) -> Result<ProviderAccountWithStatus, DeskError> {
        self.observe(id);
        let item = client.probe_provider_account_manual(id).await?;
        self.unchecked.remove(id);
        Ok(item)
    }
}

impl FirstLoginChecks {
    pub(crate) async fn list(
        &self,
        client: &DeskClient,
    ) -> Result<desk_protocol::provider_accounts::ProviderAccountsListResponse, DeskError> {
        let mut state = self.0.lock().await;
        let mut list = client.list_provider_accounts().await?;
        state.reconcile(&list.accounts);
        Self::apply_failed_checks(&state.unchecked, &mut list.accounts);
        Ok(list)
    }

    fn apply_failed_checks(
        unchecked: &HashSet<String>,
        accounts: &mut [ProviderAccountWithStatus],
    ) {
        for item in accounts {
            let status = &mut item.status;
            if unchecked.contains(&item.account.id)
                && status.auth_state == AccountAuthState::Ready
                && status.identity_subject.is_none()
                && status.account_email.is_none()
                && status.login_expires_at.is_none()
                && status.isolation_status
                    != Some(desk_protocol::AccountIsolationStatus::IsolatedVerified)
            {
                status.auth_state = AccountAuthState::Error;
                status.verification_state =
                    Some(desk_protocol::AccountVerificationState::Unverified);
            }
        }
    }

    pub(crate) async fn probe(
        &self,
        client: &DeskClient,
        id: &str,
    ) -> Result<ProviderAccountWithStatus, DeskError> {
        let item = client.probe_provider_account_manual(id).await?;
        let mut state = self.0.lock().await;
        state.observe(id);
        state.unchecked.remove(id);
        Ok(item)
    }

    pub(crate) async fn begin_disconnect(&self) -> AccountDisconnect<'_> {
        AccountDisconnect(self.0.lock().await)
    }
}

pub(crate) struct AccountDisconnect<'a>(tokio::sync::MutexGuard<'a, FirstLoginState>);

impl AccountDisconnect<'_> {
    pub(crate) async fn disconnect(
        mut self,
        client: &DeskClient,
        id: &str,
    ) -> Result<(), DeskError> {
        self.0.attempts.retain(|_, attempt| attempt.id != id);
        client.delete_provider_account(id).await?;
        self.0.unchecked.remove(id);
        Ok(())
    }
}

pub struct LoginRunSpec {
    pub first_login: FirstLoginChecks,
    pub client: DeskClient,
    pub account: LoginAccount,
    pub is_remote: bool,
    pub previous: Option<JoinHandle<()>>,
}

pub struct LoginRun {
    stop: watch::Sender<bool>,
    callbacks: mpsc::UnboundedSender<WipedUrl>,
    task: Option<JoinHandle<()>>,
}

impl LoginRun {
    pub fn start(
        runtime: &Handle,
        spec: LoginRunSpec,
        updates: async_channel::Sender<LoginUpdate>,
    ) -> Self {
        let (stop, stop_rx) = watch::channel(false);
        let (callbacks, callbacks_rx) = mpsc::unbounded_channel();
        let task = runtime.spawn(run_login(spec, updates, callbacks_rx, stop_rx));
        Self {
            stop,
            callbacks,
            task: Some(task),
        }
    }

    fn send_callback(&self, callback_url: WipedUrl) {
        let _ = self.callbacks.send(callback_url);
    }

    pub fn stop(mut self) -> Option<JoinHandle<()>> {
        self.stop.send_replace(true);
        self.task.take()
    }
}

impl Drop for LoginRun {
    fn drop(&mut self) {
        self.stop.send_replace(true);
    }
}

fn next_request_id() -> String {
    let seq = REQUEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = chrono::Utc::now().timestamp_micros();
    format!("mac-login-{}-{nanos}-{seq}", std::process::id())
}

async fn run_login(
    spec: LoginRunSpec,
    updates: async_channel::Sender<LoginUpdate>,
    mut callbacks: mpsc::UnboundedReceiver<WipedUrl>,
    mut stop: watch::Receiver<bool>,
) {
    let LoginRunSpec {
        first_login,
        client,
        account,
        is_remote,
        previous,
    } = spec;
    if let Some(previous) = previous {
        let _ = tokio::time::timeout(PREVIOUS_RUN_GRACE, previous).await;
    }
    if *stop.borrow() {
        return;
    }
    let account_id = match account {
        LoginAccount::Existing(id) => {
            let retry = {
                let mut state = first_login.0.lock().await;
                state.observe(&id);
                state.unchecked.contains(&id)
            };
            if *stop.borrow() {
                return;
            }
            if retry && first_login.probe(&client, &id).await.is_err() {
                let _ = updates.send(LoginUpdate::StartFailed).await;
                return;
            }
            id
        }
        LoginAccount::Create(request) => {
            let candidate = request
                .display_alias
                .as_deref()
                .or(request.label.as_deref())
                .unwrap_or("");
            let Ok(name) = crate::provider_accounts_view::validate_new_account_name(
                candidate,
                &[],
                crate::ui_components::nara::NaraDisplayLang::Ko,
            ) else {
                let _ = updates.send(LoginUpdate::StartFailed).await;
                return;
            };
            let mut state = first_login.0.lock().await;
            if *stop.borrow() {
                return;
            }
            let id = match state.prepare(&client, &request, name, &stop).await {
                Ok(id) => id,
                Err(error) => {
                    let _ = updates.send(error).await;
                    return;
                }
            };
            let _ = updates.send(LoginUpdate::Account(id.clone())).await;
            if state.unchecked.contains(&id) && state.probe(&client, &id).await.is_err() {
                let _ = updates.send(LoginUpdate::StartFailed).await;
                return;
            }
            id
        }
    };
    if *stop.borrow() {
        return;
    }
    let session = match client
        .start_provider_login_session(&account_id, &next_request_id(), false)
        .await
    {
        Ok(session) => session,
        Err(_) => {
            let _ = updates.send(LoginUpdate::StartFailed).await;
            return;
        }
    };
    let attempt_id = session.attempt_id.clone();
    let settled = tokio::select! {
        biased;
        () = cancelled(&mut stop) => false,
        settled = follow_attempt(&client, &account_id, session, is_remote, &updates, &mut callbacks) => settled,
    };
    drop(callbacks);
    if !settled || *stop.borrow() {
        let _ = client
            .cancel_provider_login_session(&account_id, &attempt_id)
            .await;
    }
}

async fn relay_callback(
    client: &DeskClient,
    attempt_id: &str,
    callback_url: WipedUrl,
    updates: &async_channel::Sender<LoginUpdate>,
) -> LoginUpdate {
    let _ = updates.send(LoginUpdate::Relay(RelayStatus::Sending)).await;
    let mut outcome = LoginUpdate::Relay(RelayStatus::Failed);
    for attempt in 0..RELAY_TRIES {
        if attempt > 0 {
            tokio::time::sleep(RELAY_RETRY_DELAY).await;
        }
        outcome = relay_update(
            client
                .relay_provider_login_callback(attempt_id, &callback_url.0)
                .await,
        );
        if outcome != LoginUpdate::Relay(RelayStatus::Failed) {
            break;
        }
    }
    drop(callback_url);
    let _ = updates.send(outcome.clone()).await;
    outcome
}

async fn follow_attempt(
    client: &DeskClient,
    account_id: &str,
    mut session: ProviderLoginSessionResponse,
    is_remote: bool,
    updates: &async_channel::Sender<LoginUpdate>,
    callbacks: &mut mpsc::UnboundedReceiver<WipedUrl>,
) -> bool {
    let attempt_id = session.attempt_id.clone();
    let mut listener: Option<CallbackWait> = None;
    let mut listener_tried = false;
    let mut command_tried = false;
    let mut failures = 0;
    let mut poll = tokio::time::interval(POLL_INTERVAL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    poll.tick().await;
    loop {
        let has_code = session.device_user_code.is_some();
        let has_page = session.authorization_url.is_some();
        if is_remote && has_page && !has_code && !listener_tried && !session.state.is_terminal() {
            listener_tried = true;
            listener = open_listener(&session).await;
            let status = if listener.is_some() {
                ListenerStatus::Waiting
            } else {
                ListenerStatus::PasteNeeded
            };
            let _ = updates.send(LoginUpdate::Listener(status)).await;
        }
        if updates
            .send(LoginUpdate::Session(Box::new(session.clone())))
            .await
            .is_err()
        {
            return false;
        }
        if session.state.is_terminal() {
            return true;
        }
        let needs_command = session.state == ProviderLoginAttemptState::AwaitingUser
            && !has_code
            && !has_page
            && matches!(
                session.interaction,
                ProviderLoginInteraction::HostTerminal | ProviderLoginInteraction::CopyCommand
            );
        if needs_command && !command_tried {
            command_tried = true;
            if let Ok(command) = client.account_login_command(account_id).await {
                let text = crate::provider_accounts_view::format_isolated_login_command(&command);
                let _ = updates.send(LoginUpdate::Command(text)).await;
            }
        }
        loop {
            tokio::select! {
                biased;
                captured = async {
                    match listener.as_mut() {
                        Some(wait) => wait.await,
                        None => std::future::pending().await,
                    }
                } => {
                    listener = None;
                    let Ok(captured) = captured else {
                        let _ = updates.send(LoginUpdate::Listener(ListenerStatus::PasteNeeded)).await;
                        continue;
                    };
                    let captured = WipedUrl(captured.into_callback_url());
                    if relay_callback(client, &attempt_id, captured, updates).await
                        == LoginUpdate::Gone
                    {
                        return true;
                    }
                }
                Some(pasted) = callbacks.recv() => {
                    match relay_callback(client, &attempt_id, pasted, updates).await {
                        LoginUpdate::Gone => return true,
                        LoginUpdate::Relay(RelayStatus::Received) => listener = None,
                        _ => {}
                    }
                }
                _ = poll.tick() => {
                    match client.get_provider_login_session_status(account_id, &attempt_id).await {
                        Ok(next) => {
                            failures = 0;
                            session = next;
                            break;
                        }
                        Err(err) => {
                            failures += 1;
                            if is_attempt_gone(&err) || failures >= MAX_POLL_FAILURES {
                                let _ = updates.send(LoginUpdate::Gone).await;
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
}

async fn recheck_account(checks: FirstLoginChecks, client: DeskClient, account_id: String) -> bool {
    checks
        .probe(&client, &account_id)
        .await
        .is_ok_and(|item| item.status.auth_state == AccountAuthState::Ready)
}

pub struct RemoteLoginRequest {
    pub first_login: FirstLoginChecks,
    pub origin: LoginOrigin,
    pub host: LoginHost,
    pub choices: Vec<LoginChoice>,
    pub registry_path: Option<PathBuf>,
    pub client: DeskClient,
    pub runtime: Handle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteLoginEvent {
    TermsAccepted,
    NameRequired {
        origin: LoginOrigin,
        provider_id: String,
        conflict: bool,
    },
    Connected(String),
    Closed {
        origin: LoginOrigin,
        cancelled: bool,
    },
}

struct OpenLogin {
    request: RemoteLoginRequest,
    selected: Option<LoginChoice>,
    terms_pending: bool,
    flow: LoginFlow,
    run: Option<LoginRun>,
    announced: bool,
}

pub struct RemoteLoginModal {
    focus: FocusHandle,
    paste: Entity<BrowserField>,
    theme: ThemeMode,
    open: Option<OpenLogin>,
    previous: Option<JoinHandle<()>>,
    accepted_terms: HashSet<String>,
    updates: Option<Task<()>>,
    recheck: Option<Task<()>>,
    clock: Option<Task<()>>,
    copied: Option<&'static str>,
}

impl EventEmitter<RemoteLoginEvent> for RemoteLoginModal {}

impl RemoteLoginModal {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let paste = cx.new(|cx| BrowserField::new(PASTE_PLACEHOLDER, cx));
        cx.subscribe(&paste, |this, _, _: &FieldSubmitted, cx| {
            this.run_action(LoginAction::SendPaste, cx);
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            paste,
            theme: ThemeMode::Dark,
            open: None,
            previous: None,
            accepted_terms: HashSet::new(),
            updates: None,
            recheck: None,
            clock: None,
            copied: None,
        }
    }

    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        self.theme = theme;
        self.paste
            .update(cx, |field, cx| field.set_theme(theme, cx));
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn reset_accepted_terms(&mut self) {
        self.accepted_terms.clear();
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    pub fn view(&self) -> Option<LoginView> {
        let open = self.open.as_ref()?;
        Some(if open.selected.is_none() {
            LoginView::Pick
        } else if open.terms_pending {
            LoginView::Terms
        } else {
            open.flow.view()
        })
    }

    pub fn open(&mut self, mut request: RemoteLoginRequest, cx: &mut Context<Self>) {
        self.discard(cx);
        let only = (request.choices.len() == 1).then(|| request.choices.remove(0));
        self.open = Some(OpenLogin {
            request,
            selected: None,
            terms_pending: false,
            flow: LoginFlow::default(),
            run: None,
            announced: false,
        });
        if let Some(choice) = only {
            self.pick(choice, cx);
        }
        cx.notify();
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn preview(&mut self, updates: Vec<LoginUpdate>) {
        if let Some(open) = &mut self.open {
            open.terms_pending = false;
            for update in updates {
                open.flow.apply(update);
            }
        }
    }

    fn stop_run(&mut self) {
        let stopped = self
            .open
            .as_mut()
            .and_then(|open| open.run.take())
            .and_then(LoginRun::stop);
        if stopped.is_some() {
            self.previous = stopped;
        }
    }

    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.stop_run();
        self.open = None;
        self.updates = None;
        self.recheck = None;
        self.clock = None;
        self.copied = None;
        self.clear_paste(cx);
        cx.notify();
    }

    fn clear_paste(&self, cx: &mut Context<Self>) {
        self.paste.update(cx, |field, cx| field.clear_and_wipe(cx));
    }

    fn pick(&mut self, choice: LoginChoice, cx: &mut Context<Self>) {
        let needs_name = match &choice.account {
            LoginAccount::Existing(_) => false,
            LoginAccount::Create(request) => {
                let candidate = request
                    .display_alias
                    .as_deref()
                    .or(request.label.as_deref())
                    .unwrap_or("");
                crate::provider_accounts_view::validate_new_account_name(
                    candidate,
                    &[],
                    crate::ui_components::nara::NaraDisplayLang::Ko,
                )
                .is_err()
            }
        };
        if needs_name {
            let Some(origin) = self.open.as_ref().map(|open| open.request.origin) else {
                return;
            };
            let provider_id = choice.provider_id.clone();
            self.discard(cx);
            cx.emit(RemoteLoginEvent::NameRequired {
                origin,
                provider_id,
                conflict: false,
            });
            return;
        }
        let Some(open) = &mut self.open else {
            return;
        };
        open.selected = Some(choice);
        open.terms_pending = open.request.host.terms_id.as_ref().is_some_and(|id| {
            !self.accepted_terms.contains(id)
                && !open
                    .request
                    .registry_path
                    .as_deref()
                    .is_some_and(|path| is_host_subscription_terms_acknowledged(path, id))
        });
        if !open.terms_pending {
            self.start(cx);
        }
        cx.notify();
    }

    fn accept_terms(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        open.terms_pending = false;
        if let Some(id) = open.request.host.terms_id.clone() {
            if let Some(path) = &open.request.registry_path
                && mark_host_subscription_terms_acknowledged(path, &id).is_ok()
            {
                cx.emit(RemoteLoginEvent::TermsAccepted);
            }
            self.accepted_terms.insert(id);
        }
        self.start(cx);
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.clear_paste(cx);
        self.copied = None;
        self.recheck = None;
        self.stop_run();
        let Some(open) = &mut self.open else {
            return;
        };
        let Some(choice) = &open.selected else {
            return;
        };
        open.flow = LoginFlow::default();
        open.announced = false;
        let (tx, rx) = async_channel::unbounded();
        open.run = Some(LoginRun::start(
            &open.request.runtime,
            LoginRunSpec {
                first_login: open.request.first_login.clone(),
                client: open.request.client.clone(),
                account: choice.account.clone(),
                is_remote: open.request.host.is_remote(),
                previous: self.previous.take(),
            },
            tx,
        ));
        self.updates = Some(cx.spawn(async move |this, cx| {
            while let Ok(update) = rx.recv().await {
                if this.update(cx, |this, cx| this.apply(update, cx)).is_err() {
                    break;
                }
            }
        }));
        self.clock = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let ticking = this.update(cx, |this, cx| {
                    let ticking = this.view().is_some_and(|view| {
                        !matches!(
                            view,
                            LoginView::Connected | LoginView::Failed | LoginView::Expired
                        )
                    });
                    if matches!(
                        this.view(),
                        Some(LoginView::DeviceLink | LoginView::DeviceCode)
                    ) {
                        cx.notify();
                    }
                    ticking
                });
                if !ticking.unwrap_or(false) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn apply(&mut self, update: LoginUpdate, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        if update == LoginUpdate::NameConflict
            && let Some(choice) = &open.selected
        {
            let event = RemoteLoginEvent::NameRequired {
                origin: open.request.origin,
                provider_id: choice.provider_id.clone(),
                conflict: true,
            };
            self.discard(cx);
            cx.emit(event);
            return;
        }
        if let LoginUpdate::Account(id) = &update
            && let Some(choice) = &mut open.selected
        {
            choice.account = LoginAccount::Existing(id.clone());
        }
        open.flow.apply(update);
        match open.flow.view() {
            LoginView::Connected if !open.announced => {
                open.announced = true;
                if let Some(LoginChoice {
                    account: LoginAccount::Existing(account_id),
                    ..
                }) = &open.selected
                {
                    cx.emit(RemoteLoginEvent::Connected(account_id.clone()));
                }
            }
            LoginView::Cancelled => {
                self.finish(true, cx);
                return;
            }
            _ => {}
        }
        if !matches!(
            self.view(),
            Some(LoginView::Authorize | LoginView::Verifying)
        ) {
            self.clear_paste(cx);
        }
        cx.notify();
    }

    fn finish(&mut self, cancelled: bool, cx: &mut Context<Self>) {
        let Some(origin) = self.open.as_ref().map(|open| open.request.origin) else {
            return;
        };
        self.discard(cx);
        cx.emit(RemoteLoginEvent::Closed { origin, cancelled });
    }

    fn recheck(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else {
            return;
        };
        let Some(LoginChoice {
            account: LoginAccount::Existing(account_id),
            ..
        }) = &open.selected
        else {
            return;
        };
        let probe = open.request.runtime.spawn(recheck_account(
            open.request.first_login.clone(),
            open.request.client.clone(),
            account_id.clone(),
        ));
        open.flow.begin_recheck();
        if open.flow.command.is_none() {
            self.stop_run();
            self.updates = None;
        }
        self.recheck = Some(cx.spawn(async move |this, cx| {
            let confirmed = probe.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.apply(LoginUpdate::Rechecked(confirmed), cx);
            });
        }));
        cx.notify();
    }

    fn copy(&mut self, text: Option<String>, notice: &'static str, cx: &mut Context<Self>) {
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.copied = Some(notice);
            cx.notify();
        }
    }

    pub fn run_action(&mut self, action: LoginAction, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        match action {
            LoginAction::AcceptTerms => self.accept_terms(cx),
            LoginAction::CopyCode | LoginAction::OpenDevicePage => {
                let code = open.flow.device_code().map(str::to_string);
                let page = open.flow.device_url();
                self.copy(code, "코드를 복사했어요", cx);
                if action == LoginAction::OpenDevicePage
                    && let Some(url) = page
                {
                    cx.open_url(&url);
                }
            }
            LoginAction::CopyCommand => {
                let command = open.flow.command.clone();
                self.copy(command, "명령을 복사했어요", cx);
            }
            LoginAction::OpenAuthorizePage => {
                if let Some(url) = open.flow.authorize_url() {
                    cx.open_url(&url);
                }
            }
            LoginAction::SendPaste => self.send_paste(cx),
            LoginAction::Retry => self.start(cx),
            LoginAction::Recheck => self.recheck(cx),
            LoginAction::Cancel => {
                let started = !matches!(self.view(), Some(LoginView::Pick | LoginView::Terms));
                self.finish(started, cx);
            }
            LoginAction::Close => self.finish(false, cx),
        }
    }

    fn send_paste(&mut self, cx: &mut Context<Self>) {
        if self.view() != Some(LoginView::Authorize) {
            return;
        }
        let pasted = WipedUrl(self.paste.read(cx).text().trim().to_string());
        self.clear_paste(cx);
        let Some(open) = &mut self.open else {
            return;
        };
        if pasted.0.is_empty() {
            open.flow.apply(LoginUpdate::Relay(RelayStatus::Invalid));
        } else if let Some(run) = &open.run {
            open.flow.apply(LoginUpdate::Relay(RelayStatus::Sending));
            run.send_callback(pasted);
        }
        cx.notify();
    }

    fn dismiss_by_key(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        let buttons = self
            .view()
            .map(|view| login_buttons(view, open.flow.paste_open(), open.request.origin))
            .unwrap_or_default();
        let action = buttons
            .iter()
            .map(|button| button.action)
            .find(|action| matches!(action, LoginAction::Cancel | LoginAction::Close))
            .unwrap_or(LoginAction::Close);
        self.run_action(action, cx);
    }

    fn render_body(
        &self,
        view: LoginView,
        open: &OpenLogin,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let host = &open.request.host.label;
        let provider = open
            .selected
            .as_ref()
            .map(|choice| choice.display_name.clone())
            .unwrap_or_default();
        let body = div().w_full().flex().flex_col().gap(px(space::S3U));
        match view {
            LoginView::Pick => {
                body.children(open.request.choices.iter().enumerate().map(|(ix, choice)| {
                    let picked = choice.clone();
                    dialog_row(
                        ("remote-login-pick", ix),
                        &choice.display_name,
                        None,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick(picked.clone(), cx);
                    }))
                }))
            }
            LoginView::Terms => body
                .child(dialog_text(
                    "내 구독을 이 컴퓨터에서 써도 되는지 약관을 확인해 주세요.",
                    palette,
                ))
                .child(dialog_hint(
                    format!("{host}에서는 처음 한 번만 물어요."),
                    palette,
                )),
            LoginView::Starting | LoginView::HostWait => {
                body.child(dialog_text("로그인을 준비하는 중", palette))
            }
            LoginView::Verifying => body.child(dialog_text("계정을 확인하는 중", palette)),
            LoginView::DeviceLink | LoginView::DeviceCode => {
                let left = open
                    .flow
                    .session
                    .as_ref()
                    .and_then(|s| remaining_label(&s.expires_at, chrono::Utc::now()));
                body.child(dialog_text("브라우저에서 이 코드를 넣어 주세요.", palette))
                    .child(
                        render_sunk_section(palette)
                            .items_center()
                            .child(dialog_hint("기기 코드", palette).flex().justify_center())
                            .child(
                                div()
                                    .max_w_full()
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(type_scale::DISPLAY))
                                    .line_height(px(type_scale::LH_DISPLAY))
                                    .text_color(rgb(palette.fg))
                                    .child(open.flow.device_code().unwrap_or_default().to_string()),
                            )
                            .children(
                                left.map(|left| dialog_hint(left, palette).flex().justify_center()),
                            ),
                    )
                    .child(dialog_hint(
                        "로그인을 마치면 여기서 자동으로 이어져요.",
                        palette,
                    ))
            }
            LoginView::Authorize => {
                let paste_open = open.flow.paste_open();
                body.child(dialog_text("브라우저에서 로그인해 주세요.", palette))
                    .when(!paste_open, |body| {
                        body.child(dialog_hint(
                            "로그인을 마치면 여기서 자동으로 이어져요.",
                            palette,
                        ))
                    })
                    .child(self.render_paste_section(open, palette, cx))
            }
            LoginView::Command => body
                .child(dialog_text(
                    format!("{host}의 터미널에서 이 명령을 실행해 주세요."),
                    palette,
                ))
                .child(
                    render_sunk_section(palette).child(
                        div()
                            .w_full()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(open.flow.command.clone().unwrap_or_default()),
                    ),
                ),
            LoginView::Connected => body.child(dialog_result(
                Some(IconName::Check),
                "연결됐어요",
                format!("이제 {host}에서 {provider} 계정을 써요."),
                palette,
            )),
            LoginView::Unconfirmed | LoginView::Stale => body.child(dialog_result(
                None,
                "로그인됐는지 확인하지 못했어요",
                "로그인을 마쳤다면 다시 확인해 주세요.",
                palette,
            )),
            LoginView::Failed => body.child(dialog_failure(
                "로그인하지 못했어요",
                if open.flow.start_failed {
                    "로그인을 시작하지 못했어요. 다시 시도하면 새로 시작해요."
                } else {
                    "브라우저에서 로그인을 허용하지 않았어요. 다시 시도하면 새로 시작해요."
                },
                palette,
            )),
            LoginView::Expired => body.child(dialog_result(
                None,
                "시간이 지나 로그인이 끝났어요",
                "5분 안에 마치면 돼요. 다시 시도하면 새 코드나 주소를 받아요.",
                palette,
            )),
            LoginView::Cancelled => body.child(dialog_text(CANCELLED_NOTICE, palette)),
        }
    }

    fn render_paste_section(
        &self,
        open: &OpenLogin,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let expanded = open.flow.paste_open();
        let message = match open.flow.relay {
            Some(RelayStatus::Invalid) => {
                Some("주소가 맞지 않아요. 브라우저 주소창의 주소를 그대로 붙여 주세요.")
            }
            Some(RelayStatus::Failed) => Some("주소를 보내지 못했어요. 다시 붙여 주세요."),
            _ => None,
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                disclosure_row(
                    "remote-login-paste-toggle",
                    "직접 주소 붙여넣기",
                    expanded,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(open) = &mut this.open {
                        open.flow.paste_open = !open.flow.paste_open;
                    }
                    this.clear_paste(cx);
                    cx.notify();
                })),
            )
            .when(expanded, |section| {
                section
                    .child(div().w_full().flex().child(self.paste.clone()))
                    .child(dialog_hint(
                        message.unwrap_or(
                            "자동으로 이어지지 않을 때만 써요. 로그인한 뒤 브라우저 주소창의 주소를 그대로 붙여 주세요.",
                        ),
                        palette,
                    ))
            })
    }
}

impl Render for RemoteLoginModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let shell = dialog_shell("remote-login-modal", palette)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !this.paste.read(cx).is_composing() {
                    this.dismiss_by_key(cx);
                    cx.stop_propagation();
                }
            }));
        let (Some(open), Some(view)) = (&self.open, self.view()) else {
            return shell;
        };
        let title = match &open.selected {
            Some(choice) => format!("{} 로그인", choice.display_name),
            None => "어떤 AI에 로그인할까요?".to_string(),
        };
        let buttons = login_buttons(view, open.flow.paste_open(), open.request.origin);
        shell
            .child(dialog_title(title, Some(&open.request.host.label), palette))
            .child(self.render_body(view, open, palette, cx))
            .children(self.copied.map(|notice| dialog_hint(notice, palette)))
            .child(dialog_buttons(
                buttons,
                palette,
                cx.listener(|this, action: &LoginAction, _, cx| this.run_action(*action, cx)),
            ))
    }
}

pub(crate) fn dialog_shell(id: &'static str, palette: &'static ThemePalette) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .w_full()
        .max_w(px(dim::legacy::D420))
        .max_h_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .p(px(space::S5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .shadow(palette.lift_2())
}

pub(crate) fn dialog_title(
    title: impl Into<SharedString>,
    subtitle: Option<&str>,
    palette: &'static ThemePalette,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .w_full()
                .text_size(px(type_scale::H2))
                .line_height(px(type_scale::LH_H2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title.into()),
        )
        .children(subtitle.map(|text| dialog_hint(text.to_string(), palette).truncate()))
}

pub(crate) fn dialog_text(text: impl Into<SharedString>, palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .text_size(px(type_scale::BODY))
        .line_height(px(type_scale::LH_BODY))
        .text_color(rgb(palette.fg2))
        .child(text.into())
}

pub(crate) fn dialog_hint(text: impl Into<SharedString>, palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg3))
        .child(text.into())
}

fn result_block(
    icon: Option<(IconName, u32)>,
    title: &'static str,
    detail: impl Into<SharedString>,
    palette: &'static ThemePalette,
) -> Div {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(space::S2U))
        .children(icon.map(|(icon, color)| {
            div()
                .flex_shrink_0()
                .child(icon_svg(icon, type_scale::H2, rgb(color).into()))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(dialog_text(title, palette).text_color(rgb(palette.fg)))
                .child(dialog_hint(detail, palette)),
        )
}

pub(crate) fn dialog_result(
    icon: Option<IconName>,
    title: &'static str,
    detail: impl Into<SharedString>,
    palette: &'static ThemePalette,
) -> Div {
    result_block(icon.map(|icon| (icon, palette.fg2)), title, detail, palette)
}

pub(crate) fn dialog_failure(
    title: &'static str,
    detail: impl Into<SharedString>,
    palette: &'static ThemePalette,
) -> Div {
    result_block(
        Some((IconName::Alert, palette.failed)),
        title,
        detail,
        palette,
    )
}

pub(crate) fn dialog_row(
    id: impl Into<gpui::ElementId>,
    title: &str,
    detail: Option<&str>,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .rounded(px(radius::LG))
        .border_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.s2))
        .hover(|style| style.bg(rgb(palette.s3)))
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    dialog_text(title.to_string(), palette)
                        .truncate()
                        .text_color(rgb(palette.fg)),
                )
                .children(detail.map(|text| dialog_hint(text.to_string(), palette))),
        )
        .child(icon_svg(
            IconName::ChevronRight,
            type_scale::UI,
            rgb(palette.fg3).into(),
        ))
}

pub(crate) fn disclosure_row(
    id: &'static str,
    label: &'static str,
    expanded: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .py(px(space::S1U))
        .cursor_pointer()
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg2))
        .child(icon_svg(
            if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            },
            type_scale::UI,
            rgb(palette.fg3).into(),
        ))
        .child(label)
}

pub(crate) fn dialog_buttons<A: 'static>(
    buttons: Vec<DialogButton<A>>,
    palette: &'static ThemePalette,
    on_action: impl Fn(&A, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let on_action = std::rc::Rc::new(on_action);
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .flex_shrink_0()
        .justify_end()
        .gap(px(space::S2U))
        .children(buttons.into_iter().rev().map(|button| {
            let handler = on_action.clone();
            let action = button.action;
            if button.primary {
                render_primary_button(button.id, button.label, palette, true)
            } else {
                render_secondary_button(button.id, button.label, palette)
            }
            .on_click(move |_, window, cx| handler(&action, window, cx))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn session(extra: Value) -> ProviderLoginSessionResponse {
        let mut body = json!({
            "attemptId": "attempt-1",
            "accountId": "account-1",
            "state": "awaiting_user",
            "interaction": "host_browser",
            "expiresAt": (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
            "verificationState": "unverified",
        });
        for (key, value) in extra.as_object().expect("object") {
            body[key] = value.clone();
        }
        serde_json::from_value(body).expect("login session")
    }

    fn flow(extra: Value) -> LoginFlow {
        let mut flow = LoginFlow::default();
        flow.apply(LoginUpdate::Session(Box::new(session(extra))));
        flow
    }

    fn labels(flow: &LoginFlow, origin: LoginOrigin) -> Vec<&'static str> {
        let buttons = login_buttons(flow.view(), flow.paste_open(), origin);
        assert!(buttons.len() <= 3);
        assert!(buttons.iter().filter(|button| button.primary).count() <= 1);
        buttons.iter().map(|button| button.label).collect()
    }

    fn http_error(status: u16, code: &str) -> DeskError {
        DeskError::HttpStatus {
            status,
            message: json!({ "error": { "code": code } }).to_string(),
        }
    }

    fn account(provider: &str, auth_state: &str, auth_mode: &str) -> ProviderAccountWithStatus {
        serde_json::from_value(json!({
            "account": {
                "id": format!("{provider}-1"),
                "providerKind": provider,
                "label": provider,
                "authMode": auth_mode,
                "profileIsolation": "isolated_dir",
                "priority": 0,
                "enabled": true,
                "createdAt": "2026-12-28T00:00:00Z",
                "updatedAt": "2026-12-28T00:00:00Z",
            },
            "status": { "accountId": format!("{provider}-1"), "authState": auth_state },
        }))
        .expect("account")
    }

    enum Interruption {
        LostResponse,
        Removed,
        Disconnected,
        Renamed,
        TakenName,
        FailedProbe,
    }

    async fn interrupted_first_login(interruption: Interruption) {
        use crate::test_http::{Server, respond};
        let server = Server::new().await;
        let checks = FirstLoginChecks::default();
        let start = |existing: Option<&str>| {
            let (updates, events) = async_channel::unbounded();
            let spec = LoginRunSpec {
                first_login: checks.clone(),
                client: server.client.clone(),
                account: if let Some(id) = existing {
                    LoginAccount::Existing(id.into())
                } else {
                    LoginAccount::Create(CreateProviderAccountRequest {
                        provider_kind: "fourth".into(),
                        label: Some("Studio".into()),
                        display_alias: Some("Studio".into()),
                        auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                        profile_isolation: Some("isolated_dir".into()),
                        api_key: None,
                        endpoint_url: None,
                        default_model: None,
                        default_effort: None,
                    })
                },
                is_remote: false,
                previous: None,
            };
            (LoginRun::start(&Handle::current(), spec, updates), events)
        };
        let base = "/api/provider-accounts";
        let (attempt, events) = start(None);
        let (create, body) = server.post(base).await;
        let mut item = account("fourth", "ready", "subscription_cli");
        assert_eq!(body["displayAlias"], "Studio");
        let id = body["id"].as_str().expect("first account id").to_owned();
        item.account.id = id.clone();
        item.status.account_id = id.clone();
        item.account.display_alias = Some("Studio".into());
        item.status.verification_state = Some(desk_protocol::AccountVerificationState::Verified);
        let probe = format!("{base}/{id}/probe?refresh=manual");
        let mut other = item.clone();
        other.account.id = "other".into();
        other.status.account_id = "other".into();
        other.account.display_alias = Some("Elsewhere".into());
        let list = json!({"accounts": [other, item]}).to_string();
        let pending = if !matches!(interruption, Interruption::FailedProbe) {
            drop(create);
            assert_eq!(events.recv().await.unwrap(), LoginUpdate::StartFailed);
            attempt.stop().unwrap().await.unwrap();
            let (loaded, ()) = tokio::join!(checks.list(&server.client), async {
                let (socket, _) = server.request("GET", base).await;
                respond(socket, "200 OK", &list).await;
            });
            let loaded = loaded.unwrap();
            assert!(ProviderAccountsViewState::is_account_usable(
                &loaded.accounts[0]
            ));
            assert!(!ProviderAccountsViewState::is_account_usable(
                &loaded.accounts[1]
            ));
            if matches!(interruption, Interruption::Disconnected) {
                let (reply, ()) = tokio::join!(
                    checks
                        .begin_disconnect()
                        .await
                        .disconnect(&server.client, &id),
                    async {
                        let (socket, _) = server.request("DELETE", &format!("{base}/{id}")).await;
                        drop(socket);
                    }
                );
                assert!(reply.is_err());
                let (retry, updates) = start(None);
                let (fresh, next) = server.post(base).await;
                let new_id = next["id"].as_str().unwrap().to_owned();
                assert_ne!(new_id, id);
                item.account.id = new_id.clone();
                item.status.account_id = new_id.clone();
                respond(fresh, "200 OK", &json!(item).to_string()).await;
                assert_eq!(
                    updates.recv().await.unwrap(),
                    LoginUpdate::Account(new_id.clone())
                );
                let (check, _) = server
                    .post(&format!("{base}/{new_id}/probe?refresh=manual"))
                    .await;
                respond(check, "503 Unavailable", "{}").await;
                assert_eq!(updates.recv().await.unwrap(), LoginUpdate::StartFailed);
                retry.stop().unwrap().await.unwrap();
                server.no_more();
                return;
            }
            if matches!(interruption, Interruption::Removed) {
                let (existing, result) = start(Some(&id));
                let (check, _) = server.post(&probe).await;
                respond(check, "200 OK", &json!(item).to_string()).await;
                let (login, _) = server.post(&format!("{base}/{id}/login-command")).await;
                respond(login, "503 Unavailable", "{}").await;
                assert_eq!(result.recv().await.unwrap(), LoginUpdate::StartFailed);
                existing.stop().unwrap().await.unwrap();
            }
            start(None)
        } else {
            respond(create, "200 OK", &json!(item).to_string()).await;
            let (socket, _) = server.post(&probe).await;
            let cancelled = attempt.stop().unwrap();
            let retry = start(None);
            respond(socket, "503 Unavailable", "{}").await;
            cancelled.await.unwrap();
            retry
        };
        let (retry, updates) = pending;
        let (lookup, _) = server.request("GET", base).await;
        if matches!(interruption, Interruption::Removed | Interruption::Renamed) {
            let accounts = if matches!(interruption, Interruption::Renamed) {
                item.account.display_alias = Some("Renamed".into());
                item.account.enabled = false;
                vec![item]
            } else {
                Vec::new()
            };
            respond(lookup, "200 OK", &json!({"accounts":accounts}).to_string()).await;
            let (fresh, next) = tokio::select! {
                created = server.post(base) => created,
                early = updates.recv() => panic!("free name rejected: {early:?}"),
            };
            assert_ne!(next["id"].as_str().unwrap(), id);
            assert_eq!(next["displayAlias"], "Studio");
            respond(
                fresh,
                "409 Conflict",
                r#"{"error":{"code":"account_alias_conflict"}}"#,
            )
            .await;
            assert_eq!(updates.recv().await.unwrap(), LoginUpdate::NameConflict);
            retry.stop().unwrap().await.unwrap();
            server.no_more();
            return;
        }
        if matches!(interruption, Interruption::TakenName) {
            other.account.display_alias = Some("Studio".into());
            respond(lookup, "200 OK", &json!({"accounts":[other]}).to_string()).await;
            assert_eq!(updates.recv().await.unwrap(), LoginUpdate::NameConflict);
            retry.stop().unwrap().await.unwrap();
            server.no_more();
            return;
        }
        respond(lookup, "200 OK", &list).await;
        let (check, _) = server.post(&probe).await;
        item.status.auth_state = AccountAuthState::NeedsLogin;
        respond(check, "200 OK", &json!(item).to_string()).await;
        assert_eq!(
            updates.recv().await.unwrap(),
            LoginUpdate::Account(id.clone())
        );
        let (login, _) = server.post(&format!("{base}/{id}/login-command")).await;
        respond(login, "503 Unavailable", "{}").await;
        assert_eq!(updates.recv().await.unwrap(), LoginUpdate::StartFailed);
        retry.stop().unwrap().await.unwrap();
        let (loaded, ()) = tokio::join!(checks.list(&server.client), async {
            let (socket, _) = server.request("GET", base).await;
            respond(socket, "200 OK", &list).await;
        });
        assert!(ProviderAccountsViewState::is_account_usable(
            &loaded.unwrap().accounts[1]
        ));
        server.no_more();
    }

    #[tokio::test]
    async fn lost_create_reply_does_not_make_the_account_ready() {
        tokio::time::timeout(
            Duration::from_secs(5),
            interrupted_first_login(Interruption::LostResponse),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn lost_creation_then_removed_uses_a_new_profile_id() {
        tokio::time::timeout(
            Duration::from_secs(5),
            interrupted_first_login(Interruption::Removed),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn missing_disconnect_response_retires_the_profile_before_retry() {
        tokio::time::timeout(
            Duration::from_secs(5),
            interrupted_first_login(Interruption::Disconnected),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn renamed_account_releases_the_previous_name_on_first_try() {
        tokio::time::timeout(
            Duration::from_secs(5),
            interrupted_first_login(Interruption::Renamed),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn retry_never_signs_into_another_account_with_the_same_name() {
        tokio::time::timeout(
            Duration::from_secs(5),
            interrupted_first_login(Interruption::TakenName),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn retry_during_cancel_rechecks_the_account_instead_of_creating_it_again() {
        tokio::time::timeout(
            Duration::from_secs(5),
            interrupted_first_login(Interruption::FailedProbe),
        )
        .await
        .unwrap();
    }

    #[test]
    fn server_state_alone_decides_the_view_and_its_buttons() {
        let page = "https://login.example.com/authorize";
        let cases = [
            (json!({ "state": "starting" }), vec!["취소"]),
            (
                json!({ "deviceUserCode": "ABCD-1234", "deviceVerificationUrl": page }),
                vec!["코드 복사하고 열기", "코드만 복사", "취소"],
            ),
            (
                json!({ "deviceUserCode": "ABCD-1234", "deviceVerificationUrl": "https://user@evil.example" }),
                vec!["코드만 복사", "취소"],
            ),
            (
                json!({ "authorizationUrl": page }),
                vec!["브라우저에서 로그인", "취소"],
            ),
            (json!({ "state": "verifying" }), vec!["취소"]),
            (
                json!({ "state": "succeeded", "verificationState": "verified" }),
                vec!["대화로 돌아가기"],
            ),
            (json!({ "state": "succeeded" }), vec!["다시 확인", "닫기"]),
            (json!({ "state": "failed" }), vec!["다시 시도", "닫기"]),
            (json!({ "state": "expired" }), vec!["다시 시도", "닫기"]),
        ];
        for (extra, expected) in cases {
            assert_eq!(
                labels(&flow(extra.clone()), LoginOrigin::Composer),
                expected,
                "{extra}"
            );
        }
        let connected = flow(json!({ "state": "succeeded", "verificationState": "verified" }));
        assert_eq!(labels(&connected, LoginOrigin::Settings), ["닫기"]);
    }

    #[test]
    fn only_plain_https_pages_are_opened() {
        for bad in [
            "http://login.example.com",
            "https://",
            "https://user:pw@login.example.com",
            "https://login.example.com/\u{7}",
            "https://login.example.com\\@evil.example",
            "javascript:alert(1)",
        ] {
            assert_eq!(safe_login_url(Some(bad)), None, "{bad}");
        }
        assert!(safe_login_url(Some("https://login.example.com/a?next=x@y")).is_some());
    }

    #[tokio::test]
    async fn busy_callback_port_opens_the_paste_field() {
        let busy = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = busy.local_addr().expect("addr").port();
        let page = format!(
            "https://login.example.com/authorize?state=s1&redirect_uri=http%3A%2F%2F127.0.0.1%3A{port}%2Fcallback"
        );
        let pending = session(json!({ "authorizationUrl": page }));
        assert!(open_listener(&pending).await.is_none());

        let mut flow = LoginFlow::default();
        flow.apply(LoginUpdate::Session(Box::new(pending.clone())));
        flow.apply(LoginUpdate::Listener(ListenerStatus::PasteNeeded));
        assert_eq!(
            labels(&flow, LoginOrigin::Settings),
            ["주소 보내기", "브라우저에서 로그인", "취소"]
        );

        drop(busy);
        let listener = open_listener(&pending).await.expect("free port");
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_err());
        drop(listener);
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("released port");
    }

    #[test]
    fn lost_attempts_offer_recovery_instead_of_failure() {
        for gone in [
            http_error(404, "login_attempt_not_found"),
            http_error(409, "login_attempt_stale"),
            http_error(403, "forbidden"),
        ] {
            assert!(is_attempt_gone(&gone), "{gone:?}");
        }
        assert!(!is_attempt_gone(&http_error(409, "other_conflict")));
        assert!(!is_attempt_gone(&http_error(503, "unavailable")));

        let mut flow = flow(json!({}));
        flow.apply(LoginUpdate::Gone);
        assert_eq!(flow.view(), LoginView::Stale);
        assert_eq!(
            labels(&flow, LoginOrigin::Settings),
            ["다시 시도", "다시 확인", "닫기"]
        );
        flow.begin_recheck();
        assert_eq!(flow.view(), LoginView::Verifying);
        flow.apply(LoginUpdate::Rechecked(false));
        assert_eq!(flow.view(), LoginView::Stale);
        flow.apply(LoginUpdate::Command("login".to_string()));
        assert_eq!(flow.view(), LoginView::Stale);
        flow.begin_recheck();
        assert_eq!(flow.view(), LoginView::Verifying);
        flow.apply(LoginUpdate::Rechecked(false));
        assert_eq!(flow.view(), LoginView::Command);
        flow.apply(LoginUpdate::Rechecked(true));
        assert_eq!(flow.view(), LoginView::Connected);
    }

    #[test]
    fn unknown_providers_gate_the_composer_like_known_ones() {
        let capable: ProviderAccountCapabilities =
            serde_json::from_value(json!({ "officialLogin": true })).expect("capabilities");
        let same = |raw: &str| raw.to_string();
        for provider in ["claude", "codex", "agy", "fourth_cli"] {
            let capabilities = BTreeMap::from([(provider.to_string(), capable)]);
            let check = |state: &str, installed: bool, logged_in: Value| -> Vec<SetupCheck> {
                serde_json::from_value(json!([{
                    "id": provider,
                    "state": state,
                    "installed": installed,
                    "loggedIn": logged_in,
                }]))
                .expect("checks")
            };
            let checks = |logged_in: Value| check("warning", true, logged_in);
            let read = |accounts: &[ProviderAccountWithStatus], checks: Option<&[SetupCheck]>| {
                start_readiness(
                    &HostAccounts {
                        accounts,
                        capabilities: &capabilities,
                        checks,
                        live_without_login: false,
                    },
                    same,
                )
            };
            let signed_out = checks(json!(false));
            let mut first = account(provider, "ready", "subscription_cli");
            first.status.verification_state =
                Some(desk_protocol::AccountVerificationState::Verified);
            let unchecked = HashSet::from([first.account.id.clone()]);
            let mut affected = [first.clone()];
            FirstLoginChecks::apply_failed_checks(&unchecked, &mut affected);
            assert!(read(&affected, Some(&signed_out)).locks_send());
            let mut other = account(provider, "ready", "api_key");
            other.account.id = "other".to_string();
            let mut mixed = [first.clone(), other];
            FirstLoginChecks::apply_failed_checks(&unchecked, &mut mixed);
            assert_eq!(read(&mixed, Some(&signed_out)), StartReadiness::Ready);
            first.status.account_email = Some("linked@example.com".to_string());
            let mut confirmed = [first, account(provider, "expiring", "subscription_cli")];
            FirstLoginChecks::apply_failed_checks(&unchecked, &mut confirmed);
            assert!(
                confirmed
                    .iter()
                    .all(ProviderAccountsViewState::is_account_usable)
            );
            assert_eq!(read(&[], None), StartReadiness::Checking);
            assert_eq!(read(&[], Some(&signed_out)), StartReadiness::Missing);
            assert_eq!(
                read(
                    &[account(provider, "needs_login", "subscription_cli")],
                    Some(&signed_out)
                ),
                StartReadiness::Missing
            );
            for mode in ["subscription_cli", "api_key"] {
                assert_eq!(
                    read(&[account(provider, "ready", mode)], Some(&signed_out)),
                    StartReadiness::Ready
                );
            }
            assert_eq!(read(&[], Some(&checks(json!(true)))), StartReadiness::Ready);
            for (state, installed, expected) in [
                ("ok", true, StartReadiness::Ready),
                ("warning", true, StartReadiness::Unverified),
                ("error", true, StartReadiness::Unverified),
                ("missing", false, StartReadiness::Missing),
            ] {
                assert_eq!(
                    read(&[], Some(&check(state, installed, Value::Null))),
                    expected,
                    "{state}"
                );
            }
            assert!(matches!(
                login_account_for(provider, capable, &[], same),
                LoginAccount::Create(request) if request.provider_kind == provider
            ));
            assert_eq!(
                login_account_for(
                    provider,
                    capable,
                    &[account(provider, "needs_login", "subscription_cli")],
                    same
                ),
                LoginAccount::Existing(format!("{provider}-1"))
            );
        }
        assert!(
            StartReadiness::Missing.locks_send() && StartReadiness::Missing.shows_banner(false)
        );
        for open in [
            StartReadiness::Checking,
            StartReadiness::Ready,
            StartReadiness::Unverified,
        ] {
            assert!(!open.locks_send());
        }
    }
}
