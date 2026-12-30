use crate::theme::dim;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    BrokenExecutable, BrokenExecutableCode, ProviderRegistry, SetupCheck, SetupCheckState,
    SetupCommand, SetupStatusResponse,
};
use gpui::{
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, ScrollHandle, Styled, Transformation,
    div, percentage, prelude::*, px, rgb, rgba,
};

use crate::bots_pane::LayoutProbe;
use crate::icons::{IconName, brand_logo_with_ring, icon_svg};
use crate::model_picker::ResolvedModelSelection;
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, border, component_size, danger_pill_colors, radius,
    space, status_pill, type_scale, well_surface,
};
use crate::ui_components::{
    render_block_scroll_viewport, render_primary_button, render_secondary_button,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupToolSpec {
    pub id: String,
    pub display_name: String,
    pub default_login_command: String,
    pub subtitle: String,
    pub login_deferred_to_session: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupRoleModelPreview {
    pub role_key: &'static str,
    pub role_label: &'static str,
    pub resolved: ResolvedModelSelection,
    pub value_summary: String,
    pub source_summary: String,
    pub clamp_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupAction {
    Refresh,
    CopyCommand {
        tool_id: String,
        command: String,
    },
    OpenInTerminal {
        tool_id: String,
        fallback_command: String,
        use_login_api: bool,
    },
    ToggleDetails(String),
    ToggleModelPreview,
    GoTo(SetupStep),
    AddProject,
    Complete,
    Skip,
    Retry,
    Close,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SetupStep {
    #[default]
    Tools,
    Project,
}

impl SetupStep {
    pub const ALL: [Self; 2] = [Self::Tools, Self::Project];

    fn label(self) -> &'static str {
        match self {
            Self::Tools => "도구 연결",
            Self::Project => "첫 프로젝트",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Tools => "사용할 도구를 연결하세요",
            Self::Project => "첫 프로젝트를 추가하세요",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Tools => "구독 중인 도구 하나만 준비되면 시작할 수 있어요.",
            Self::Project => "추가하면 그 프로젝트의 새 대화가 바로 열려요.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupProject {
    pub id: Option<String>,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
pub struct SetupViewState {
    pub registry: ProviderRegistry,
    pub status: Option<SetupStatusResponse>,
    pub loading: bool,
    pub completing: bool,
    pub opening_terminal_tool: Option<String>,
    pub error_message: Option<String>,
    pub notice_message: Option<String>,
    pub expanded_details: HashSet<String>,
    pub auto_entry_evaluated: bool,
    pub settings_setup_completed: bool,
    pub recovery: Option<crate::setup_recovery::Store>,
    pub ready_provider_names: Vec<String>,
    pub role_model_previews: Vec<SetupRoleModelPreview>,
    pub model_preview_collapsed: bool,
    pub step: SetupStep,
    pub reopened: bool,
    pub project: Option<SetupProject>,
    pub existing_projects: usize,
    pub save_error: Option<String>,
    pub skipping: bool,
}

impl SetupViewState {
    pub fn reset_for_new_connection(&mut self) {
        self.registry = ProviderRegistry::default();
        self.status = None;
        self.loading = false;
        self.completing = false;
        self.opening_terminal_tool = None;
        self.error_message = None;
        self.notice_message = None;
        self.expanded_details.clear();
        self.auto_entry_evaluated = false;
        self.settings_setup_completed = false;
        self.recovery = None;
        self.ready_provider_names.clear();
        self.role_model_previews.clear();
        self.model_preview_collapsed = false;
        self.begin_onboarding(false);
    }

    pub fn begin_onboarding(&mut self, reopened: bool) {
        self.step = SetupStep::Tools;
        self.reopened = reopened;
        self.project = None;
        self.save_error = None;
        self.skipping = false;
        self.expanded_details.clear();
    }

    pub fn fail_save(&mut self, message: String) {
        self.notice_message = None;
        self.save_error = Some(message.clone());
        self.error_message = Some(message);
    }

    pub fn save_failure(&self) -> Option<&str> {
        self.error_message.as_deref().filter(|message| {
            self.save_error.as_deref() == Some(message)
                || crate::setup_recovery::is_banner_message(Some(message))
        })
    }

    pub fn toggle_model_preview(&mut self) {
        self.model_preview_collapsed = !self.model_preview_collapsed;
    }

    pub fn toggle_details(&mut self, tool_id: &str) {
        let expanded = self.expanded_details.remove(tool_id);
        self.expanded_details.clear();
        if !expanded {
            self.expanded_details.insert(tool_id.to_string());
        }
    }

    pub fn ready_provider_count(&self) -> usize {
        self.status
            .as_ref()
            .map(|s| s.ready_primary_provider_count(&self.registry))
            .unwrap_or(0)
    }

    pub fn installed_neutral_deferred_label(&self) -> Option<String> {
        let status = self.status.as_ref()?;
        let check = status.checks.iter().find(|c| c.is_neutral_unverified())?;
        let label = if !check.label.trim().is_empty() {
            check.label.trim().to_string()
        } else {
            self.registry.setup_label(&check.id)
        };
        Some(label)
    }

    pub fn setup_tool_specs(&self) -> Vec<SetupToolSpec> {
        self.registry
            .descriptors()
            .iter()
            .map(|desc| {
                let display_name = if !desc.setup_label.trim().is_empty() {
                    desc.setup_label.clone()
                } else {
                    self.registry.display_name(&desc.id)
                };
                SetupToolSpec {
                    id: desc.id.clone(),
                    display_name,
                    default_login_command: desc.login_command.clone().unwrap_or_default(),
                    subtitle: desc.setup_subtitle.clone(),
                    login_deferred_to_session: desc.login_deferred_to_session,
                }
            })
            .collect()
    }
}

pub fn should_auto_enter_setup(
    status: &SetupStatusResponse,
    registry: &ProviderRegistry,
    settings_setup_completed: bool,
    already_evaluated: bool,
    user_navigated_away: bool,
) -> bool {
    if already_evaluated
        || user_navigated_away
        || settings_setup_completed
        || status.is_completed()
        || status.ready
    {
        return false;
    }
    status.ready_primary_provider_count(registry) == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SetupToolStatus {
    Ready,
    Deferred,
    LoginNeeded,
    NeedsCheck,
    Failed,
    Broken,
    Missing,
    Unknown,
    Checking,
}

impl SetupToolStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "준비됨",
            Self::Deferred => "세션 시작 시 확인",
            Self::LoginNeeded => "로그인 필요",
            Self::NeedsCheck => "확인 필요",
            Self::Failed => "오류",
            Self::Broken => "깨진 설치",
            Self::Missing => "미설치",
            Self::Unknown => "확인하지 못함",
            Self::Checking => "확인 중",
        }
    }

    pub fn tone(self) -> StatusTone {
        match self {
            Self::Ready => StatusTone::Done,
            Self::LoginNeeded | Self::NeedsCheck => StatusTone::Needs,
            Self::Failed | Self::Broken => StatusTone::Failed,
            Self::Deferred | Self::Missing | Self::Unknown | Self::Checking => StatusTone::Idle,
        }
    }

    fn icon(self) -> Option<IconName> {
        match self {
            Self::Ready => Some(IconName::Check),
            Self::LoginNeeded | Self::NeedsCheck => Some(IconName::Alert),
            Self::Failed | Self::Broken => Some(IconName::Close),
            Self::Checking => Some(IconName::Refresh),
            Self::Deferred | Self::Missing | Self::Unknown => None,
        }
    }

    fn action_label(self, has_more: bool) -> Option<&'static str> {
        match self {
            Self::LoginNeeded => Some("로그인"),
            Self::Broken => Some("다시 설치"),
            Self::Missing => Some("설치"),
            Self::Deferred | Self::NeedsCheck | Self::Failed => Some("자세히"),
            Self::Ready if has_more => Some("자세히"),
            Self::Ready | Self::Unknown | Self::Checking => None,
        }
    }
}

pub fn setup_tool_status(
    login_deferred_to_session: bool,
    check: Option<&SetupCheck>,
    loading: bool,
) -> SetupToolStatus {
    let Some(c) = check else {
        return if loading {
            SetupToolStatus::Checking
        } else {
            SetupToolStatus::Unknown
        };
    };
    if c.is_broken_install() {
        return SetupToolStatus::Broken;
    }
    if !c.installed {
        return SetupToolStatus::Missing;
    }
    if c.login_deferred_to_session || login_deferred_to_session {
        return match (c.state, c.logged_in) {
            (SetupCheckState::Error, _) => SetupToolStatus::Failed,
            (SetupCheckState::Ok, Some(true)) => SetupToolStatus::Ready,
            (_, Some(false)) => SetupToolStatus::LoginNeeded,
            _ => SetupToolStatus::Deferred,
        };
    }
    if c.is_provider_ready() {
        return SetupToolStatus::Ready;
    }
    if c.state == SetupCheckState::Error {
        return SetupToolStatus::Failed;
    }
    if c.logged_in == Some(false) || c.state == SetupCheckState::Missing {
        return SetupToolStatus::LoginNeeded;
    }
    SetupToolStatus::NeedsCheck
}

pub fn format_setup_command(fix: &SetupCommand) -> String {
    let base = fix.command.trim();
    if fix.args.is_empty() || base.split_whitespace().count() > 1 {
        return base.to_string();
    }
    let mut parts = Vec::with_capacity(1 + fix.args.len());
    parts.push(base);
    for arg in &fix.args {
        let trimmed = arg.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed);
        }
    }
    parts.join(" ")
}

pub fn resolve_tool_command(spec: &SetupToolSpec, check: Option<&SetupCheck>) -> (String, bool) {
    if let Some(c) = check
        && let Some(fix) = &c.fix
    {
        let formatted = format_setup_command(fix);
        if !formatted.is_empty() {
            let use_login_api = fix.kind == "login";
            return (formatted, use_login_api);
        }
    }
    let use_login_api = check.map(|c| c.installed).unwrap_or(true);
    (spec.default_login_command.clone(), use_login_api)
}

pub fn broken_code_label(code: Option<BrokenExecutableCode>) -> &'static str {
    match code {
        Some(BrokenExecutableCode::DanglingLink) => "끊긴 링크",
        Some(BrokenExecutableCode::NotExecutable) => "실행 권한 없음",
        Some(BrokenExecutableCode::ShimTargetMissing) => "shim 대상 없음",
        Some(BrokenExecutableCode::Unknown) | None => "깨진 사본",
    }
}

