use crate::theme::dim;
use crate::ui_components::{render_wrap_row_between_clamped, render_wrap_row_tight};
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
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, ScrollHandle, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::bots_pane::LayoutProbe;
use crate::icons::{IconName, icon_svg};
use crate::model_picker::ResolvedModelSelection;
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, card_surface, danger_pill_colors,
    primary_action_style, radius, space, status_pill, type_scale, well_surface,
};
use crate::ui_components::render_centered_block_scroll_viewport;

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
    OpenModelSettings,
    Complete,
    Skip,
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
    }

    pub fn toggle_model_preview(&mut self) {
        self.model_preview_collapsed = !self.model_preview_collapsed;
    }

    pub fn toggle_details(&mut self, tool_id: &str) {
        if !self.expanded_details.remove(tool_id) {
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

pub fn setup_row_badge(
    login_deferred_to_session: bool,
    check: Option<&SetupCheck>,
    loading: bool,
) -> (&'static str, &'static str, StatusTone) {
    if loading && check.is_none() {
        return ("◌", "확인 중", StatusTone::Idle);
    }
    let Some(c) = check else {
        if login_deferred_to_session {
            return ("◌", "세션 시작 시 확인", StatusTone::Idle);
        }
        return ("○", "미확인", StatusTone::Idle);
    };
    if c.is_broken_install() {
        return ("✕", "깨진 설치", StatusTone::Failed);
    }
    if c.login_deferred_to_session || login_deferred_to_session {
        if !c.installed {
            return ("○", "미설치", StatusTone::Idle);
        }
        if c.state == SetupCheckState::Error {
            return ("✕", "오류", StatusTone::Failed);
        }
        if c.state == SetupCheckState::Ok && c.logged_in == Some(true) {
            return ("✓", "준비됨", StatusTone::Done);
        }
        if c.logged_in == Some(false) {
            return ("●", "로그인 필요", StatusTone::Needs);
        }
        return ("◌", "세션 시작 시 확인", StatusTone::Idle);
    }
    if !c.installed {
        return ("○", "미설치", StatusTone::Idle);
    }
    if c.is_provider_ready() {
        return ("✓", "준비됨", StatusTone::Done);
    }
    if c.state == SetupCheckState::Error {
        return ("✕", "오류", StatusTone::Failed);
    }
    if c.logged_in == Some(false) || c.state == SetupCheckState::Missing {
        return ("●", "로그인 필요", StatusTone::Needs);
    }
    if c.state == SetupCheckState::Warning {
        return ("!", "확인 필요", StatusTone::Needs);
    }
    ("◌", "확인 필요", StatusTone::Idle)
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

fn secondary_btn(
    palette: &'static ThemePalette,
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    disabled: bool,
    on_click: impl Fn() + 'static,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::legacy::PX5))
        .rounded(px(radius::MD))
        .bg(rgb(palette.surface_elevated))
        .border_1()
        .border_color(rgba(palette.border_strong))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if disabled {
            palette.text_disabled
        } else {
            palette.text_primary
        }))
        .when(!disabled, |btn| {
            btn.cursor_pointer()
                .hover(|s| s.bg(rgb(palette.surface_popover)))
                .on_click(move |_, _, _| on_click())
        })
        .child(label.into())
}

struct SetupRowProbeKeys {
    meta_chip: &'static str,
    message: &'static str,
    details: &'static str,
    details_first: &'static str,
    details_last: &'static str,
    title: &'static str,
    badge: &'static str,
    cmd: &'static str,
    actions: &'static str,
}

macro_rules! setup_row_probe_entry {
    ($idx:expr) => {
        SetupRowProbeKeys {
            meta_chip: concat!("setup-row-", $idx, "-meta-chip"),
            message: concat!("setup-row-", $idx, "-message"),
            details: concat!("setup-row-", $idx, "-details"),
            details_first: concat!("setup-row-", $idx, "-details-first"),
            details_last: concat!("setup-row-", $idx, "-details-last"),
            title: concat!("setup-row-", $idx, "-title"),
            badge: concat!("setup-row-", $idx, "-badge"),
            cmd: concat!("setup-row-", $idx, "-cmd"),
            actions: concat!("setup-row-", $idx, "-actions"),
        }
    };
}

const SETUP_ROW_PROBE_KEYS: [SetupRowProbeKeys; 16] = [
    setup_row_probe_entry!(0),
    setup_row_probe_entry!(1),
    setup_row_probe_entry!(2),
    setup_row_probe_entry!(3),
    setup_row_probe_entry!(4),
    setup_row_probe_entry!(5),
    setup_row_probe_entry!(6),
    setup_row_probe_entry!(7),
    setup_row_probe_entry!(8),
    setup_row_probe_entry!(9),
    setup_row_probe_entry!(10),
    setup_row_probe_entry!(11),
    setup_row_probe_entry!(12),
    setup_row_probe_entry!(13),
    setup_row_probe_entry!(14),
    setup_row_probe_entry!(15),
];

fn render_setup_tool_row(
    idx: usize,
    spec: &SetupToolSpec,
    check: Option<&SetupCheck>,
    state: &SetupViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
    probe: Option<LayoutProbe>,
) -> Div {
    let (badge_glyph, badge_label, badge_tone) =
        setup_row_badge(spec.login_deferred_to_session, check, state.loading);
    let message = setup_row_message(spec, check, state.loading);
    let (command, use_login_api) = resolve_tool_command(spec, check);
    let is_opening = state.opening_terminal_tool.as_deref() == Some(spec.id.as_str());
    let has_details = check.is_some_and(|c| c.detail.is_some() || !c.broken.is_empty());
    let details_open = state.expanded_details.contains(spec.id.as_str());

    let meta_chip = check.and_then(|c| {
        let mut parts: Vec<String> = Vec::new();
        if let Some(account) = c
            .account
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(account.to_string());
        }
        if let Some(ver) = c
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(ver.to_string());
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    });

    let keys = &SETUP_ROW_PROBE_KEYS[idx.min(SETUP_ROW_PROBE_KEYS.len() - 1)];
    let meta_chip_key = keys.meta_chip;
    let message_key = keys.message;
    let details_key = keys.details;
    let details_first_key = keys.details_first;
    let details_last_key = keys.details_last;
    let title_key = keys.title;
    let badge_key = keys.badge;
    let cmd_key = keys.cmd;
    let actions_key = keys.actions;

    let header_row = render_wrap_row_between_clamped()
        .when_some(probe.clone(), |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert(title_key, b);
                    }
                    if let Some(b) = children.get(1).copied() {
                        map.insert(badge_key, b);
                    }
                }
            })
        })
        .child(
            div()
                .min_w(px(dim::legacy::D160))
                .max_w_full()
                .flex_1()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::legacy::T13_5))
                        .line_height(px(type_scale::legacy::LH_19))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(spec.display_name.clone()),
                )
                .when(!spec.subtitle.trim().is_empty(), |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.text_tertiary))
                            .child(spec.subtitle.clone()),
                    )
                }),
        )
        .child(status_pill(palette, badge_glyph, badge_label, badge_tone));

    let mut header_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(header_row);
    if let Some(meta) = meta_chip {
        header_section = header_section.child(
            render_wrap_row_tight()
                .when_some(probe.clone(), |el, p| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = p.lock()
                            && let Some(chip) = children.first().copied()
                        {
                            map.insert(meta_chip_key, chip);
                        }
                    })
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .px(px(space::S1_5U))
                        .py(px(space::legacy::PX1_5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s3))
                        .text_size(px(type_scale::XS3))
                        .line_height(px(type_scale::LH_XS3))
                        .text_color(rgb(palette.text_secondary))
                        .child(meta),
                ),
        );
    }

    let copy_cb = on_action.clone();
    let copy_tool = spec.id.to_string();
    let copy_cmd = command.clone();
    let term_cb = on_action.clone();
    let term_tool = spec.id.to_string();
    let term_cmd = command.clone();

    let cmd_well = well_surface(palette)
        .w_full()
        .px(px(space::S2_5U))
        .py(px(space::S2U))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .when_some(probe.clone(), |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert(cmd_key, b);
                    }
                    if let Some(b) = children.get(1).copied() {
                        map.insert(actions_key, b);
                    }
                }
            })
        })
        .child(
            div()
                .min_w(px(dim::legacy::D140))
                .flex_1()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T11_5))
                .line_height(px(type_scale::legacy::LH_16))
                .text_color(rgb(palette.fg))
                .child(command.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(secondary_btn(
                    palette,
                    ("setup-copy-cmd", idx),
                    "명령 복사",
                    false,
                    move || {
                        copy_cb(SetupAction::CopyCommand {
                            tool_id: copy_tool.clone(),
                            command: copy_cmd.clone(),
                        });
                    },
                ))
                .child(secondary_btn(
                    palette,
                    ("setup-open-term", idx),
                    if is_opening {
                        "열고 있음…"
                    } else if check.is_some_and(SetupCheck::is_broken_install) {
                        "터미널에서 설치"
                    } else {
                        "터미널에서 열기"
                    },
                    is_opening,
                    move || {
                        term_cb(SetupAction::OpenInTerminal {
                            tool_id: term_tool.clone(),
                            fallback_command: term_cmd.clone(),
                            use_login_api,
                        });
                    },
                )),
        );

    let show_details = has_details && check.is_some() && details_open;
    let mut row = div()
        .w_full()
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .when_some(probe.clone(), |el, p| {
            let has_cmd = !command.trim().is_empty();
            let details_child_idx = if has_cmd { 4 } else { 3 };
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock() {
                    if let Some(msg) = children.get(1).copied() {
                        map.insert(message_key, msg);
                    }
                    if show_details && let Some(details) = children.get(details_child_idx).copied()
                    {
                        map.insert(details_key, details);
                    }
                }
            })
        })
        .child(header_section)
        .child(
            div()
                .w_full()
                .min_w(px(dim::legacy::D180))
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.text_secondary))
                .child(message),
        );
    if !command.trim().is_empty() {
        row = row.child(cmd_well);
    }

    if has_details && let Some(c) = check {
        let toggle_cb = on_action.clone();
        let toggle_id = spec.id.to_string();
        row = row.child(
            div()
                .id(("setup-details-toggle", idx))
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .cursor_pointer()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.text_tertiary))
                .hover(|s| s.text_color(rgb(palette.text_secondary)))
                .on_click(move |_, _, _| {
                    toggle_cb(SetupAction::ToggleDetails(toggle_id.clone()));
                })
                .child(icon_svg(
                    if details_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    12.0,
                    Hsla::from(rgb(palette.text_tertiary)),
                ))
                .child("문제 해결 정보"),
        );

        if details_open {
            let mut details_col = well_surface(palette)
                .w_full()
                .p(px(space::S2U))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .when_some(probe, |el, p| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = p.lock() {
                            if let Some(first) = children.first().copied() {
                                map.insert(details_first_key, first);
                            }
                            if let Some(last) = children.last().copied() {
                                map.insert(details_last_key, last);
                            }
                        }
                    })
                });
            if let Some(guidance) = broken_copies_guidance(c) {
                details_col = details_col.child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.text_secondary))
                        .child(guidance),
                );
            }
            for broken in &c.broken {
                let line = broken_copy_line(broken);
                details_col = details_col.child(
                    div()
                        .w_full()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.text_tertiary))
                        .child(line),
                );
            }
            if let Some(detail) = c.detail.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                details_col = details_col.child(
                    div()
                        .w_full()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.text_tertiary))
                        .child(detail.to_string()),
                );
            }
            row = row.child(details_col);
        }
    }

    row
}

