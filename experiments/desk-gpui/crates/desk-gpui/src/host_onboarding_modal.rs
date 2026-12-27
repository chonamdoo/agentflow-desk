use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent, Task,
    Window, div, px, rgb,
};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use crate::cli::DEFAULT_REMOTE_ATTACH_PORT;
use crate::cloud_targets::{
    CloudHostProfile, CloudHostsRegistry, DEFAULT_SSH_PORT, ParsedSshAddress,
    parse_ssh_address_input, upsert_cloud_host_profile,
};
use crate::features::qa::browser_field::{BrowserField, FieldSubmitted};
use crate::icons::{IconName, icon_svg};
use crate::remote_attach::{
    HostOnboardingProbeOutcome, HostOnboardingProbeStep, RemoteAttachOptions,
    accept_verified_host_fingerprint, probe_host_onboarding,
};
use crate::remote_login_modal::{
    DialogButton, dialog_buttons, dialog_failure, dialog_hint, dialog_result, dialog_row,
    dialog_shell, dialog_text, dialog_title, disclosure_row,
};
use crate::theme::{ThemeMode, ThemePalette, space, type_scale};
use crate::ui_components::render_sunk_section;

const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);
const GUIDE_BASE: &str = "https://github.com/chonamdoo/agentflow-desk/blob/main/deploy/vm";
const COST_NOTE: &str = "만들기 전에 비용을 알려 드리고 한 번 더 물어요.";
const PROBE_STEPS: [(HostOnboardingProbeStep, &str); 4] = [
    (HostOnboardingProbeStep::LocateHost, "컴퓨터 찾기"),
    (HostOnboardingProbeStep::MintAttachCode, "일회용 코드 받기"),
    (HostOnboardingProbeStep::OpenTunnel, "연결 열기"),
    (HostOnboardingProbeStep::VerifyServer, "같은 서버인지 확인"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudKind {
    Gcp,
    Aws,
    LinuxMini,
}

impl CloudKind {
    pub const ALL: [Self; 3] = [Self::Gcp, Self::Aws, Self::LinuxMini];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gcp => "GCP",
            Self::Aws => "AWS",
            Self::LinuxMini => "Linux 미니서버",
        }
    }

    pub fn pm_can_build(self) -> bool {
        self == Self::Gcp
    }

    pub fn checklist(self) -> Vec<&'static str> {
        let billing = (self != Self::LinuxMini).then_some("클라우드 계정과 결제");
        billing
            .into_iter()
            .chain(["Tailscale 로그인", "데이터를 둘 디스크"])
            .collect()
    }

    fn guide_url(self) -> String {
        let page = if self == Self::Gcp {
            "README.md"
        } else {
            "NON-GCP-HOSTS.md"
        };
        format!("{GUIDE_BASE}/{page}")
    }

    pub fn pm_prompt(self) -> String {
        format!(
            "{}에 Nara를 실행할 컴퓨터를 새로 만들어 줘. 만들기 전에 예상 비용을 먼저 알려 주고, 내가 확인한 뒤에 진행해 줘.",
            self.label()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProbePhase {
    #[default]
    Idle,
    Running(Option<HostOnboardingProbeStep>),
    Done(HostOnboardingProbeOutcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingView {
    Choose,
    Address,
    Testing,
    UnknownHost,
    FingerprintChanged,
    KeyRejected { has_public_key: bool },
    NotFound,
    Verified,
    NewCloud(CloudKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingAction {
    Test,
    TrustHost,
    CopyPublicKey,
    EditAddress,
    SaveAndSwitch,
    SaveOnly,
    AskPm,
    OpenGuide,
    Close,
}

pub fn onboarding_buttons(view: OnboardingView) -> Vec<DialogButton<OnboardingAction>> {
    use OnboardingAction as A;
    let cancel = DialogButton::plain(A::Close, "host-onboarding-cancel", "취소");
    let retry = DialogButton::primary(A::Test, "host-onboarding-retry", "다시 시도");
    match view {
        OnboardingView::Choose | OnboardingView::Testing => vec![cancel],
        OnboardingView::Address => vec![
            DialogButton::primary(A::Test, "host-onboarding-test", "연결 테스트"),
            cancel,
        ],
        OnboardingView::UnknownHost => vec![
            DialogButton::primary(A::TrustHost, "host-onboarding-trust", "맞아요"),
            cancel,
        ],
        OnboardingView::FingerprintChanged => {
            vec![DialogButton::primary(
                A::Close,
                "host-onboarding-close",
                "닫기",
            )]
        }
        OnboardingView::KeyRejected {
            has_public_key: false,
        } => vec![
            retry,
            DialogButton::plain(A::Close, "host-onboarding-close", "닫기"),
        ],
        OnboardingView::KeyRejected {
            has_public_key: true,
        } => vec![
            DialogButton::primary(A::CopyPublicKey, "host-onboarding-copy-key", "공개 키 복사"),
            DialogButton::plain(A::Test, "host-onboarding-retry", "다시 시도"),
            DialogButton::plain(A::Close, "host-onboarding-close", "닫기"),
        ],
        OnboardingView::NotFound => vec![
            retry,
            DialogButton::plain(A::EditAddress, "host-onboarding-edit", "주소 고치기"),
            DialogButton::plain(A::Close, "host-onboarding-close", "닫기"),
        ],
        OnboardingView::Verified => vec![
            DialogButton::primary(
                A::SaveAndSwitch,
                "host-onboarding-save-switch",
                "저장하고 바꾸기",
            ),
            DialogButton::plain(A::SaveOnly, "host-onboarding-save", "저장만"),
        ],
        OnboardingView::NewCloud(kind) if kind.pm_can_build() => vec![
            DialogButton::primary(A::AskPm, "host-onboarding-ask-pm", "PM에게 맡기기"),
            DialogButton::plain(A::OpenGuide, "host-onboarding-guide", "안내 보기"),
            cancel,
        ],
        OnboardingView::NewCloud(_) => vec![
            DialogButton::primary(A::OpenGuide, "host-onboarding-guide", "안내 보기"),
            cancel,
        ],
    }
}

pub fn probe_view(phase: &ProbePhase) -> OnboardingView {
    match phase {
        ProbePhase::Idle => OnboardingView::Address,
        ProbePhase::Running(_) => OnboardingView::Testing,
        ProbePhase::Done(outcome) => match outcome {
            HostOnboardingProbeOutcome::Verified { .. } => OnboardingView::Verified,
            HostOnboardingProbeOutcome::UnknownHost { .. } => OnboardingView::UnknownHost,
            HostOnboardingProbeOutcome::FingerprintMismatch { .. } => {
                OnboardingView::FingerprintChanged
            }
            HostOnboardingProbeOutcome::KeyRejected {
                public_key_line, ..
            } => OnboardingView::KeyRejected {
                has_public_key: !public_key_line.trim().is_empty(),
            },
            HostOnboardingProbeOutcome::Unreachable(_) => OnboardingView::NotFound,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostDraft {
    pub address: ParsedSshAddress,
    pub label: String,
    pub ssh_key: Option<PathBuf>,
    pub attach_port: u16,
}

impl HostDraft {
    pub fn parse(address: &str, label: &str, key: &str, port: &str) -> Result<Self, String> {
        let address = parse_ssh_address_input(address, DEFAULT_SSH_PORT)?;
        let port = port.trim();
        let attach_port = if port.is_empty() {
            DEFAULT_REMOTE_ATTACH_PORT
        } else {
            port.parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or_else(|| "포트는 1~65535 사이 숫자로 적어 주세요.".to_string())?
        };
        let label = label.trim();
        Ok(Self {
            label: if label.is_empty() {
                address.host.clone()
            } else {
                label.to_string()
            },
            ssh_key: resolve_key_path(key),
            attach_port,
            address,
        })
    }

    fn matches(&self, host: &CloudHostProfile) -> bool {
        host.is_host(&self.address.destination(), Some(self.address.port))
    }

    pub fn profile(&self, registry: &CloudHostsRegistry) -> CloudHostProfile {
        let known = registry.hosts.iter().find(|host| self.matches(host));
        CloudHostProfile {
            id: known.map(|host| host.id.clone()).unwrap_or_default(),
            label: self.label.clone(),
            destination: self.address.destination(),
            ssh_key: self.ssh_key.clone(),
            ssh_port: Some(self.address.port),
            attach_port: self.attach_port,
            provider: known.and_then(|host| host.provider.clone()),
            region: known.and_then(|host| host.region.clone()),
            account_or_project: known.and_then(|host| host.account_or_project.clone()),
            gcp_project: known.and_then(|host| host.gcp_project.clone()),
            instance_name: known.and_then(|host| host.instance_name.clone()),
        }
    }

    pub fn save(
        &self,
        path: &Path,
        registry: &CloudHostsRegistry,
    ) -> Result<(CloudHostsRegistry, CloudHostProfile), String> {
        let saved = upsert_cloud_host_profile(path, self.profile(registry))?;
        let profile = saved
            .hosts
            .iter()
            .rev()
            .find(|host| self.matches(host))
            .cloned()
            .ok_or_else(|| "저장한 컴퓨터를 찾지 못했어요.".to_string())?;
        Ok((saved, profile))
    }

    fn attach_options(&self, ssh_bin: PathBuf, device_label: String) -> RemoteAttachOptions {
        RemoteAttachOptions {
            destination: self.address.destination(),
            ssh_key: self.ssh_key.clone(),
            ssh_port: Some(self.address.port),
            known_hosts_path: None,
            remote_attach_port: self.attach_port,
            ssh_bin,
            device_label,
            health_timeout: HEALTH_TIMEOUT,
            #[cfg(test)]
            revoke_on_exit: true,
        }
    }
}

fn resolve_key_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let expanded = raw
        .strip_prefix("~/")
        .and_then(|rest| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(rest)));
    Some(expanded.unwrap_or_else(|| PathBuf::from(raw)))
}

enum ProbeUpdate {
    Step(HostOnboardingProbeStep),
    Done(HostOnboardingProbeOutcome),
}

struct ProbeRun(AbortHandle);

impl Drop for ProbeRun {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn run_probe(
    options: RemoteAttachOptions,
    known_hosts: PathBuf,
    address: ParsedSshAddress,
    trusted_entry: Option<String>,
    updates: async_channel::Sender<ProbeUpdate>,
) {
    if let Some(entry) = trusted_entry {
        let path = known_hosts.clone();
        let accepted =
            tokio::task::spawn_blocking(move || accept_verified_host_fingerprint(&path, &entry))
                .await
                .unwrap_or_else(|err| Err(err.to_string()));
        if let Err(reason) = accepted {
            let _ = updates
                .send(ProbeUpdate::Done(HostOnboardingProbeOutcome::Unreachable(
                    reason,
                )))
                .await;
            return;
        }
    }
    let steps = updates.clone();
    let outcome = probe_host_onboarding(
        &options,
        &known_hosts,
        &address.host,
        address.port,
        move |step| {
            let _ = steps.try_send(ProbeUpdate::Step(step));
        },
    )
    .await;
    let _ = updates.send(ProbeUpdate::Done(outcome)).await;
}

pub struct HostOnboardingRequest {
    pub registry_path: Option<PathBuf>,
    pub known_hosts: Option<PathBuf>,
    pub ssh_bin: PathBuf,
    pub device_label: String,
    pub runtime: Handle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostOnboardingEvent {
    Saved {
        registry: CloudHostsRegistry,
        profile: Box<CloudHostProfile>,
        switch: bool,
    },
    AskPm(String),
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Choose,
    Connect,
    NewCloud(CloudKind),
}

pub struct HostOnboardingModal {
    focus: FocusHandle,
    theme: ThemeMode,
    request: Option<HostOnboardingRequest>,
    page: Page,
    phase: ProbePhase,
    draft: Option<HostDraft>,
    error: Option<String>,
    more_open: bool,
    key_copied: bool,
    address: Entity<BrowserField>,
    label: Entity<BrowserField>,
    key: Entity<BrowserField>,
    port: Entity<BrowserField>,
    probe: Option<ProbeRun>,
    updates: Option<Task<()>>,
}

impl EventEmitter<HostOnboardingEvent> for HostOnboardingModal {}

impl HostOnboardingModal {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| BrowserField::new("afdesk@100.64.0.12", cx));
        cx.subscribe(&address, |this, _, _: &FieldSubmitted, cx| {
            this.run_action(OnboardingAction::Test, cx);
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            theme: ThemeMode::Dark,
            request: None,
            page: Page::Choose,
            phase: ProbePhase::Idle,
            draft: None,
            error: None,
            more_open: false,
            key_copied: false,
            address,
            label: cx.new(|cx| BrowserField::new("내 클라우드", cx)),
            key: cx.new(|cx| BrowserField::new("~/.ssh/id_ed25519", cx)),
            port: cx.new(|cx| BrowserField::new("4327", cx)),
            probe: None,
            updates: None,
        }
    }

    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        self.theme = theme;
        for field in [&self.address, &self.label, &self.key, &self.port] {
            field.update(cx, |field, cx| field.set_theme(theme, cx));
        }
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.request.is_some()
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    pub fn open(&mut self, request: HostOnboardingRequest, cx: &mut Context<Self>) {
        self.reset(cx);
        self.request = Some(request);
        cx.notify();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.request = None;
        self.page = Page::Choose;
        self.phase = ProbePhase::Idle;
        self.draft = None;
        self.error = None;
        self.more_open = false;
        self.key_copied = false;
        self.probe = None;
        self.updates = None;
        for field in [&self.address, &self.label, &self.key, &self.port] {
            field.update(cx, |field, cx| field.set_text("", cx));
        }
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn preview(&mut self, cloud: Option<CloudKind>, phase: ProbePhase) {
        self.page = cloud.map_or(Page::Connect, Page::NewCloud);
        self.phase = phase;
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.is_open() {
            self.reset(cx);
            cx.emit(HostOnboardingEvent::Closed);
            cx.notify();
        }
    }

    pub fn view(&self) -> OnboardingView {
        match self.page {
            Page::Choose => OnboardingView::Choose,
            Page::Connect => probe_view(&self.phase),
            Page::NewCloud(kind) => OnboardingView::NewCloud(kind),
        }
    }

    fn begin_test(&mut self, trusted_entry: Option<String>, cx: &mut Context<Self>) {
        if trusted_entry.is_none() && matches!(self.view(), OnboardingView::Address) {
            let read = |field: &Entity<BrowserField>| field.read(cx).text().to_string();
            match HostDraft::parse(
                &read(&self.address),
                &read(&self.label),
                &read(&self.key),
                &read(&self.port),
            ) {
                Ok(draft) => self.draft = Some(draft),
                Err(reason) => {
                    self.error = Some(reason);
                    cx.notify();
                    return;
                }
            }
        }
        self.error = None;
        self.key_copied = false;
        let (Some(request), Some(draft)) = (&self.request, &self.draft) else {
            return;
        };
        let Some(known_hosts) = request.known_hosts.clone() else {
            self.error = Some("홈 폴더를 찾지 못해 연결을 확인할 수 없어요.".to_string());
            self.phase = ProbePhase::Idle;
            cx.notify();
            return;
        };
        let (tx, rx) = async_channel::unbounded();
        let task = request.runtime.spawn(run_probe(
            draft.attach_options(request.ssh_bin.clone(), request.device_label.clone()),
            known_hosts,
            draft.address.clone(),
            trusted_entry,
            tx,
        ));
        self.probe = Some(ProbeRun(task.abort_handle()));
        self.phase = ProbePhase::Running(None);
        self.updates = Some(cx.spawn(async move |this, cx| {
            while let Ok(update) = rx.recv().await {
                let applied = this.update(cx, |this, cx| {
                    this.phase = match update {
                        ProbeUpdate::Step(step) => ProbePhase::Running(Some(step)),
                        ProbeUpdate::Done(outcome) => ProbePhase::Done(outcome),
                    };
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn save(&mut self, switch: bool, cx: &mut Context<Self>) {
        let (Some(request), Some(draft)) = (&self.request, &self.draft) else {
            return;
        };
        let Some(path) = request.registry_path.clone() else {
            self.error = Some("컴퓨터 목록을 저장할 곳을 찾지 못했어요.".to_string());
            cx.notify();
            return;
        };
        let current = match crate::cloud_targets::load_registry_checked(&path) {
            crate::cloud_targets::RegistryLoadOutcome::Loaded(registry) => registry,
            _ => CloudHostsRegistry::default(),
        };
        match draft.save(&path, &current) {
            Ok((registry, profile)) => {
                self.reset(cx);
                cx.emit(HostOnboardingEvent::Saved {
                    registry,
                    profile: Box::new(profile),
                    switch,
                });
            }
            Err(reason) => self.error = Some(reason),
        }
        cx.notify();
    }

    pub fn run_action(&mut self, action: OnboardingAction, cx: &mut Context<Self>) {
        let view = self.view();
        if !onboarding_buttons(view)
            .iter()
            .any(|button| button.action == action)
        {
            return;
        }
        match action {
            OnboardingAction::Test => self.begin_test(None, cx),
            OnboardingAction::TrustHost => {
                if let ProbePhase::Done(HostOnboardingProbeOutcome::UnknownHost {
                    known_hosts_entry,
                    ..
                }) = &self.phase
                {
                    let entry = known_hosts_entry.clone();
                    self.begin_test(Some(entry), cx);
                }
            }
            OnboardingAction::CopyPublicKey => {
                if let ProbePhase::Done(HostOnboardingProbeOutcome::KeyRejected {
                    public_key_line,
                    ..
                }) = &self.phase
                    && !public_key_line.trim().is_empty()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(public_key_line.clone()));
                    self.key_copied = true;
                    cx.notify();
                }
            }
            OnboardingAction::EditAddress => {
                self.probe = None;
                self.updates = None;
                self.phase = ProbePhase::Idle;
                cx.notify();
            }
            OnboardingAction::SaveAndSwitch => self.save(true, cx),
            OnboardingAction::SaveOnly => self.save(false, cx),
            OnboardingAction::AskPm => {
                if let OnboardingView::NewCloud(kind) = view {
                    self.reset(cx);
                    cx.emit(HostOnboardingEvent::AskPm(kind.pm_prompt()));
                    cx.notify();
                }
            }
            OnboardingAction::OpenGuide => {
                if let OnboardingView::NewCloud(kind) = view {
                    cx.open_url(&kind.guide_url());
                }
            }
            OnboardingAction::Close => self.close(cx),
        }
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.error = None;
        cx.notify();
    }

    fn render_body(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let body = div().w_full().flex().flex_col().gap(px(space::S3U));
        match (self.view(), &self.phase) {
            (OnboardingView::Choose, _) => body
                .child(
                    dialog_row(
                        "host-onboarding-existing",
                        "이미 있는 컴퓨터 연결",
                        Some("주소 한 줄이면 돼요"),
                        palette,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show(Page::Connect, cx);
                        this.address.read(cx).focus(window);
                    })),
                )
                .child(
                    dialog_row(
                        "host-onboarding-new-cloud",
                        "새 클라우드 만들기",
                        Some("GCP, AWS, Linux 미니서버"),
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show(Page::NewCloud(CloudKind::Gcp), cx);
                    })),
                ),
            (OnboardingView::NewCloud(selected), _) => {
                self.render_new_cloud(selected, body, palette, cx)
            }
            (OnboardingView::Address, _) => self.render_address(body, palette, cx),
            (OnboardingView::Testing, ProbePhase::Running(step)) => {
                body.child(render_probe_steps(*step, palette))
            }
            (_, ProbePhase::Done(outcome)) => self.render_outcome(outcome, body, palette),
            _ => body,
        }
    }

    fn render_address(
        &self,
        body: Div,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let field = |label: &'static str, input: &Entity<BrowserField>| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(dialog_hint(label, palette))
                .child(div().w_full().flex().child(input.clone()))
        };
        body.child(field("주소", &self.address))
            .child(
                disclosure_row("host-onboarding-more", "더 정하기", self.more_open, palette)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.more_open = !this.more_open;
                        cx.notify();
                    })),
            )
            .when(self.more_open, |body| {
                body.child(field("이름", &self.label))
                    .child(field("SSH 키 파일", &self.key))
                    .child(field("포트", &self.port))
            })
    }

    fn render_new_cloud(
        &self,
        selected: CloudKind,
        body: Div,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        body.children(CloudKind::ALL.into_iter().enumerate().map(|(ix, kind)| {
            dialog_row(
                ("host-onboarding-cloud", ix),
                kind.label(),
                Some(if kind.pm_can_build() {
                    "PM이 대신 만들 수 있어요"
                } else {
                    "안내를 보고 직접 만들어요"
                }),
                palette,
            )
            .when(kind == selected, |row| {
                row.border_color(palette.active_border())
                    .bg(rgb(palette.s3))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.show(Page::NewCloud(kind), cx);
            }))
        }))
        .child(
            render_sunk_section(palette)
                .child(dialog_hint("미리 준비할 것", palette))
                .children(
                    selected
                        .checklist()
                        .into_iter()
                        .map(|item| dialog_text(item, palette)),
                ),
        )
        .when(selected.pm_can_build(), |body| {
            body.child(dialog_hint(COST_NOTE, palette))
        })
    }

    fn render_outcome(
        &self,
        outcome: &HostOnboardingProbeOutcome,
        body: Div,
        palette: &'static ThemePalette,
    ) -> Div {
        match outcome {
            HostOnboardingProbeOutcome::Verified { .. } => body.child(dialog_result(
                Some(IconName::Check),
                "연결됐어요",
                "이 컴퓨터에서 실행할 수 있어요.",
                palette,
            )),
            HostOnboardingProbeOutcome::UnknownHost {
                fingerprint_sha256, ..
            } => body
                .child(dialog_result(
                    None,
                    "처음 보는 컴퓨터예요",
                    "그 컴퓨터에서 본 지문과 같은지 확인해 주세요.",
                    palette,
                ))
                .child(fingerprint("SSH 지문", fingerprint_sha256, palette)),
            HostOnboardingProbeOutcome::FingerprintMismatch {
                expected_fingerprint,
                observed_fingerprint,
                ..
            } => body
                .child(dialog_failure(
                    "전에 연결한 컴퓨터와 달라요",
                    "연결을 멈췄어요. 그 컴퓨터를 관리하는 사람에게 먼저 확인해 주세요.",
                    palette,
                ))
                .child(fingerprint("전에 본 지문", expected_fingerprint, palette))
                .child(fingerprint("지금 지문", observed_fingerprint, palette)),
            HostOnboardingProbeOutcome::KeyRejected {
                public_key_line, ..
            } => body
                .child(dialog_failure(
                    "이 컴퓨터의 키가 아직 등록되지 않았어요",
                    "공개 키를 그 컴퓨터에 등록한 뒤 다시 시도해 주세요.",
                    palette,
                ))
                .when(public_key_line.trim().is_empty(), |body| {
                    body.child(dialog_hint(
                        "이 Mac에서 공개 키 파일을 찾지 못했어요.",
                        palette,
                    ))
                })
                .when(self.key_copied, |body| {
                    body.child(dialog_hint("공개 키를 복사했어요", palette))
                }),
            HostOnboardingProbeOutcome::Unreachable(reason) => body
                .child(dialog_failure(
                    "컴퓨터를 찾지 못했어요",
                    "주소가 맞는지, 그 컴퓨터가 켜져 있는지 확인해 주세요.",
                    palette,
                ))
                .when(!reason.trim().is_empty(), |body| {
                    body.child(dialog_hint(reason.trim().to_string(), palette))
                }),
        }
    }

    fn title(&self) -> &'static str {
        match self.view() {
            OnboardingView::Choose => "실행 컴퓨터 추가",
            OnboardingView::UnknownHost => "이 컴퓨터가 맞나요?",
            OnboardingView::NewCloud(_) => "어디에 만들까요?",
            _ => "이미 있는 컴퓨터 연결",
        }
    }
}

fn fingerprint(label: &'static str, value: &str, palette: &'static ThemePalette) -> Div {
    render_sunk_section(palette)
        .child(dialog_hint(label, palette))
        .child(
            div()
                .w_full()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg))
                .child(value.to_string()),
        )
}

fn render_probe_steps(
    current: Option<HostOnboardingProbeStep>,
    palette: &'static ThemePalette,
) -> Div {
    let active = PROBE_STEPS
        .iter()
        .position(|(step, _)| Some(*step) == current)
        .unwrap_or(0);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .children(PROBE_STEPS.iter().enumerate().map(|(ix, (_, label))| {
            let done = ix < active;
            let color = if ix <= active {
                palette.fg
            } else {
                palette.fg4
            };
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .size(px(space::S4U))
                        .flex_shrink_0()
                        .when(done, |slot| {
                            slot.child(icon_svg(
                                IconName::Check,
                                space::S4U,
                                rgb(palette.fg2).into(),
                            ))
                        })
                        .when(!done, |slot| {
                            slot.rounded_full().border_1().border_color(rgb(color))
                        }),
                )
                .child(
                    dialog_text(*label, palette)
                        .text_color(rgb(color))
                        .when(ix == active, |row| row.font_weight(FontWeight::MEDIUM)),
                )
        }))
}

impl Render for HostOnboardingModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let shell = dialog_shell("host-onboarding-modal", palette)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let composing = [&this.address, &this.label, &this.key, &this.port]
                    .iter()
                    .any(|field| field.read(cx).is_composing());
                if event.keystroke.key == "escape" && !composing {
                    this.close(cx);
                    cx.stop_propagation();
                }
            }));
        if self.request.is_none() {
            return shell;
        }
        let subtitle = self
            .draft
            .as_ref()
            .filter(|_| {
                self.page == Page::Connect && !matches!(self.view(), OnboardingView::Address)
            })
            .map(|draft| draft.address.destination());
        shell
            .child(dialog_title(self.title(), subtitle.as_deref(), palette))
            .child(self.render_body(palette, cx))
            .children(
                self.error
                    .clone()
                    .map(|reason| dialog_text(reason, palette)),
            )
            .child(dialog_buttons(
                onboarding_buttons(self.view()),
                palette,
                cx.listener(|this, action: &OnboardingAction, _, cx| this.run_action(*action, cx)),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view_after(outcome: HostOnboardingProbeOutcome) -> OnboardingView {
        probe_view(&ProbePhase::Done(outcome))
    }

    fn labels(view: OnboardingView) -> Vec<&'static str> {
        let buttons = onboarding_buttons(view);
        assert!(buttons.len() <= 3);
        assert!(buttons.iter().filter(|button| button.primary).count() <= 1);
        buttons.iter().map(|button| button.label).collect()
    }

    #[test]
    fn a_changed_fingerprint_can_only_be_closed() {
        let view = view_after(HostOnboardingProbeOutcome::FingerprintMismatch {
            host: "100.64.0.12".to_string(),
            port: 22,
            expected_fingerprint: "SHA256:old".to_string(),
            observed_fingerprint: "SHA256:new".to_string(),
        });
        let actions: Vec<_> = onboarding_buttons(view)
            .iter()
            .map(|button| button.action)
            .collect();
        assert_eq!(actions, [OnboardingAction::Close]);
        assert_eq!(labels(view), ["닫기"]);
    }

    #[test]
    fn each_probe_outcome_offers_its_own_way_forward() {
        let unknown = view_after(HostOnboardingProbeOutcome::UnknownHost {
            host: "100.64.0.12".to_string(),
            port: 22,
            key_type: "ssh-ed25519".to_string(),
            fingerprint_sha256: "SHA256:first".to_string(),
            known_hosts_entry: "100.64.0.12 ssh-ed25519 AAAA".to_string(),
        });
        assert_eq!(labels(unknown), ["맞아요", "취소"]);
        let rejected = view_after(HostOnboardingProbeOutcome::KeyRejected {
            public_key_path: PathBuf::from("/keys/id.pub"),
            public_key_line: "ssh-ed25519 AAAA".to_string(),
        });
        assert_eq!(labels(rejected), ["공개 키 복사", "다시 시도", "닫기"]);
        let missing = view_after(HostOnboardingProbeOutcome::Unreachable("timeout".into()));
        assert_eq!(labels(missing), ["다시 시도", "주소 고치기", "닫기"]);
        let keyless = view_after(HostOnboardingProbeOutcome::KeyRejected {
            public_key_path: PathBuf::from("/keys/id.pub"),
            public_key_line: " ".to_string(),
        });
        assert_eq!(labels(keyless), ["다시 시도", "닫기"]);
        assert!(onboarding_buttons(keyless)[0].primary);
        let verified = view_after(HostOnboardingProbeOutcome::Verified {
            host_mode: None,
            server_version: "0.1.0".to_string(),
            can_resume: false,
        });
        assert_eq!(labels(verified), ["저장하고 바꾸기", "저장만"]);
        for kind in CloudKind::ALL {
            let offered = labels(OnboardingView::NewCloud(kind)).contains(&"PM에게 맡기기");
            assert_eq!(offered, kind.pm_can_build());
        }
    }

    #[test]
    fn saving_the_same_address_again_updates_one_host() {
        let dir = std::env::temp_dir().join(format!("af-host-onboarding-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("cloud-hosts.json");
        let first = HostDraft::parse("afdesk@100.64.0.12:2222", "", "", "").expect("draft");
        let (registry, saved) = first
            .save(&path, &CloudHostsRegistry::default())
            .expect("save");
        assert_eq!(saved.ssh_port, Some(2222));
        assert_eq!(saved.attach_port, DEFAULT_REMOTE_ATTACH_PORT);
        let renamed = HostDraft::parse("afdesk@100.64.0.12:2222", "작업용", "", "4400")
            .expect("draft")
            .save(&path, &registry);
        let _ = std::fs::remove_dir_all(&dir);
        let (registry, again) = renamed.expect("save again");
        assert_eq!(registry.hosts.len(), 1);
        assert_eq!((again.id, again.attach_port), (saved.id, 4400));
        assert_eq!(again.label, "작업용");
        assert!(HostDraft::parse("afdesk@100.64.0.12", "", "", "0").is_err());
        let default_port = HostDraft::parse("afdesk@100.64.0.12", "", "", "").expect("draft");
        let added = default_port.profile(&registry);
        assert_eq!((added.id.as_str(), added.ssh_port), ("", Some(22)));
    }
}