pub fn broken_copy_line(broken: &BrokenExecutable) -> String {
    let label = broken_code_label(broken.code);
    match &broken.target {
        Some(target) => format!("[{label}] {} — {} ({})", broken.path, broken.reason, target),
        None => format!("[{label}] {} — {}", broken.path, broken.reason),
    }
}

pub fn broken_copies_guidance(check: &SetupCheck) -> Option<&'static str> {
    if check.is_broken_install() {
        return Some(
            "다시 설치하면 설치 관리자가 이 파일을 덮어씁니다. 또는 아래 남은 shim을 직접 지우세요. 앱은 이 파일을 바꾸지 않습니다.",
        );
    }
    if check.shadowed_broken_count() > 0 {
        return Some(
            "실행 가능한 사본을 쓰고 있습니다. 나중에 가리지 않도록 아래 남은 파일을 지워도 됩니다.",
        );
    }
    None
}

pub fn setup_row_message(
    spec: &SetupToolSpec,
    check: Option<&SetupCheck>,
    loading: bool,
) -> String {
    let message = resolve_tool_message(spec, check, loading);
    match check.map(SetupCheck::shadowed_broken_count) {
        Some(count) if count > 0 => {
            format!("{message} · PATH 앞쪽에서 찾은 깨진 사본 {count}개를 건너뛰었습니다")
        }
        _ => message,
    }
}

fn resolve_tool_message(spec: &SetupToolSpec, check: Option<&SetupCheck>, loading: bool) -> String {
    if loading && check.is_none() {
        return "설치 및 로그인 상태를 확인하고 있습니다.".to_string();
    }
    let deferred =
        spec.login_deferred_to_session || check.is_some_and(|c| c.login_deferred_to_session);
    if let Some(c) = check {
        let trimmed = c.message.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
        if deferred && c.installed && c.logged_in.is_none() {
            return "세션 시작 시 로그인 상태를 확인합니다.".to_string();
        }
        if !c.installed {
            return "CLI가 설치되어 있지 않습니다. 설치 후 로그인 명령을 실행해 주세요."
                .to_string();
        }
        if c.is_provider_ready() {
            return "바로 사용할 수 있습니다.".to_string();
        }
    }
    if deferred {
        return "세션 시작 시 로그인 상태를 확인합니다.".to_string();
    }
    "터미널에서 로그인 명령을 실행한 뒤 다시 확인을 눌러 주세요.".to_string()
}