pub fn render_setup_body(
    state: &SetupViewState,
    scroll_handle: &ScrollHandle,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
) -> Div {
    render_setup_body_observed(state, scroll_handle, palette, on_action, None)
}

pub fn render_setup_body_observed(
    state: &SetupViewState,
    scroll_handle: &ScrollHandle,
    palette: &'static ThemePalette,
    on_action: impl Fn(SetupAction) + Clone + 'static,
    probe: Option<LayoutProbe>,
) -> Div {
    let (primary_bg, primary_fg) = primary_action_style(palette, !state.completing);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let ready_count = state.ready_provider_count();
    let deferred_label = state.installed_neutral_deferred_label();

    let footer_summary = if state.loading && state.status.is_none() {
        "설치된 CLI 상태를 확인하고 있습니다. 지금 건너뛰고 나중에 설정해도 됩니다.".to_string()
    } else if ready_count > 0 {
        format!(
            "준비된 프로바이더 {ready_count}개 · 바로 시작하거나 추가 CLI에 로그인할 수 있습니다."
        )
    } else if let Some(label) = deferred_label {
        format!("{label} CLI가 감지되었습니다. 로그인 상태는 첫 세션 시작 시 확인합니다.")
    } else {
        "준비된 프로바이더 0개 · 지금 로그인하거나 나중에 설정에서 다시 열 수 있습니다.".to_string()
    };

    let refresh_cb = on_action.clone();
    let header = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(px(space::S3U))
        .when_some(probe.clone(), |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert("setup-header-copy", b);
                    }
                    if let Some(b) = children.get(1).copied() {
                        map.insert("setup-header-refresh", b);
                    }
                }
            })
        })
        .child(
            div()
                .min_w(px(dim::legacy::D220))
                .max_w_full()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(icon_svg(
                            IconName::Terminal,
                            16.0,
                            Hsla::from(rgb(palette.ember)),
                        ))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(type_scale::H2))
                                .line_height(px(type_scale::LH_H2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("CLI 프로바이더 시작하기"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(dim::legacy::D200))
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.text_tertiary))
                        .child(
                            "사용할 구독 CLI에 로그인하면 바로 작업을 시작할 수 있습니다. 지금 건너뛰고 나중에 설정에서 다시 열어도 됩니다.",
                        ),
                ),
        )
        .child(
            div()
                .id("setup-refresh-btn")
                .flex_shrink_0()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_elevated))
                .border_1()
                .border_color(rgba(palette.border_strong))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if state.loading {
                    palette.text_disabled
                } else {
                    palette.text_primary
                }))
                .when(!state.loading, |btn| {
                    btn.cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.surface_popover)))
                        .on_click(move |_, _, _| refresh_cb(SetupAction::Refresh))
                })
                .child(icon_svg(
                    IconName::Refresh,
                    12.5,
                    Hsla::from(rgb(if state.loading {
                        palette.text_disabled
                    } else {
                        palette.text_secondary
                    })),
                ))
                .child(if state.loading {
                    "확인 중…"
                } else {
                    "다시 확인"
                }),
        );

    let has_err = state.error_message.is_some();
    let has_notice = state.notice_message.is_some();
    let mut card = card_surface(palette)
        .w_full()
        .p(px(space::S5U))
        .flex()
        .flex_col()
        .gap(px(space::S3_5U))
        .when_some(probe.clone(), |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock() {
                    if let Some(first) = children.first().copied() {
                        map.insert("setup-card-first-child", first);
                    }
                    if has_err && let Some(err_b) = children.get(1).copied() {
                        map.insert("setup-error-banner", err_b);
                    }
                    if has_notice
                        && let Some(notice_b) = children.get(1 + usize::from(has_err)).copied()
                    {
                        map.insert("setup-notice-banner", notice_b);
                    }
                    if let Some(last) = children.last().copied() {
                        map.insert("setup-card-last-child", last);
                    }
                }
            })
        })
        .child(header);

    if let Some(err) = &state.error_message {
        card = card.child(
            div()
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(danger_fg)
                .child(err.clone()),
        );
    }

    if let Some(notice) = &state.notice_message {
        let (fg, bg, border) = palette.badge_colors(StatusTone::Running);
        card = card.child(
            div()
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(fg)
                .child(notice.clone()),
        );
    }

    let specs = state.setup_tool_specs();
    let mut list = div().w_full().flex().flex_col().gap(px(space::S2_5U));
    if specs.is_empty() {
        let empty_copy = if state.loading {
            "프로바이더 목록과 설치 상태를 불러오고 있습니다."
        } else {
            "등록된 프로바이더가 없습니다. 서버 연결 후 다시 확인해 주세요."
        };
        list = list.child(
            div()
                .w_full()
                .p(px(space::S3_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.text_tertiary))
                .child(empty_copy),
        );
    } else {
        for (idx, spec) in specs.iter().enumerate() {
            let check = state.status.as_ref().and_then(|s| s.check_by_id(&spec.id));
            list = list.child(render_setup_tool_row(
                idx,
                spec,
                check,
                state,
                palette,
                on_action.clone(),
                probe.clone(),
            ));
        }
    }
    card = card.child(list);

    let toggle_preview_cb = on_action.clone();
    let open_settings_cb = on_action.clone();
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
                        )
                        .child(
                            div()
                                .id("setup-open-model-settings-btn")
                                .tab_index(0)
                                .px(px(space::S2U))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.surface_elevated))
                                .hover(|s| s.bg(rgb(palette.surface_popover)))
                                .border_1()
                                .border_color(rgba(palette.border_strong))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.text_primary))
                                .cursor_pointer()
                                .on_click(move |_, _, _| {
                                    open_settings_cb(SetupAction::OpenModelSettings);
                                })
                                .child("모델 설정에서 변경"),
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
                        "활성 프로바이더가 없습니다. 위에서 CLI에 로그인하면 역할별 기본 모델이 적용됩니다.",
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
                                .text_color(rgb(if item
                                    .resolved
                                    .availability
                                    .is_unverified_or_blocked()
                                {
                                    palette.needs
                                } else {
                                    palette.text_tertiary
                                }))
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

    card = card.child(preview_box);

    let skip_cb = on_action.clone();
    let complete_cb = on_action;
    let footer = div()
        .w_full()
        .pt(px(space::S1_5U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S3U))
        .when_some(probe.clone(), |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert("setup-footer-summary", b);
                    }
                    if let Some(b) = children.get(1).copied() {
                        map.insert("setup-footer-actions", b);
                    }
                }
            })
        })
        .child(
            div()
                .min_w(px(dim::legacy::D180))
                .flex_1()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.text_tertiary))
                .child(footer_summary),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U))
                .child(secondary_btn(
                    palette,
                    "setup-skip-btn",
                    "나중에 설정하기",
                    state.completing,
                    move || skip_cb(SetupAction::Skip),
                ))
                .child(
                    div()
                        .id("setup-start-btn")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(primary_bg)
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(primary_fg)
                        .when(!state.completing, |btn| {
                            btn.cursor_pointer()
                                .hover(|s| s.shadow(palette.lift_2()))
                                .on_click(move |_, _, _| complete_cb(SetupAction::Complete))
                        })
                        .child(if state.completing {
                            "이동 중…"
                        } else {
                            "시작하기"
                        }),
                ),
        );

    card = card.child(footer);

    let measured_card = div()
        .w_full()
        .min_w_0()
        .max_w(px(dim::legacy::D680))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .when_some(probe, |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock()
                    && let Some(b) = children.first().copied()
                {
                    map.insert("setup-card-outer", b);
                }
            })
        })
        .child(card);

    let scroll = render_centered_block_scroll_viewport(
        "setup-onboarding-scroll",
        scroll_handle,
        24.0,
        24.0,
        24.0,
        measured_card,
    );

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .bg(rgb(palette.bg))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(scroll)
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
        let (_, label, tone) = setup_row_badge(true, Some(&agy_unknown), false);
        assert_eq!(label, "세션 시작 시 확인");
        assert_eq!(tone, StatusTone::Idle);

        let claude_ok = make_check(
            "claude",
            SetupCheckState::Ok,
            true,
            Some(true),
            false,
            "준비됨",
        );
        assert_eq!(
            setup_row_badge(false, Some(&claude_ok), false).2,
            StatusTone::Done
        );

        let codex_login = make_check(
            "codex",
            SetupCheckState::Missing,
            true,
            Some(false),
            false,
            "로그인 필요",
        );
        let (_, label, tone) = setup_row_badge(false, Some(&codex_login), false);
        assert_eq!(label, "로그인 필요");
        assert_eq!(tone, StatusTone::Needs);

        let missing = make_check(
            "claude",
            SetupCheckState::Missing,
            false,
            None,
            false,
            "미설치",
        );
        let (_, label, tone) = setup_row_badge(false, Some(&missing), false);
        assert_eq!(label, "미설치");
        assert_eq!(tone, StatusTone::Idle);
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
    fn setup_view_uses_ssot_tokens_only_and_contains_no_forbidden_references() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let scroll = ScrollHandle::new();
            let state = SetupViewState::default();
            let _ = render_setup_body(&state, &scroll, palette, |_| {});
        }
        let prod_source = include_str!("setup_view.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let forbidden = [
            concat!("or", "ca"),
            concat!("open", "bot"),
            concat!("code", "den"),
            concat!("t3", "code"),
            concat!("open", "design"),
        ];
        for token in forbidden {
            assert!(
                !prod_source.contains(token),
                "forbidden external brand token found in setup_view.rs"
            );
        }
        assert!(!prod_source.contains(concat!("rgb", "(0x")));
        assert!(!prod_source.contains(concat!("rgba", "(0x")));
        assert!(!prod_source.contains("//"));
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
            setup_row_badge(false, Some(&broken), false),
            ("✕", "깨진 설치", StatusTone::Failed)
        );
        assert_eq!(
            setup_row_badge(true, Some(&broken), false),
            ("✕", "깨진 설치", StatusTone::Failed)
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
            setup_row_badge(false, Some(&missing), false),
            ("○", "미설치", StatusTone::Idle)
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
            setup_row_badge(false, Some(&shadowed), false),
            ("✓", "준비됨", StatusTone::Done)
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
            let _ = render_setup_body(
                &state,
                &ScrollHandle::new(),
                ThemePalette::for_mode(mode),
                |_| {},
            );
        }
    }
}