pub fn shell_single_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn is_valid_env_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn build_terminal_shell_line(
    command: &str,
    env: &BTreeMap<String, String>,
    cwd: Option<&str>,
) -> Result<String, String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("실행할 명령이 비어 있습니다.".to_string());
    }
    if trimmed.contains('\0') || trimmed.contains('\n') || trimmed.contains('\r') {
        return Err("안전하지 않은 제어 문자가 포함된 명령은 실행할 수 없습니다.".to_string());
    }
    let mut segments: Vec<String> = Vec::new();
    if let Some(dir) = cwd.map(str::trim).filter(|d| !d.is_empty()) {
        if dir.contains('\0') || dir.contains('\n') || dir.contains('\r') {
            return Err("작업 경로에 허용되지 않은 문자가 포함되어 있습니다.".to_string());
        }
        segments.push(format!("cd {} &&", shell_single_quote(dir)));
    }
    for (k, v) in env {
        if !is_valid_env_key(k) {
            return Err(format!("올바르지 않은 환경 변수 이름입니다: {k}"));
        }
        if v.contains('\0') || v.contains('\n') || v.contains('\r') {
            return Err(format!(
                "환경 변수 값에 허용되지 않은 문자가 포함되어 있습니다: {k}"
            ));
        }
        segments.push(format!("{k}={}", shell_single_quote(v)));
    }
    segments.push(trimmed.to_string());
    Ok(segments.join(" "))
}

static TERMINAL_SCRIPT_SEQ: AtomicU64 = AtomicU64::new(1);
const TERMINAL_SCRIPT_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

fn prune_stale_terminal_scripts(dir: &Path, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_script = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.starts_with("cmd-") && name.ends_with(".command"));
        if !is_script {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Ok(modified) = meta.modified()
            && now.duration_since(modified).unwrap_or_default() >= max_age
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn write_macos_terminal_command_script(dir: &Path, shell_line: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    std::fs::create_dir_all(dir)
        .map_err(|err| format!("터미널 실행 폴더를 만들지 못했습니다: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    prune_stale_terminal_scripts(dir, TERMINAL_SCRIPT_MAX_AGE);

    let seq = TERMINAL_SCRIPT_SEQ.fetch_add(1, Ordering::Relaxed);
    let stamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let script_path = dir.join(format!("cmd-{stamp_ms}-{seq}.command"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o700);
    }
    let mut file = opts
        .open(&script_path)
        .map_err(|err| format!("터미널 실행 스크립트를 만들지 못했습니다: {err}"))?;
    let script_body = format!("#!/bin/sh\nrm -f -- \"$0\"\n{shell_line}\n");
    if let Err(err) = file.write_all(script_body.as_bytes()) {
        let _ = std::fs::remove_file(&script_path);
        return Err(format!("터미널 실행 스크립트를 쓰지 못했습니다: {err}"));
    }
    Ok(script_path)
}

fn launch_macos_terminal_script_with<F>(
    dir: &Path,
    shell_line: &str,
    launcher: F,
) -> Result<(), String>
where
    F: FnOnce(&Path) -> std::io::Result<ExitStatus>,
{
    let script_path = write_macos_terminal_command_script(dir, shell_line)?;
    match launcher(&script_path) {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            let _ = std::fs::remove_file(&script_path);
            let code = status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "알 수 없음".to_string());
            Err(format!(
                "Terminal.app을 열지 못했습니다 (종료 코드: {code})."
            ))
        }
        Err(err) => {
            let _ = std::fs::remove_file(&script_path);
            Err(format!("Terminal.app을 열지 못했습니다: {err}"))
        }
    }
}

pub fn open_command_in_external_terminal(
    command: &str,
    env: &BTreeMap<String, String>,
    cwd: Option<&str>,
) -> Result<(), String> {
    let shell_line = build_terminal_shell_line(command, env, cwd)?;
    #[cfg(target_os = "macos")]
    {
        let dir = std::env::temp_dir().join("agentflow-desk-terminal");
        launch_macos_terminal_script_with(&dir, &shell_line, |script| {
            Command::new("open")
                .args(["-a", "Terminal"])
                .arg(script)
                .status()
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let candidates: [(&str, &[&str]); 6] = [
            ("x-terminal-emulator", &["-e", "sh", "-lc"]),
            ("gnome-terminal", &["--", "sh", "-lc"]),
            ("konsole", &["-e", "sh", "-lc"]),
            ("alacritty", &["-e", "sh", "-lc"]),
            ("kitty", &["sh", "-lc"]),
            ("xterm", &["-e", "sh", "-lc"]),
        ];
        for (bin, prefix) in candidates {
            if let Ok(_) = Command::new(bin)
                .args(prefix)
                .arg(format!("{shell_line}; exec ${{SHELL:-sh}}"))
                .spawn()
            {
                return Ok(());
            }
        }
        Err(
            "외부 터미널을 찾지 못했습니다. 복사한 명령을 터미널에 붙여 넣어 실행해 주세요."
                .to_string(),
        )
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", "cmd", "/K", &shell_line])
            .spawn()
            .map_err(|err| format!("터미널을 열지 못했습니다: {err}"))?;
        Ok(())
    }
}

pub fn render_setup_model_preview(
    state: &SetupViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
) -> gpui::Stateful<Div> {
    let toggle_preview_cb = on_action;
    let active_ready_count = if state.status.is_some() {
        state.ready_provider_names.len()
    } else {
        0
    };
    let ready_summary = if active_ready_count == 0 {
        "준비된 프로바이더 0개".to_string()
    } else {
        format!(
            "준비된 프로바이더 {}개 ({})",
            active_ready_count,
            state.ready_provider_names.join(", ")
        )
    };
    let mut preview_box = div()
        .id("setup-model-preview-section")
        .w_full()
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(dim::legacy::D180))
                        .flex_1()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("역할별 적용 예상 모델"),
                        )
                        .child(status_pill(
                            palette,
                            "•",
                            ready_summary,
                            if active_ready_count > 0 {
                                StatusTone::Done
                            } else {
                                StatusTone::Idle
                            },
                        )),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .id("setup-model-preview-toggle")
                                .tab_index(0)
                                .px(px(space::S2U))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.surface_elevated))
                                .hover(|s| s.bg(rgb(palette.surface_popover)))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.text_secondary))
                                .cursor_pointer()
                                .on_click(move |_, _, _| {
                                    toggle_preview_cb(SetupAction::ToggleModelPreview);
                                })
                                .child(if state.model_preview_collapsed {
                                    "미리보기 열기"
                                } else {
                                    "미리보기 닫기"
                                }),
                        ),
                ),
        );

    if !state.model_preview_collapsed {
        if active_ready_count == 0 {
            preview_box = preview_box.child(
                div()
                    .id("setup-model-preview-empty")
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child(
                        "활성 프로바이더가 없습니다. 도구에 로그인하면 역할별 기본 모델이 적용됩니다.",
                    ),
            );
        } else if state.role_model_previews.is_empty() {
            preview_box = preview_box.child(
                div()
                    .id("setup-model-preview-pending")
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child("기본값 사용 · 모델 목록 확인 필요"),
            );
        } else {
            let mut roles_col = div().w_full().flex().flex_col().gap(px(space::S1_5U));
            for (ridx, item) in state.role_model_previews.iter().enumerate() {
                roles_col = roles_col.child(
                    div()
                        .id(("setup-role-preview-row", ridx))
                        .tab_index(0)
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.surface_elevated))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child(item.role_label),
                                )
                                .child(
                                    div()
                                        .min_w(px(dim::legacy::D140))
                                        .flex_1()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.text_secondary))
                                        .child(item.value_summary.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(
                                    if item.resolved.availability.is_unverified_or_blocked() {
                                        palette.needs
                                    } else {
                                        palette.text_tertiary
                                    },
                                ))
                                .child(format!("출처: {}", item.source_summary)),
                        )
                        .when_some(item.clamp_note.clone(), |row, note| {
                            row.child(
                                div()
                                    .w_full()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.needs))
                                    .child(note),
                            )
                        }),
                );
            }
            preview_box = preview_box.child(roles_col);
        }
    }
    preview_box
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OnboardingButton {
    Primary,
    Soft,
    Quiet,
}

fn onboarding_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    kind: OnboardingButton,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> gpui::Stateful<Div> {
    let button = match kind {
        OnboardingButton::Primary => render_primary_button(id, label, palette, enabled),
        OnboardingButton::Soft => render_secondary_button(id, label, palette)
            .bg(rgb(palette.surface_popover))
            .border_color(gpui::transparent_black())
            .text_color(rgb(palette.fg)),
        OnboardingButton::Quiet => render_secondary_button(id, label, palette)
            .bg(gpui::transparent_black())
            .border_color(gpui::transparent_black()),
    };
    button
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .focus(|s| s.border_color(rgb(palette.ring)))
        .when(!enabled, |el| {
            el.cursor_default().text_color(rgb(palette.text_disabled))
        })
        .when(enabled, |el| {
            el.tab_index(0).tab_stop(true).on_click(move |_, _, cx| {
                cx.stop_propagation();
                on_click();
            })
        })
}

fn observed(el: Div, probe: Option<&LayoutProbe>, keys: Vec<&'static str>) -> Div {
    let Some(probe) = probe.cloned() else {
        return el;
    };
    el.on_children_prepainted(move |children, _, _| {
        if let Ok(mut map) = probe.lock() {
            for (key, bounds) in keys.iter().zip(children.iter()) {
                map.insert(key, *bounds);
            }
        }
    })
}

fn onboarding_text(size: f32, leading: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(leading))
        .text_color(rgb(color))
}

fn onboarding_mark(status: SetupToolStatus, palette: &'static ThemePalette) -> Div {
    let tone = palette.tone_hex(status.tone());
    let neutral = status.tone() == StatusTone::Idle;
    div()
        .flex_shrink_0()
        .size(px(space::S6U))
        .rounded(px(radius::PILL))
        .flex()
        .items_center()
        .justify_center()
        .when(neutral, |el| {
            el.border(px(border::HAIRLINE))
                .border_color(rgba(palette.border_strong))
        })
        .when(!neutral, |el| el.bg(palette.badge_colors(status.tone()).1))
        .children(status.icon().map(|icon| {
            icon_svg(
                icon,
                component_size::ICON_SM,
                Hsla::from(rgb(if neutral { palette.fg3 } else { tone })),
            )
        }))
}

struct OnboardingRow {
    status: SetupToolStatus,
    title: String,
    caption: String,
    action: Option<gpui::Stateful<Div>>,
}

fn onboarding_row(
    first: bool,
    row: OnboardingRow,
    probe: Option<&LayoutProbe>,
    palette: &'static ThemePalette,
) -> Div {
    let caption_color = match row.status.tone() {
        StatusTone::Needs | StatusTone::Failed => palette.tone_hex(row.status.tone()),
        _ => palette.fg3,
    };
    div()
        .w_full()
        .flex()
        .flex_col()
        .when(!first, |el| {
            el.border_t(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
        })
        .child(
            observed(
                div(),
                probe,
                vec!["setup-row-mark", "setup-row-name", "setup-row-action"],
            )
            .w_full()
            .min_h(px(space::legacy::PX56))
            .px(px(space::S3_5U))
            .py(px(space::S2U))
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .child(onboarding_mark(row.status, palette))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        onboarding_text(type_scale::BODY, type_scale::LH_UI, palette.fg)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.title),
                    )
                    .child(
                        onboarding_text(type_scale::XS2, type_scale::LH_XS2, caption_color)
                            .child(row.caption),
                    ),
            )
            .children(row.action),
        )
}

fn onboarding_tool_detail(
    idx: usize,
    spec: &SetupToolSpec,
    check: &SetupCheck,
    state: &SetupViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
    probe: Option<&LayoutProbe>,
) -> Div {
    let mono = |text: String| {
        onboarding_text(type_scale::XS2, type_scale::LH_XS2, palette.fg3)
            .w_full()
            .font_family(MONO_FONT_FAMILY)
            .child(text)
    };
    let (command, use_login_api) = resolve_tool_command(spec, Some(check));
    let opening = state.opening_terminal_tool.as_deref() == Some(spec.id.as_str());
    let mut detail = div()
        .w_full()
        .pl(px(space::S3_5U + space::S6U + space::S3U))
        .pr(px(space::S3_5U))
        .pb(px(space::S3_5U))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            onboarding_text(type_scale::UI, type_scale::LH_UI, palette.fg2)
                .w_full()
                .child(setup_row_message(spec, Some(check), state.loading)),
        );
    if let Some(guidance) = broken_copies_guidance(check) {
        detail = detail.child(
            onboarding_text(type_scale::XS2, type_scale::LH_XS2, palette.fg3)
                .w_full()
                .child(guidance),
        );
    }
    detail = detail
        .children(check.broken.iter().map(|copy| mono(broken_copy_line(copy))))
        .children(
            check
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| mono(text.to_string())),
        );
    if command.trim().is_empty() {
        return detail;
    }
    let copy = on_action.clone();
    let copy_tool = spec.id.clone();
    let copy_command = command.clone();
    let terminal_tool = spec.id.clone();
    let terminal_command = command.clone();
    detail.child(
        observed(
            well_surface(palette),
            probe,
            vec!["setup-command-text", "setup-command-actions"],
        )
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .child(
            mono(command)
                .w_auto()
                .flex_1()
                .min_w(px(dim::legacy::D180))
                .text_color(rgb(palette.fg)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .gap(px(space::S1_5U))
                .child(onboarding_button(
                    ("setup-copy-cmd", idx),
                    "명령 복사",
                    OnboardingButton::Soft,
                    true,
                    palette,
                    move || {
                        copy(SetupAction::CopyCommand {
                            tool_id: copy_tool.clone(),
                            command: copy_command.clone(),
                        })
                    },
                ))
                .child(onboarding_button(
                    ("setup-open-term", idx),
                    if opening {
                        "열고 있음…"
                    } else {
                        "터미널에서 열기"
                    },
                    OnboardingButton::Soft,
                    !opening,
                    palette,
                    move || {
                        on_action(SetupAction::OpenInTerminal {
                            tool_id: terminal_tool.clone(),
                            fallback_command: terminal_command.clone(),
                            use_login_api,
                        })
                    },
                )),
        ),
    )
}

fn onboarding_card(palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .rounded(px(radius::LG))
        .bg(rgb(palette.nara_lift()))
        .flex()
        .flex_col()
        .overflow_hidden()
}

fn onboarding_alert(
    title: String,
    text: Option<String>,
    action: Option<gpui::Stateful<Div>>,
    palette: &'static ThemePalette,
) -> Div {
    div()
        .w_full()
        .px(px(space::S3_5U))
        .py(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(danger_pill_colors(palette).1)
        .flex()
        .items_center()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    onboarding_text(type_scale::UI, type_scale::LH_UI, palette.fg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(text.map(|text| {
                    onboarding_text(type_scale::XS2, type_scale::LH_XS2, palette.fg2).child(text)
                })),
        )
        .children(action)
}

fn onboarding_steps(
    state: &SetupViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
) -> Div {
    let mut row = div().w_full().flex().justify_center().items_center();
    for (index, step) in SetupStep::ALL.into_iter().enumerate() {
        let current = step == state.step;
        let done = step < state.step;
        let go = on_action.clone();
        if index > 0 {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .w(px(space::S5U))
                    .h(px(border::HAIRLINE))
                    .bg(rgba(palette.border_strong)),
            );
        }
        row = row.child(
            div()
                .id(("setup-step", index))
                .flex_shrink_0()
                .min_h(px(component_size::CONTROL_SM))
                .px(px(space::S2U))
                .rounded(px(radius::MD))
                .border(px(border::HAIRLINE))
                .border_color(gpui::transparent_black())
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(if current { palette.fg } else { palette.fg3 }))
                .when(current, |el| el.font_weight(FontWeight::SEMIBOLD))
                .when(done && !state.completing, |el| {
                    el.cursor_pointer()
                        .tab_index(0)
                        .tab_stop(true)
                        .focus(|s| s.border_color(rgb(palette.ring)))
                        .on_click(move |_, _, _| go(SetupAction::GoTo(step)))
                })
                .child(
                    div()
                        .size(px(space::S5U))
                        .flex_shrink_0()
                        .rounded(px(radius::PILL))
                        .bg(rgb(if current {
                            palette.action_bg
                        } else {
                            palette.surface_popover
                        }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .when(current, |el| el.text_color(rgb(palette.action_fg)))
                        .map(|el| {
                            if done {
                                el.child(icon_svg(
                                    IconName::Check,
                                    space::S3U,
                                    Hsla::from(rgb(palette.fg3)),
                                ))
                            } else {
                                el.child((index + 1).to_string())
                            }
                        }),
                )
                .child(step.label()),
        );
    }
    row
}

fn onboarding_head(state: &SetupViewState, compact: bool, palette: &'static ThemePalette) -> Div {
    let logo = brand_logo_with_ring(if compact { space::S6U } else { space::S8U }, palette);
    if compact {
        return div()
            .w_full()
            .flex()
            .justify_center()
            .items_center()
            .gap(px(space::S2U))
            .child(logo)
            .child(
                onboarding_text(type_scale::H2, type_scale::LH_H2, palette.fg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(state.step.title()),
            );
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::S1_5U))
        .child(logo.mb(px(space::S2U)))
        .child(
            onboarding_text(type_scale::DISPLAY, type_scale::LH_DISPLAY, palette.fg)
                .font_weight(FontWeight::SEMIBOLD)
                .text_center()
                .child(state.step.title()),
        )
        .child(
            onboarding_text(type_scale::MESSAGE, type_scale::LH_MESSAGE, palette.fg3)
                .text_center()
                .child(state.step.hint()),
        )
}

fn onboarding_tools(
    state: &SetupViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
    probe: Option<&LayoutProbe>,
) -> Vec<Div> {
    let mut parts = Vec::new();
    let status_failed = state.status.is_none() && !state.loading && state.error_message.is_some();
    if let Some(error) = state
        .error_message
        .clone()
        .filter(|_| state.save_failure().is_none())
    {
        parts.push(onboarding_alert(
            if status_failed {
                "도구 상태를 확인하지 못했어요"
            } else {
                "명령을 열지 못했어요"
            }
            .to_string(),
            Some(error),
            None,
            palette,
        ));
    }

    let mut rows: Vec<_> = state
        .setup_tool_specs()
        .into_iter()
        .map(|spec| {
            let check = state.status.as_ref().and_then(|s| s.check_by_id(&spec.id));
            let status = setup_tool_status(spec.login_deferred_to_session, check, state.loading);
            (status, spec, check)
        })
        .collect();
    rows.sort_by_key(|(status, _, _)| *status);

    let mut card = onboarding_card(palette);
    if rows.is_empty() {
        card = card.child(
            onboarding_text(type_scale::UI, type_scale::LH_UI, palette.fg3)
                .p(px(space::S3_5U))
                .child(if state.loading {
                    "도구 목록을 불러오고 있어요."
                } else {
                    "등록된 도구가 없어요. 서버 연결을 확인한 뒤 다시 확인을 누르세요."
                }),
        );
    }
    for (idx, (status, spec, check)) in rows.into_iter().enumerate() {
        let has_more = check.is_some_and(|c| c.detail.is_some() || c.shadowed_broken_count() > 0);
        let expanded = state.expanded_details.contains(&spec.id);
        let caption = [
            Some(status.label()),
            check.and_then(|c| c.account.as_deref()),
            check.and_then(|c| c.version.as_deref()),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let toggle = on_action.clone();
        let tool_id = spec.id.clone();
        let action = status.action_label(has_more).map(|label| {
            onboarding_button(
                ("setup-tool-toggle", idx),
                label,
                OnboardingButton::Soft,
                true,
                palette,
                move || toggle(SetupAction::ToggleDetails(tool_id.clone())),
            )
            .child(
                icon_svg(
                    IconName::ChevronDown,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg2)),
                )
                .when(expanded, |icon| {
                    icon.with_transformation(Transformation::rotate(percentage(0.5)))
                }),
            )
        });
        let mut row = onboarding_row(
            idx == 0,
            OnboardingRow {
                status,
                title: spec.display_name.clone(),
                caption,
                action,
            },
            probe,
            palette,
        );
        if expanded && let Some(check) = check {
            row = row.child(onboarding_tool_detail(
                idx,
                &spec,
                check,
                state,
                palette,
                on_action.clone(),
                probe,
            ));
        }
        card = card.child(row);
    }
    parts.push(card);

    let ready = state.ready_provider_count();
    let summary = if let Some(notice) = &state.notice_message {
        notice.clone()
    } else if state.loading && state.status.is_none() {
        "설치와 로그인 상태를 확인하고 있어요.".to_string()
    } else if status_failed {
        "아래 도구의 상태를 아직 몰라요.".to_string()
    } else if ready > 0 {
        format!("준비된 도구 {ready}개")
    } else if let Some(label) = state.installed_neutral_deferred_label() {
        format!("{label} 로그인 상태는 첫 대화에서 확인해요.")
    } else {
        "준비된 도구가 없어요. 건너뛰고 나중에 연결해도 돼요.".to_string()
    };
    parts.push(
        div()
            .w_full()
            .pl(px(space::S1U))
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .child(
                onboarding_text(type_scale::UI, type_scale::LH_UI, palette.fg3)
                    .flex_1()
                    .min_w_0()
                    .child(summary),
            )
            .child(
                onboarding_button(
                    "setup-refresh-btn",
                    if state.loading {
                        "확인 중…"
                    } else {
                        "다시 확인"
                    },
                    OnboardingButton::Quiet,
                    !state.loading,
                    palette,
                    move || on_action(SetupAction::Refresh),
                )
                .flex_row_reverse()
                .child(icon_svg(
                    IconName::Refresh,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg2)),
                )),
            ),
    );
    parts
}

fn onboarding_project(
    state: &SetupViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
    probe: Option<&LayoutProbe>,
) -> Vec<Div> {
    if let Some(project) = &state.project {
        return vec![onboarding_card(palette).child(onboarding_row(
            true,
            OnboardingRow {
                status: SetupToolStatus::Ready,
                title: project.name.clone(),
                caption: project.path.clone(),
                action: None,
            },
            probe,
            palette,
        ))];
    }
    if state.existing_projects > 0 {
        return vec![onboarding_card(palette).child(onboarding_row(
            true,
            OnboardingRow {
                status: SetupToolStatus::Ready,
                title: format!("프로젝트 {}개가 이미 있어요", state.existing_projects),
                caption: "바로 시작하거나 새 프로젝트를 추가할 수 있어요.".to_string(),
                action: Some(onboarding_button(
                    "setup-add-project-btn",
                    "프로젝트 추가",
                    OnboardingButton::Soft,
                    !state.completing,
                    palette,
                    move || on_action(SetupAction::AddProject),
                )),
            },
            probe,
            palette,
        ))];
    }
    vec![
        onboarding_card(palette)
            .px(px(space::S6U))
            .py(px(space::S7U))
            .items_center()
            .gap(px(space::S1_5U))
            .child(icon_svg(
                IconName::Folder,
                component_size::AVATAR_MD,
                Hsla::from(rgb(palette.fg3)),
            ))
            .child(
                onboarding_text(type_scale::BODY, type_scale::LH_BODY, palette.fg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("아직 프로젝트가 없어요"),
            )
            .child(
                onboarding_text(type_scale::UI, type_scale::LH_UI, palette.fg3)
                    .text_center()
                    .child(
                        "폴더를 고르거나, 저장소 주소를 넣거나, 이름만 정해 새로 만들 수 있어요.",
                    ),
            ),
    ]
}

fn onboarding_footer(
    state: &SetupViewState,
    compact: bool,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
    probe: Option<&LayoutProbe>,
) -> Div {
    let idle = !state.completing;
    let send = |action: SetupAction| {
        let on_action = on_action.clone();
        move || on_action(action.clone())
    };
    let (next_id, next_label, next_action) = match state.step {
        SetupStep::Tools => (
            "setup-next-btn",
            "다음",
            SetupAction::GoTo(SetupStep::Project),
        ),
        SetupStep::Project if state.project.is_some() || state.existing_projects > 0 => {
            ("setup-start-btn", "시작하기", SetupAction::Complete)
        }
        SetupStep::Project => (
            "setup-add-project-btn",
            "프로젝트 추가",
            SetupAction::AddProject,
        ),
    };
    let nav_button = |id, label, kind, action| {
        onboarding_button(id, label, kind, idle, palette, send(action))
            .min_h(px(component_size::CONTROL_MD))
            .px(px(space::S3_5U))
    };
    let mut nav = observed(
        div(),
        probe,
        vec![
            "setup-nav-start",
            "setup-nav-space",
            "setup-nav-end",
            "setup-nav-primary",
        ],
    )
    .w_full()
    .flex()
    .items_center()
    .gap(px(space::S2U))
    .child(
        div()
            .flex_shrink_0()
            .when(state.step != SetupStep::Tools, |el| {
                el.child(nav_button(
                    "setup-back-btn",
                    "이전",
                    OnboardingButton::Quiet,
                    SetupAction::GoTo(SetupStep::Tools),
                ))
            }),
    )
    .child(div().flex_1().min_w_0())
    .child(div().flex_shrink_0().when(!state.reopened, |el| {
        el.child(nav_button(
            "setup-skip-btn",
            "건너뛰기",
            OnboardingButton::Quiet,
            SetupAction::Skip,
        ))
    }));
    nav = nav.child(nav_button(
        next_id,
        if idle { next_label } else { "저장 중…" },
        OnboardingButton::Primary,
        next_action,
    ));

    let mut column = div()
        .flex_1()
        .min_w_0()
        .max_w(px(dim::legacy::D580))
        .flex()
        .flex_col()
        .gap(px(space::S2_5U));
    if let Some(error) = state.save_failure() {
        let (title, text) = if compact {
            (error.to_string(), None)
        } else {
            (
                "설정을 저장하지 못했어요".to_string(),
                Some(error.to_string()),
            )
        };
        column = column.child(onboarding_alert(
            title,
            text,
            Some(onboarding_button(
                "setup-retry-btn",
                "다시 시도",
                OnboardingButton::Soft,
                idle,
                palette,
                send(SetupAction::Retry),
            )),
            palette,
        ));
    }
    div()
        .w_full()
        .flex_shrink_0()
        .px(px(if compact { space::S4U } else { space::S6U }))
        .py(px(if compact { space::S2U } else { space::S3U }))
        .border_t(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .justify_center()
        .child(column.child(nav))
}

pub fn render_onboarding(
    state: &SetupViewState,
    scroll_handle: &ScrollHandle,
    viewport_height: f32,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
    probe: Option<LayoutProbe>,
) -> Div {
    let compact = viewport_height <= dim::legacy::D560;
    let probe = probe.as_ref();
    let body = match state.step {
        SetupStep::Tools => onboarding_tools(state, palette, on_action.clone(), probe),
        SetupStep::Project => onboarding_project(state, palette, on_action.clone(), probe),
    };
    let column = div()
        .flex_1()
        .min_w_0()
        .max_w(px(dim::legacy::D580))
        .flex()
        .flex_col()
        .gap(px(if compact { space::S3U } else { space::S5U }))
        .child(onboarding_head(state, compact, palette))
        .child(onboarding_steps(state, palette, on_action.clone()))
        .children(body);
    let centered = observed(div(), probe, vec!["setup-column"])
        .w_full()
        .px(px(if compact { space::S4U } else { space::S6U }))
        .py(px(if compact { space::S2U } else { space::S6U }))
        .flex()
        .justify_center()
        .child(column);
    let close = on_action.clone();
    observed(
        div(),
        probe,
        vec!["setup-bar", "setup-scroll", "setup-footer"],
    )
    .size_full()
    .min_h_0()
    .flex()
    .flex_col()
    .overflow_hidden()
    .bg(rgb(palette.bg))
    .text_color(rgb(palette.fg))
    .child(
        div()
            .w_full()
            .flex_shrink_0()
            .h(px(component_size::CONTROL_LG))
            .px(px(space::S4U))
            .flex()
            .items_center()
            .justify_end()
            .when(state.reopened, |bar| {
                bar.child(onboarding_button(
                    "setup-close-btn",
                    "닫기",
                    OnboardingButton::Quiet,
                    !state.completing,
                    palette,
                    move || close(SetupAction::Close),
                ))
            }),
    )
    .child(
        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .justify_center()
            .child(
                render_block_scroll_viewport("setup-onboarding-scroll", scroll_handle, centered)
                    .flex_initial(),
            ),
    )
    .child(onboarding_footer(state, compact, palette, on_action, probe))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;

    fn make_check(
        id: &str,
        state: SetupCheckState,
        installed: bool,
        logged_in: Option<bool>,
        login_deferred_to_session: bool,
        message: &str,
    ) -> SetupCheck {
        SetupCheck {
            id: id.to_string(),
            label: id.to_string(),
            state,
            installed,
            version: None,
            executable_path: installed.then(|| format!("/usr/local/bin/{id}")),
            logged_in,
            auth_method: None,
            account: None,
            login_expires_at: None,
            message: message.to_string(),
            detail: None,
            broken: Vec::new(),
            fix: None,
            login_deferred_to_session,
            duration_ms: 10,
        }
    }

    fn sample_registry() -> ProviderRegistry {
        ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                setup_label: "Claude Code".to_string(),
                setup_subtitle: "Anthropic 구독 CLI".to_string(),
                login_command: Some("claude login".to_string()),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                setup_label: "Codex".to_string(),
                setup_subtitle: "OpenAI 구독 CLI".to_string(),
                login_command: Some("codex login".to_string()),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                setup_label: "Antigravity (agy)".to_string(),
                setup_subtitle: "Antigravity 구독 CLI".to_string(),
                login_command: Some("agy acp --login".to_string()),
                login_deferred_to_session: true,
                ..Default::default()
            },
        ])
    }

    #[test]
    fn auto_entry_triggers_only_when_incomplete_and_zero_providers_ready() {
        let registry = sample_registry();
        let none_ready = SetupStatusResponse {
            checked_at: None,
            setup_completed: false,
            setup: None,
            ready: false,
            checks: vec![
                make_check(
                    "claude",
                    SetupCheckState::Missing,
                    true,
                    Some(false),
                    false,
                    "로그인 필요",
                ),
                make_check(
                    "codex",
                    SetupCheckState::Missing,
                    false,
                    None,
                    false,
                    "미설치",
                ),
                make_check("agy", SetupCheckState::Missing, false, None, true, "미설치"),
            ],
            warnings: Vec::new(),
        };
        assert!(should_auto_enter_setup(
            &none_ready,
            &registry,
            false,
            false,
            false
        ));
        assert!(!should_auto_enter_setup(
            &none_ready,
            &registry,
            true,
            false,
            false
        ));
        assert!(!should_auto_enter_setup(
            &none_ready,
            &registry,
            false,
            true,
            false
        ));
        assert!(!should_auto_enter_setup(
            &none_ready,
            &registry,
            false,
            false,
            true
        ));

        let completed = SetupStatusResponse {
            setup_completed: true,
            ..none_ready.clone()
        };
        assert!(!should_auto_enter_setup(
            &completed, &registry, false, false, false
        ));

        let claude_ready = SetupStatusResponse {
            ready: true,
            checks: vec![
                make_check(
                    "claude",
                    SetupCheckState::Ok,
                    true,
                    Some(true),
                    false,
                    "준비됨",
                ),
                make_check(
                    "codex",
                    SetupCheckState::Missing,
                    false,
                    None,
                    false,
                    "미설치",
                ),
                make_check("agy", SetupCheckState::Missing, false, None, true, "미설치"),
            ],
            ..none_ready.clone()
        };
        assert!(!should_auto_enter_setup(
            &claude_ready,
            &registry,
            false,
            false,
            false
        ));

        let agy_installed_neutral = SetupStatusResponse {
            ready: true,
            checks: vec![
                make_check(
                    "claude",
                    SetupCheckState::Missing,
                    false,
                    None,
                    false,
                    "미설치",
                ),
                make_check(
                    "codex",
                    SetupCheckState::Missing,
                    false,
                    None,
                    false,
                    "미설치",
                ),
                make_check(
                    "agy",
                    SetupCheckState::Unknown,
                    true,
                    None,
                    true,
                    "세션 시작 시 확인",
                ),
            ],
            ..none_ready
        };
        assert!(!should_auto_enter_setup(
            &agy_installed_neutral,
            &registry,
            false,
            false,
            false
        ));
    }

    #[test]
    fn badge_mapping_treats_unverified_agy_as_neutral_not_error() {
        let agy_unknown = make_check(
            "agy",
            SetupCheckState::Unknown,
            true,
            None,
            true,
            "세션 시작 시 확인",
        );
        let status = setup_tool_status(true, Some(&agy_unknown), false);
        assert_eq!(
            (status.label(), status.tone()),
            ("세션 시작 시 확인", StatusTone::Idle)
        );

        let claude_ok = make_check(
            "claude",
            SetupCheckState::Ok,
            true,
            Some(true),
            false,
            "준비됨",
        );
        assert_eq!(
            setup_tool_status(false, Some(&claude_ok), false),
            SetupToolStatus::Ready
        );

        let codex_login = make_check(
            "codex",
            SetupCheckState::Missing,
            true,
            Some(false),
            false,
            "로그인 필요",
        );
        let status = setup_tool_status(false, Some(&codex_login), false);
        assert_eq!(
            (status.label(), status.tone()),
            ("로그인 필요", StatusTone::Needs)
        );

        let missing = make_check(
            "claude",
            SetupCheckState::Missing,
            false,
            None,
            false,
            "미설치",
        );
        let status = setup_tool_status(false, Some(&missing), false);
        assert_eq!(
            (status.label(), status.tone()),
            ("미설치", StatusTone::Idle)
        );
    }

    #[test]
    fn terminal_shell_line_escapes_env_and_rejects_control_chars() {
        let mut env = BTreeMap::new();
        env.insert(
            "CLAUDE_CONFIG_DIR".to_string(),
            "/tmp/user's profile".to_string(),
        );
        env.insert("AGY_HOME".to_string(), "/tmp/agy home".to_string());
        let line = build_terminal_shell_line("claude login", &env, Some("/tmp/my repo"))
            .expect("valid line");
        assert_eq!(
            line,
            "cd '/tmp/my repo' && AGY_HOME='/tmp/agy home' CLAUDE_CONFIG_DIR='/tmp/user'\\''s profile' claude login"
        );

        assert!(build_terminal_shell_line("", &env, None).is_err());
        assert!(build_terminal_shell_line("claude login\nrm -rf /", &env, None).is_err());

        let mut bad_env = BTreeMap::new();
        bad_env.insert("BAD;KEY".to_string(), "/tmp/x".to_string());
        assert!(build_terminal_shell_line("claude login", &bad_env, None).is_err());
    }

    #[test]
    fn macos_terminal_command_script_uses_0700_permissions_and_cleans_up_on_launch_failure() {
        let dir = std::env::temp_dir().join(format!(
            "agentflow-terminal-script-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let script = write_macos_terminal_command_script(&dir, "claude login").unwrap();
        assert!(script.exists());
        assert_eq!(script.extension().and_then(|e| e.to_str()), Some("command"));
        let body = std::fs::read_to_string(&script).unwrap();
        assert!(body.starts_with("#!/bin/sh\nrm -f -- \"$0\"\nclaude login\n"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&script).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
        let _ = std::fs::remove_file(&script);

        let mut captured_path: Option<PathBuf> = None;
        let spawn_err = launch_macos_terminal_script_with(&dir, "claude login", |p| {
            captured_path = Some(p.to_path_buf());
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "open missing",
            ))
        });
        assert!(spawn_err.is_err());
        assert!(
            !captured_path.as_ref().unwrap().exists(),
            "temp script must be removed when launch fails"
        );

        let mut status_fail_path: Option<PathBuf> = None;
        let exit_err = launch_macos_terminal_script_with(&dir, "claude login", |p| {
            status_fail_path = Some(p.to_path_buf());
            Command::new("sh").args(["-c", "exit 1"]).status()
        });
        assert!(exit_err.is_err());
        assert!(
            !status_fail_path.as_ref().unwrap().exists(),
            "temp script must be removed on non-zero exit"
        );

        let ok_res = launch_macos_terminal_script_with(&dir, "claude login", |_| {
            Command::new("sh").args(["-c", "exit 0"]).status()
        });
        assert!(ok_res.is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_install_badge_lines_guidance_and_shadowed_notice_follow_contract_31() {
        let registry = sample_registry();
        let spec = SetupViewState {
            registry: registry.clone(),
            ..Default::default()
        }
        .setup_tool_specs()
        .into_iter()
        .find(|s| s.id == "claude")
        .expect("claude spec");
        let mut broken = make_check(
            "claude",
            SetupCheckState::Error,
            false,
            None,
            false,
            "Claude Code가 설치되어 있지만 깨졌습니다: `/fake/bin/claude` 없는 파일을 가리킵니다. 다시 설치하거나 남은 shim을 지우세요",
        );
        broken.executable_path = None;
        broken.broken = vec![
            BrokenExecutable {
                path: "/fake/bin/claude".to_string(),
                code: Some(BrokenExecutableCode::DanglingLink),
                reason: "없는 파일을 가리킵니다".to_string(),
                target: Some("/fake/bin/../lib/cli.js".to_string()),
            },
            BrokenExecutable {
                path: "/fake/bin/claude.next".to_string(),
                code: Some(BrokenExecutableCode::Unknown),
                reason: "알 수 없음".to_string(),
                target: None,
            },
        ];
        broken.fix = Some(SetupCommand {
            kind: "install".to_string(),
            command: "npm install -g @anthropic-ai/claude-code".to_string(),
            args: Vec::new(),
            hint: None,
            url: None,
        });
        assert_eq!(
            setup_tool_status(false, Some(&broken), false),
            SetupToolStatus::Broken
        );
        assert_eq!(
            setup_tool_status(true, Some(&broken), false),
            SetupToolStatus::Broken
        );
        let missing = make_check(
            "claude",
            SetupCheckState::Missing,
            false,
            None,
            false,
            "미설치",
        );
        assert_eq!(
            setup_tool_status(false, Some(&missing), false),
            SetupToolStatus::Missing
        );
        assert_eq!(
            broken_copy_line(&broken.broken[0]),
            "[끊긴 링크] /fake/bin/claude — 없는 파일을 가리킵니다 (/fake/bin/../lib/cli.js)"
        );
        assert_eq!(
            broken_copy_line(&broken.broken[1]),
            "[깨진 사본] /fake/bin/claude.next — 알 수 없음"
        );
        assert!(
            broken_copies_guidance(&broken)
                .expect("broken guidance")
                .contains("남은 shim을 직접 지우세요")
        );
        assert_eq!(broken_copies_guidance(&missing), None);
        let message = setup_row_message(&spec, Some(&broken), false);
        assert!(message.contains("`/fake/bin/claude` 없는 파일을 가리킵니다"));
        assert!(!message.contains("로그인"));
        let (command, use_login_api) = resolve_tool_command(&spec, Some(&broken));
        assert_eq!(command, "npm install -g @anthropic-ai/claude-code");
        assert!(!use_login_api);

        let mut shadowed = make_check(
            "codex",
            SetupCheckState::Ok,
            true,
            Some(true),
            false,
            "준비됨",
        );
        shadowed.broken = vec![BrokenExecutable {
            path: "/early/bin/codex".to_string(),
            code: Some(BrokenExecutableCode::NotExecutable),
            reason: "실행 권한이 없습니다".to_string(),
            target: None,
        }];
        assert_eq!(
            setup_tool_status(false, Some(&shadowed), false),
            SetupToolStatus::Ready
        );
        assert_eq!(
            setup_row_message(&spec, Some(&shadowed), false),
            "준비됨 · PATH 앞쪽에서 찾은 깨진 사본 1개를 건너뛰었습니다"
        );
        assert!(
            broken_copies_guidance(&shadowed)
                .expect("shadowed guidance")
                .contains("실행 가능한 사본")
        );
        assert_eq!(
            broken_copy_line(&shadowed.broken[0]),
            "[실행 권한 없음] /early/bin/codex — 실행 권한이 없습니다"
        );

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let state = SetupViewState {
                registry: registry.clone(),
                status: Some(SetupStatusResponse {
                    checks: vec![broken.clone(), shadowed.clone()],
                    ..Default::default()
                }),
                expanded_details: ["claude".to_string()].into_iter().collect(),
                ..Default::default()
            };
            let _ = render_onboarding(
                &state,
                &ScrollHandle::new(),
                dim::legacy::D860,
                ThemePalette::for_mode(mode),
                |_| {},
                None,
            );
        }
    }
}
