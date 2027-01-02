use crate::ui_components::nara::NaraDisplayLang;
use desk_ui_kit::lang_format;
use std::collections::HashSet;

use desk_protocol::{
    ProviderCliAutoUpdateStatus, ProviderCliPostUpdateCheck, ProviderCliPostUpdateCheckStatus,
    ProviderCliUpdateCheckStatus, ProviderCliUpdateFailureClass, ProviderCliUpdateOutcome,
    ProviderCliUpdateOutcomeDetail, ProviderCliUpdateRecord, ProviderCliUpdateState,
    ProviderCliUpdateStatus,
};
use gpui::{
    Div, ElementId, FontWeight, InteractiveElement, ParentElement, Stateful, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::icons::provider_mark;
use crate::provider_accounts_view::{ProviderAccountsViewState, ProviderSettingsAction};
use crate::theme::{
    StatusTone, ThemePalette, component_size, danger_pill_colors, opacity, primary_action_style,
    radius, space, status_pill, type_scale,
};
use crate::ui_components::{
    render_settings_section, render_settings_switch, render_wrap_row_between_clamped,
    render_wrap_row_tight,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostUpdateItemState {
    Ok,
    Needs,
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostUpdateCheckItem {
    pub domain: &'static str,
    pub label: &'static str,
    pub state: PostUpdateItemState,
    pub detail: Option<String>,
}

pub const POST_UPDATE_CHECK_DOMAINS: &[(&str, [&str; 2], &[&str])] = &[
    (
        "login",
        ["로그인", "Sign-in"],
        &["login", "auth", "로그인", "인증"],
    ),
    ("accounts", ["계정", "Accounts"], &["account", "계정"]),
    (
        "sessions",
        ["세션 재개", "Resume sessions"],
        &["session", "세션", "대화"],
    ),
    ("drafts", ["초안", "Drafts"], &["draft", "초안"]),
    ("models", ["모델 목록", "Model list"], &["model", "모델"]),
    (
        "permissions",
        ["실행 권한", "Run permission"],
        &["permission", "autonomy", "권한"],
    ),
    ("mcp", ["MCP 연결", "MCP connections"], &["mcp"]),
    ("skills", ["스킬", "Skills"], &["skill", "스킬"]),
];

pub const AUTO_UPDATE_CONSENT_SUMMARY: &str = "공식 안정판이 나온 지 24시간이 지나고 진행 중인 작업과 승인 대기가 없을 때 자동으로 설치합니다.";
pub const AUTO_UPDATE_CONSENT_SUMMARY_EN: &str = "Installs automatically 24 hours after an official stable release, when no work is running and no approval is pending.";

pub const AUTO_UPDATE_CONSENT_RETRY_NOTE: &str = "일시 오류만 하루 뒤 한 번 다시 시도합니다. 권한·출처·설치 결과 오류나 설치 후 확인 이상이 생기면 자동 업데이트를 일시 중지합니다.";
pub const AUTO_UPDATE_CONSENT_RETRY_NOTE_EN: &str = "Only temporary errors are retried, once, a day later. Automatic updates pause on permission, source, or install errors, or when the check after install finds a problem.";

pub fn resolve_check_status(status: &ProviderCliUpdateStatus) -> ProviderCliUpdateCheckStatus {
    if let Some(cs) = status.check_status {
        return cs;
    }
    if status.new_version_available == Some(true) {
        return ProviderCliUpdateCheckStatus::UpdateAvailable;
    }
    if status.new_version_available == Some(false) && status.latest_version.is_some() {
        return ProviderCliUpdateCheckStatus::UpToDate;
    }
    ProviderCliUpdateCheckStatus::Unavailable
}

pub fn check_status_label_and_tone(
    check_status: ProviderCliUpdateCheckStatus,
    latest_version: Option<&str>,
    lang: NaraDisplayLang,
) -> (String, StatusTone) {
    match check_status {
        ProviderCliUpdateCheckStatus::UpToDate => (
            lang.text("최신", "Up to date").to_string(),
            StatusTone::Done,
        ),
        ProviderCliUpdateCheckStatus::UpdateAvailable => {
            let label = match latest_version {
                Some(ver) if !ver.trim().is_empty() => lang_format!(
                    lang,
                    "새 버전 있음 ({})",
                    "New version available ({})",
                    ver.trim()
                ),
                _ => lang
                    .text("새 버전 있음", "New version available")
                    .to_string(),
            };
            (label, StatusTone::Needs)
        }
        ProviderCliUpdateCheckStatus::UnsupportedInstallMethod => (
            lang.text("지원하지 않는 설치 방식", "Unsupported install method")
                .to_string(),
            StatusTone::Failed,
        ),
        ProviderCliUpdateCheckStatus::Unavailable | ProviderCliUpdateCheckStatus::Unknown => (
            lang.text("새 판 확인 불가", "Can't check for a new version")
                .to_string(),
            StatusTone::Idle,
        ),
    }
}

pub fn install_method_label(method: Option<&str>, lang: NaraDisplayLang) -> Option<&'static str> {
    let raw = method?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(match raw.to_ascii_lowercase().as_str() {
        "native" => lang.text("공식 설치", "Official install"),
        "npm" => "npm",
        "homebrew" | "brew" => "Homebrew",
        "nix" => "Nix",
        "snap" => "Snap",
        "system_package" => lang.text("시스템 패키지", "System package"),
        "unknown" => lang.text("설치 방식 확인 불가", "Unknown install method"),
        _ => lang.text("기타 설치 방식", "Other install method"),
    })
}

pub fn outcome_label_and_tone(
    outcome: ProviderCliUpdateOutcome,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match outcome {
        ProviderCliUpdateOutcome::Updated => (lang.text("업데이트됨", "Updated"), StatusTone::Done),
        ProviderCliUpdateOutcome::Unchanged => {
            (lang.text("최신 상태", "Up to date"), StatusTone::Idle)
        }
        ProviderCliUpdateOutcome::Failed => (
            lang.text("업데이트 실패", "Update failed"),
            StatusTone::Failed,
        ),
        ProviderCliUpdateOutcome::Unknown => (
            lang.text("결과 확인 불가", "Result unknown"),
            StatusTone::Needs,
        ),
    }
}

pub fn outcome_detail_label(
    detail: Option<ProviderCliUpdateOutcomeDetail>,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    match detail? {
        ProviderCliUpdateOutcomeDetail::Upgraded => {
            Some(lang.text("버전 상향 확인", "Version upgrade confirmed"))
        }
        ProviderCliUpdateOutcomeDetail::Unchanged => {
            Some(lang.text("버전 변경 없음", "No version change"))
        }
        ProviderCliUpdateOutcomeDetail::Downgraded => Some(lang.text(
            "버전이 낮아져 실패로 기록했습니다",
            "Recorded as failed because the version went down",
        )),
        ProviderCliUpdateOutcomeDetail::BinaryPathChanged => Some(lang.text(
            "설치 전후 실행 파일 경로가 달라졌습니다",
            "The executable path changed after the install",
        )),
        ProviderCliUpdateOutcomeDetail::AuthOrSourceError => Some(lang.text(
            "인증·권한 또는 배포 출처 검증에 실패했습니다",
            "Authentication, permission, or release source check failed",
        )),
        ProviderCliUpdateOutcomeDetail::TransientNetwork => Some(lang.text(
            "일시 네트워크 오류로 설치를 마치지 못했습니다",
            "A temporary network error stopped the install",
        )),
        ProviderCliUpdateOutcomeDetail::Timeout => Some(lang.text(
            "설치 제한 시간(600초)을 초과했습니다",
            "The install went over its time limit (600 seconds)",
        )),
        ProviderCliUpdateOutcomeDetail::EstopActive => Some(lang.text(
            "전체 정지로 설치를 중단했습니다",
            "Stopped by the global stop",
        )),
        ProviderCliUpdateOutcomeDetail::ServerRestarted => Some(lang.text(
            "설치 중 서버가 재기동되어 결과를 확정하지 못했습니다",
            "The server restarted during the install, so the result is unknown",
        )),
        ProviderCliUpdateOutcomeDetail::NonzeroExit => Some(lang.text(
            "설치 명령이 오류 코드로 종료했습니다",
            "The install command exited with an error code",
        )),
        ProviderCliUpdateOutcomeDetail::VersionUnparseable => Some(lang.text(
            "설치 후 버전을 해석하지 못했습니다",
            "Couldn't read the version after the install",
        )),
        ProviderCliUpdateOutcomeDetail::Unknown => Some(lang.text(
            "세부 결과를 확인하지 못했습니다",
            "Couldn't check the detailed result",
        )),
    }
}

pub fn defer_reason_label(reason: Option<&str>, lang: NaraDisplayLang) -> Option<String> {
    let raw = reason?.trim();
    if raw.is_empty() {
        return None;
    }
    let text = match raw.to_ascii_lowercase().as_str() {
        "af_run_active" => lang
            .text(
                "진행 중인 af 작업 종료 대기 (af_run_active)",
                "Waiting for running af work to finish (af_run_active)",
            )
            .to_string(),
        "provider_turn_running" => lang
            .text(
                "실행 중인 대화 턴 종료 대기 (provider_turn_running)",
                "Waiting for the running chat turn to finish (provider_turn_running)",
            )
            .to_string(),
        "approval_pending" => lang
            .text(
                "승인 대기 완료 후 설치 (approval_pending)",
                "Installs after pending approvals finish (approval_pending)",
            )
            .to_string(),
        "auth_in_progress" => lang
            .text(
                "공식 CLI 로그인 진행 중 (auth_in_progress)",
                "Official CLI sign-in in progress (auth_in_progress)",
            )
            .to_string(),
        "state_unknown" => lang
            .text(
                "작업 상태 확인 불가로 보류 (state_unknown)",
                "On hold because the work state is unknown (state_unknown)",
            )
            .to_string(),
        "release_soak_pending" => lang
            .text(
                "공식 배포 후 24시간 출시 대기 중 (release_soak_pending)",
                "Waiting 24 hours after the official release (release_soak_pending)",
            )
            .to_string(),
        "retry_backoff" => lang
            .text(
                "일시 오류 후 24시간 재시도 대기 중 (retry_backoff)",
                "Waiting 24 hours to retry after a temporary error (retry_backoff)",
            )
            .to_string(),
        "host_boot_hold" => lang
            .text(
                "호스트 보류 상태로 대기 중 (host_boot_hold)",
                "Waiting because the host is on hold (host_boot_hold)",
            )
            .to_string(),
        "estop_active" => lang
            .text(
                "전체 정지가 켜져 있어 대기 중 (estop_active)",
                "Waiting because the global stop is on (estop_active)",
            )
            .to_string(),
        "provider_disabled" => lang
            .text(
                "프로바이더가 꺼져 있어 대기 중 (provider_disabled)",
                "Waiting because the provider is off (provider_disabled)",
            )
            .to_string(),
        "not_installed" => lang
            .text(
                "CLI가 설치되지 않았거나 손상됨 (not_installed)",
                "The CLI isn't installed or is damaged (not_installed)",
            )
            .to_string(),
        "unsupported_install_method" => lang
            .text(
                "지원하지 않는 설치 방식 (unsupported_install_method)",
                "Unsupported install method (unsupported_install_method)",
            )
            .to_string(),
        "update_in_progress" => lang
            .text(
                "업데이트 설치가 진행 중입니다 (update_in_progress)",
                "An update is being installed (update_in_progress)",
            )
            .to_string(),
        _ => lang_format!(lang, "업데이트 보류 ({raw})", "Update on hold ({raw})"),
    };
    Some(text)
}

pub fn auto_paused_reason_label(reason: Option<&str>, lang: NaraDisplayLang) -> Option<String> {
    let raw = reason?.trim();
    if raw.is_empty() {
        return None;
    }
    let text = match raw.to_ascii_lowercase().as_str() {
        "downgraded" => lang.text("버전 하향 감지로 자동 업데이트를 일시 중지했습니다.", "Automatic updates paused because the version went down.").to_string(),
        "binary_path_changed" => {
            lang.text("실행 파일 경로 변경 감지로 자동 업데이트를 일시 중지했습니다.", "Automatic updates paused because the executable path changed.").to_string()
        }
        "auth_or_source_error" => {
            lang.text("인증·권한 또는 출처 오류로 자동 업데이트를 일시 중지했습니다.", "Automatic updates paused because of an authentication, permission, or source error.").to_string()
        }
        "post_update_check_degraded" | "post_update_check_unverified" => {
            lang.text("설치 후 기능 확인에서 이상이 발견되어 자동 업데이트를 일시 중지했습니다.", "Automatic updates paused because the check after install found a problem.").to_string()
        }
        _ => lang_format!(lang, "자동 업데이트가 일시 중지되었습니다 ({raw}).", "Automatic updates are paused ({raw})."),
    };
    Some(text)
}

pub fn recovery_guidance(
    last_update: Option<&ProviderCliUpdateRecord>,
    auto_update: Option<&ProviderCliAutoUpdateStatus>,
    check_status: ProviderCliUpdateCheckStatus,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    if check_status == ProviderCliUpdateCheckStatus::UnsupportedInstallMethod {
        return Some(
            lang.text("현재 설치 방식은 자동·수동 CLI 갱신을 지원하지 않습니다. 공식 설치 방식으로 전환한 뒤 다시 확인하세요.", "This install method doesn't support automatic or manual CLI updates. Switch to the official install method, then check again."),
        );
    }
    if auto_update
        .and_then(|a| a.auto_paused_reason.as_deref())
        .is_some()
    {
        return Some(
            lang.text("원인을 점검한 뒤 수동으로 다시 업데이트하거나 자동 업데이트를 껐다가 다시 켜면 일시 중지가 해제됩니다.", "After checking the cause, update manually, or turn automatic updates off and on again to clear the pause."),
        );
    }
    let record = last_update?;
    if !matches!(
        record.outcome,
        ProviderCliUpdateOutcome::Failed | ProviderCliUpdateOutcome::Unknown
    ) {
        return None;
    }
    if record.failure_class == Some(ProviderCliUpdateFailureClass::Transient) {
        return Some(
            lang.text("일시 오류로 설치하지 못했습니다. 자동 업데이트가 켜져 있으면 하루 뒤 한 번만 재시도하며 지금 수동으로 다시 시도할 수도 있습니다.", "A temporary error stopped the install. If automatic updates are on, it retries once a day later. You can also try again manually now."),
        );
    }
    match record.outcome_detail {
        Some(
            ProviderCliUpdateOutcomeDetail::Timeout
            | ProviderCliUpdateOutcomeDetail::ServerRestarted,
        ) => Some(
            lang.text("설치가 중간에 끊겨 결과를 확정하지 못했습니다. 자동 재시도를 멈췄으니 설치 상태와 버전을 확인한 뒤 수동으로 진행하세요.", "The install was cut off, so the result is unknown. Automatic retries are stopped. Check the install and version, then continue manually."),
        ),
        Some(ProviderCliUpdateOutcomeDetail::EstopActive) => Some(
            lang.text("전체 정지로 설치를 중단했습니다. 전체 정지를 해제하고 설치 상태를 확인한 뒤 다시 진행하세요.", "The global stop interrupted the install. Clear the global stop, check the install, then continue."),
        ),
        Some(ProviderCliUpdateOutcomeDetail::BinaryPathChanged) => {
            Some(lang.text("PATH에 다른 실행 파일이 잡혔습니다. 초기 설정 진단에서 실행 경로를 확인하세요.", "Another executable was found in PATH. Check the executable path in setup diagnostics."))
        }
        Some(ProviderCliUpdateOutcomeDetail::AuthOrSourceError) => {
            Some(lang.text("설치 권한 또는 공식 배포 출처를 확인한 뒤 수동으로 다시 시도하세요.", "Check install permissions or the official release source, then try again manually."))
        }
        _ => Some(
            lang.text("자동 재시도는 실행하지 않습니다. 공식 CLI 설치 상태를 확인한 뒤 수동으로 다시 시도하세요.", "It won't retry automatically. Check the official CLI install, then try again manually."),
        ),
    }
}

pub fn build_post_update_check_items(
    check: Option<&ProviderCliPostUpdateCheck>,
    lang: NaraDisplayLang,
) -> Vec<PostUpdateCheckItem> {
    let Some(check) = check else {
        return Vec::new();
    };
    let normalized: Vec<(usize, String, String)> = check
        .issues
        .iter()
        .enumerate()
        .map(|(idx, raw)| (idx, raw.clone(), raw.to_ascii_lowercase()))
        .collect();
    let mut matched_indices = HashSet::new();
    let mut items: Vec<PostUpdateCheckItem> = POST_UPDATE_CHECK_DOMAINS
        .iter()
        .map(|(domain, label, keywords)| {
            let matched: Vec<(usize, &str)> = normalized
                .iter()
                .filter(|(_, _, lower)| keywords.iter().any(|kw| lower.contains(kw)))
                .map(|(idx, raw, _)| (*idx, raw.as_str()))
                .collect();
            for (idx, _) in &matched {
                matched_indices.insert(*idx);
            }
            let state = if !matched.is_empty() {
                PostUpdateItemState::Needs
            } else if check.status == ProviderCliPostUpdateCheckStatus::Passed {
                PostUpdateItemState::Ok
            } else {
                PostUpdateItemState::Unverified
            };
            let detail = if matched.is_empty() {
                None
            } else {
                Some(
                    matched
                        .iter()
                        .map(|(_, raw)| *raw)
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
            };
            PostUpdateCheckItem {
                domain,
                label: lang.text(label[0], label[1]),
                state,
                detail,
            }
        })
        .collect();
    let unmatched: Vec<&str> = normalized
        .iter()
        .filter(|(idx, _, _)| !matched_indices.contains(idx))
        .map(|(_, raw, _)| raw.as_str())
        .collect();
    if !unmatched.is_empty() {
        items.push(PostUpdateCheckItem {
            domain: "other",
            label: lang.text("기타", "Other"),
            state: PostUpdateItemState::Needs,
            detail: Some(unmatched.join(" · ")),
        });
    }
    items
}

pub fn post_update_check_status_label(
    status: ProviderCliPostUpdateCheckStatus,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match status {
        ProviderCliPostUpdateCheckStatus::Passed => (
            lang.text("설치 후 확인 완료", "Check after install complete"),
            StatusTone::Done,
        ),
        ProviderCliPostUpdateCheckStatus::Degraded => (
            lang.text("일부 항목 확인 필요", "Some items need a check"),
            StatusTone::Needs,
        ),
        ProviderCliPostUpdateCheckStatus::Unverified
        | ProviderCliPostUpdateCheckStatus::Unknown => (
            lang.text("설치 후 확인 미완료", "Check after install not finished"),
            StatusTone::Idle,
        ),
    }
}

pub fn deduplicate_cli_update_provider_ids(
    state: &ProviderAccountsViewState,
) -> Vec<(String, String)> {
    let mut seen_ids = HashSet::new();
    let mut seen_paths = HashSet::new();
    let mut rows = Vec::new();

    for provider in state.provider_toggle_rows() {
        let norm = state.registry.normalize_or_raw(&provider.id);
        if norm.is_empty() || !seen_ids.insert(norm.clone()) {
            continue;
        }
        if let Some(status) = state.cli_updates.get(&norm) {
            if !status.installed {
                continue;
            }
            if let Some(path) = status
                .executable_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !seen_paths.insert(path.to_string())
            {
                continue;
            }
            rows.push((norm, provider.display_name));
        }
    }

    for (provider_id, status) in &state.cli_updates {
        if !status.installed {
            continue;
        }
        let norm = state.registry.normalize_or_raw(provider_id);
        if norm.is_empty() || !seen_ids.insert(norm.clone()) {
            continue;
        }
        if let Some(path) = status
            .executable_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !seen_paths.insert(path.to_string())
        {
            continue;
        }
        let display_name = state.registry.display_name(&norm).to_string();
        rows.push((norm, display_name));
    }

    rows
}

pub fn collect_uncached_cli_check_errors(
    state: &ProviderAccountsViewState,
    targets: &[(String, String)],
) -> Vec<(String, String, String)> {
    let mut seen_ids: HashSet<String> = targets.iter().map(|(id, _)| id.clone()).collect();
    for (cached_id, status) in &state.cli_updates {
        if status.installed {
            let norm = state.registry.normalize_or_raw(cached_id);
            if !norm.is_empty() {
                seen_ids.insert(norm);
            }
        }
    }
    let mut rows = Vec::new();

    for provider in state.provider_toggle_rows() {
        let norm = state.registry.normalize_or_raw(&provider.id);
        if norm.is_empty() || seen_ids.contains(&norm) {
            continue;
        }
        if let Some(err) = state.cli_update_errors.get(&norm) {
            seen_ids.insert(norm.clone());
            rows.push((norm, provider.display_name, err.clone()));
        }
    }

    for (provider_id, err) in &state.cli_update_errors {
        let norm = state.registry.normalize_or_raw(provider_id);
        if norm.is_empty() || !seen_ids.insert(norm.clone()) {
            continue;
        }
        let display_name = state.registry.display_name(&norm).to_string();
        rows.push((norm, display_name, err.clone()));
    }

    rows
}

pub fn panel_auto_update_enabled(
    state: &ProviderAccountsViewState,
    targets: &[(String, String)],
) -> bool {
    state.cli_auto_update_available
        && targets
            .iter()
            .any(|(provider_id, _)| state.provider_supports_cli_auto_update(provider_id))
}

pub fn render_cli_updates_panel(
    state: &ProviderAccountsViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
) -> Div {
    let lang = state.display_lang;
    let targets = if state.cli_update_available {
        deduplicate_cli_update_provider_ids(state)
    } else {
        Vec::new()
    };
    let failed_targets = if state.cli_update_available {
        collect_uncached_cli_check_errors(state, &targets)
    } else {
        Vec::new()
    };
    let auto_update_enabled = panel_auto_update_enabled(state, &targets);
    let mut panel = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(render_settings_section(lang.text("제공자 CLI 업데이트", "Provider CLI updates"), palette))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_tertiary))
                .child(
                    lang.text("Nara 앱 자체 업데이트와 별도로 이 Mac에 설치된 제공자 CLI를 관리합니다. 같은 설치 경로에 계정이 여럿이어도 설정은 하나만 적용됩니다.", "Manages the provider CLIs installed on this Mac, separately from updates to the Nara app. Accounts that share one install path share one setting."),
                ),
        )
        .child(
            div()
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.text_tertiary))
                .child(if auto_update_enabled {
                    format!(
                        "{} {}",
                        lang.text(AUTO_UPDATE_CONSENT_SUMMARY, AUTO_UPDATE_CONSENT_SUMMARY_EN),
                        lang.text(
                            AUTO_UPDATE_CONSENT_RETRY_NOTE,
                            AUTO_UPDATE_CONSENT_RETRY_NOTE_EN
                        ),
                    )
                } else {
                    lang.text("자동 업데이트 기능이 열리기 전에는 수동 업데이트만 사용할 수 있습니다. 상태 조회만으로는 설치를 실행하지 않습니다.", "Until automatic updates open, only manual updates are available. Viewing the status never starts an install.")
                        .to_string()
                }),
        );

    if !state.cli_update_available {
        return panel.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child(lang.text(
                    "현재 서버 기능 표지에서 제공자 CLI 업데이트를 사용할 수 없습니다.",
                    "The current server doesn't offer provider CLI updates.",
                )),
        );
    }

    if !state.server_connected {
        panel = panel.child(
            div()
                .id("provider-cli-offline-banner")
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.needs))
                .child(lang.text(
                    "서버 연결이 끊겨 CLI 새로고침·설치·재시도가 잠겨 있습니다. 연결이 복구된 뒤 다시 확인해 주세요.",
                    "Disconnected from the server. Refresh, install, and retry are locked until reconnected.",
                )),
        );
    }

    if targets.is_empty() && failed_targets.is_empty() {
        return panel.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child(if state.server_connected {
                    lang.text(
                        "설치된 제공자 CLI 상태를 불러오는 중이거나 설치된 CLI가 없습니다.",
                        "The installed provider CLIs are loading, or none are installed.",
                    )
                } else {
                    lang.text(
                        "연결이 복구되면 설치된 제공자 CLI 상태를 다시 확인합니다.",
                        "Installed provider CLI status will be checked again after reconnecting.",
                    )
                }),
        );
    }

    let targets_len = targets.len();
    for (idx, (provider_id, display_name)) in targets.into_iter().enumerate() {
        if let Some(status) = state.cli_updates.get(&provider_id) {
            panel = panel.child(render_provider_cli_update_row(
                idx,
                &provider_id,
                Some(&display_name),
                status,
                state,
                palette,
                on_action.clone(),
            ));
        }
    }

    for (err_idx, (provider_id, display_name, err)) in failed_targets.into_iter().enumerate() {
        panel = panel.child(render_provider_cli_update_error_row(
            targets_len + err_idx,
            &provider_id,
            Some(&display_name),
            &err,
            state,
            palette,
            on_action.clone(),
        ));
    }

    panel
}

fn is_cli_connection_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("offline")
        || lower.contains("disconnect")
        || lower.contains("connection refused")
        || lower.contains("timed out")
        || lower.contains("network")
        || text.contains("연결")
        || text.contains("오프라인")
}

pub fn render_provider_cli_update_error_row(
    idx: usize,
    provider_id: &str,
    provider_label: Option<&str>,
    error_text: &str,
    state: &ProviderAccountsViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
) -> Stateful<Div> {
    let lang = state.display_lang;
    let offline_locked = !state.server_connected;
    let is_updating = state.cli_update_triggering.contains(provider_id);

    let mut title_group = div()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U));

    if let Some(label) = provider_label {
        title_group = title_group
            .child(provider_mark(provider_id, component_size::ICON_MD))
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(format!("{label} CLI")),
            );
    } else {
        title_group = title_group.child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.text_secondary))
                .child(lang.text("CLI 업데이트", "CLI update")),
        );
    }

    title_group = title_group.child(status_pill(
        palette,
        "●",
        lang.text("버전 확인 실패", "Version check failed"),
        StatusTone::Failed,
    ));

    let cb = on_action;
    let pid = provider_id.to_string();
    let actions = render_wrap_row_tight().child(cli_small_btn_stateful(
        palette,
        ("provider-cli-retry-btn", idx),
        lang.text("다시 시도", "Retry"),
        offline_locked || is_updating,
        move || {
            cb(ProviderSettingsAction::ReloadProviderCliUpdate(pid.clone()));
        },
    ));

    let (danger_fg, _, _) = danger_pill_colors(palette);
    let show_error_detail = !offline_locked || !is_cli_connection_error(error_text);
    let mut container = div()
        .id(("provider-cli-error-row", idx))
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            render_wrap_row_between_clamped()
                .child(title_group)
                .child(actions),
        );

    if show_error_detail {
        container = container.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(error_text.to_string()),
        );
    }

    container
}

pub fn render_provider_cli_update_row(
    idx: usize,
    provider_id: &str,
    provider_label: Option<&str>,
    status: &ProviderCliUpdateStatus,
    state: &ProviderAccountsViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
) -> Div {
    let lang = state.display_lang;
    let offline_locked = !state.server_connected;
    let is_updating = status.state == ProviderCliUpdateState::Updating
        || state.cli_update_triggering.contains(provider_id);
    let check_status = resolve_check_status(status);
    let is_unsupported = check_status == ProviderCliUpdateCheckStatus::UnsupportedInstallMethod;
    let lookup_supported = state.provider_supports_cli_lookup(provider_id);
    let auto_update_supported =
        state.cli_auto_update_available && state.provider_supports_cli_auto_update(provider_id);
    let check_error_text = state.cli_update_errors.get(provider_id).map(String::as_str);
    let auto_update_error_text = state
        .cli_auto_update_errors
        .get(provider_id)
        .map(String::as_str);
    let reinstall_error_text = state
        .cli_reinstall_errors
        .get(provider_id)
        .map(String::as_str);
    let check_failed = !is_updating && check_error_text.is_some();
    let (check_label, check_tone) = if !lookup_supported {
        (
            lang.text("최신 버전 조회 미지원", "Latest version lookup unsupported")
                .to_string(),
            StatusTone::Idle,
        )
    } else if offline_locked {
        (String::new(), StatusTone::Idle)
    } else if check_failed {
        (
            lang.text("버전 확인 실패", "Version check failed")
                .to_string(),
            StatusTone::Failed,
        )
    } else {
        check_status_label_and_tone(check_status, status.latest_version.as_deref(), lang)
    };
    let auto_update = status.auto_update.as_ref();
    let auto_enabled = auto_update
        .map(|a| a.enabled)
        .or_else(|| state.cli_auto_update_settings.get(provider_id).copied())
        .unwrap_or(false);
    let auto_saving = state.cli_auto_update_saving.contains(provider_id);
    let install_confirm_pending =
        !offline_locked && state.cli_update_pending_confirm.as_deref() == Some(provider_id);
    let consent_pending =
        !offline_locked && state.cli_auto_update_pending_consent.as_deref() == Some(provider_id);
    let reinstalling_root = state.cli_reinstalling_root.as_deref();

    let mut title_group = div()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U));

    if let Some(label) = provider_label {
        title_group = title_group
            .child(provider_mark(provider_id, component_size::ICON_MD))
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(format!("{label} CLI")),
            );
    } else {
        title_group = title_group.child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.text_secondary))
                .child(lang.text("CLI 업데이트", "CLI update")),
        );
    }

    if let Some(ref ver) = status.current_version {
        title_group = title_group.child(
            div()
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.text_tertiary))
                .child(ver.clone()),
        );
    }

    if !check_label.is_empty() {
        if !lookup_supported
            || (!offline_locked
                && !check_failed
                && matches!(
                    check_status,
                    ProviderCliUpdateCheckStatus::Unavailable
                        | ProviderCliUpdateCheckStatus::Unknown
                ))
        {
            title_group = title_group.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_tertiary))
                    .child(check_label),
            );
        } else {
            title_group = title_group.child(status_pill(palette, "●", check_label, check_tone));
        }
    }

    if is_updating {
        title_group = title_group.child(status_pill(
            palette,
            "●",
            lang.text("업데이트 중…", "Updating…"),
            StatusTone::Idle,
        ));
    } else if let Some(ref last) = status.last_update {
        let (label, tone) = outcome_label_and_tone(last.outcome, lang);
        title_group = title_group.child(status_pill(palette, "●", label, tone));
    }

    let mut actions = render_wrap_row_tight();
    if lookup_supported {
        let cb = on_action.clone();
        let pid = provider_id.to_string();
        actions = actions.child(cli_small_btn_stateful(
            palette,
            ("provider-cli-refresh-btn", idx),
            lang.text("상태 새로고침", "Refresh status"),
            offline_locked || is_updating,
            move || {
                cb(ProviderSettingsAction::ReloadProviderCliUpdate(pid.clone()));
            },
        ));
    }

    if lookup_supported && !is_updating && !is_unsupported {
        let cb = on_action.clone();
        let pid = provider_id.to_string();
        actions = actions.child(cli_small_btn_stateful(
            palette,
            ("provider-cli-update-btn", idx),
            lang.text("CLI 업데이트", "Update CLI"),
            offline_locked,
            move || {
                cb(ProviderSettingsAction::RequestProviderCliUpdateConfirm(
                    pid.clone(),
                ))
            },
        ));
    }

    let header = render_wrap_row_between_clamped()
        .child(title_group)
        .child(actions);

    let mut container = div()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(header);

    if install_confirm_pending && lookup_supported && !is_updating && !is_unsupported {
        let (confirm_bg, confirm_fg) = primary_action_style(palette, true);
        let cb_cancel = on_action.clone();
        let cb_confirm = on_action.clone();
        let pid = provider_id.to_string();
        let version_line = lang_format!(
            lang,
            "현재 {} → 대상 {}",
            "Current {} → Target {}",
            status.current_version.as_deref().unwrap_or("?"),
            status.latest_version.as_deref().unwrap_or("?")
        );
        let mut confirm_box = div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line2))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(lang_format!(
                        lang,
                        "{} CLI 업데이트 확인",
                        "Confirm {} CLI update",
                        provider_label.unwrap_or(provider_id)
                    )),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_secondary))
                    .child(version_line),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_secondary))
                    .child(lang.text(
                        "같은 CLI 실행 파일을 쓰는 모든 계정에 동시에 영향을 미칩니다.",
                        "This affects every account using the same CLI executable.",
                    )),
            );
        if let Some(exec_path) = status.executable_path.as_deref().filter(|s| !s.is_empty()) {
            confirm_box = confirm_box.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_tertiary))
                    .child(exec_path.to_string()),
            );
        }
        confirm_box = confirm_box.child(
            render_wrap_row_tight()
                .child(cli_small_btn(
                    palette,
                    ("provider-cli-install-cancel", idx),
                    lang.text("취소", "Cancel"),
                    move || {
                        cb_cancel(ProviderSettingsAction::CancelProviderCliUpdateConfirm);
                    },
                ))
                .child(
                    div()
                        .id(("provider-cli-install-confirm", idx))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2_5U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(confirm_bg)
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(confirm_fg)
                        .cursor_pointer()
                        .on_click(move |_, _, _| {
                            cb_confirm(ProviderSettingsAction::TriggerProviderCliUpdate(
                                pid.clone(),
                            ));
                        })
                        .child(lang.text("업데이트 실행", "Run update")),
                ),
        );
        container = container.child(confirm_box);
    }

    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(method) = install_method_label(status.install_method.as_deref(), lang) {
        meta_parts.push(lang_format!(
            lang,
            "설치 방식: {method}",
            "Install method: {method}"
        ));
    }
    if let Some(checked) = status
        .checked_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        meta_parts.push(lang_format!(
            lang,
            "확인 시각: {checked}",
            "Checked: {checked}"
        ));
    }
    if let Some(path) = status
        .executable_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        meta_parts.push(path.to_string());
    }
    if !meta_parts.is_empty() {
        container = container.child(
            div()
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.text_tertiary))
                .child(meta_parts.join(" · ")),
        );
    }

    if let Some(last) = &status.last_update {
        let mut transition_parts = Vec::new();
        if last.before_version.is_some() || last.after_version.is_some() {
            let before = last.before_version.as_deref().unwrap_or("?");
            let after = last.after_version.as_deref().unwrap_or("?");
            transition_parts.push(format!("{before} → {after}"));
        }
        if let Some(detail_lbl) = outcome_detail_label(last.outcome_detail, lang) {
            transition_parts.push(detail_lbl.to_string());
        }
        if !transition_parts.is_empty() {
            container = container.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_tertiary))
                    .child(transition_parts.join(" · ")),
            );
        }
        if last.outcome == ProviderCliUpdateOutcome::Failed && !last.detail.trim().is_empty() {
            let (danger_fg, _, _) = danger_pill_colors(palette);
            container = container.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(danger_fg)
                    .child(last.detail.trim().to_string()),
            );
        }
    }

    if let Some(defer_text) =
        defer_reason_label(auto_update.and_then(|a| a.defer_reason.as_deref()), lang)
    {
        let full = match auto_update
            .and_then(|a| a.next_eligible_at.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(next_at) => lang_format!(
                lang,
                "{defer_text} · 예정: {next_at}",
                "{defer_text} · Due: {next_at}"
            ),
            None => defer_text,
        };
        container = container.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child(full),
        );
    }

    if let Some(paused) = auto_paused_reason_label(
        auto_update.and_then(|a| a.auto_paused_reason.as_deref()),
        lang,
    ) {
        container = container.child(
            div()
                .w_full()
                .p(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.text_primary))
                .child(paused),
        );
    }

    if let Some(guide) =
        recovery_guidance(status.last_update.as_ref(), auto_update, check_status, lang)
    {
        container = container.child(
            div()
                .w_full()
                .p(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child(guide),
        );
    }

    if let Some(err) = check_error_text {
        let (danger_fg, _, _) = danger_pill_colors(palette);
        container = container.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(err.to_string()),
        );
    }

    if !auto_update_supported && let Some(err) = auto_update_error_text {
        let (danger_fg, _, _) = danger_pill_colors(palette);
        container = container.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(err.to_string()),
        );
    }

    if auto_update_supported {
        let subtitle = if offline_locked {
            lang.text(
                "서버 연결이 끊겨 자동 업데이트 설정을 변경할 수 없습니다.",
                "Disconnected from the server. Automatic update settings are locked.",
            )
        } else if is_unsupported {
            if auto_enabled {
                lang.text("지원하지 않는 설치 방식입니다. 동의를 철회(끄기)할 수 있습니다.", "This install method isn't supported. You can withdraw your consent (turn off).")
            } else {
                lang.text(
                    "지원하지 않는 설치 방식에서는 자동 업데이트를 켤 수 없습니다.",
                    "Automatic updates can't be turned on with an unsupported install method.",
                )
            }
        } else if auto_saving {
            lang.text(
                "자동 업데이트 설정을 저장하고 서버 상태를 다시 확인하는 중입니다.",
                "Saving the automatic update setting and checking the server again.",
            )
        } else if auto_enabled {
            if auto_update.is_some_and(|a| !a.effective_enabled) {
                lang.text(
                    "동의가 저장되었지만 현재 자동 설치가 비활성 상태입니다.",
                    "Your consent is saved, but automatic install is currently off.",
                )
            } else {
                lang.text("배포 24시간 뒤 작업·승인 대기가 없을 때 설치하며 일시 오류만 하루 뒤 1회 재시도합니다.", "Installs 24 hours after release when no work or approval is pending. Only temporary errors are retried, once, a day later.")
            }
        } else {
            lang.text("기본값은 꺼짐입니다. 켜기 전에 24시간 대기·유휴 실행·1회 재시도 안내를 확인합니다.", "Off by default. Before you turn it on, review the 24-hour wait, idle-only install, and one retry.")
        };

        let mut auto_row = render_wrap_row_between_clamped().child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_primary))
                        .child(lang.text("자동 업데이트", "Automatic updates")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.text_tertiary))
                        .child(subtitle),
                ),
        );

        if !is_unsupported || auto_enabled {
            let cb = on_action.clone();
            let pid = provider_id.to_string();
            let next_enabled = !auto_enabled;
            let switch_locked = offline_locked || auto_saving || (next_enabled && is_unsupported);
            let toggle = render_settings_switch(
                ("provider-cli-auto-toggle", idx),
                &lang_format!(
                    lang,
                    "{} 자동 업데이트",
                    "{} automatic updates",
                    provider_label.unwrap_or(provider_id)
                ),
                auto_enabled,
                palette,
                lang,
            );
            let toggle = if switch_locked {
                toggle.opacity(opacity::MUTED)
            } else {
                toggle.on_click(move |_, _, _| {
                    if next_enabled {
                        cb(ProviderSettingsAction::RequestProviderCliAutoUpdateConsent(
                            pid.clone(),
                        ));
                    } else {
                        cb(ProviderSettingsAction::SetProviderCliAutoUpdate {
                            provider_id: pid.clone(),
                            enabled: false,
                        });
                    }
                })
            };
            auto_row = auto_row.child(toggle);
        }

        let mut auto_box = div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(auto_row);

        if let Some(err) = auto_update_error_text {
            let (danger_fg, _, _) = danger_pill_colors(palette);
            auto_box = auto_box.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        if consent_pending {
            let (confirm_bg, confirm_fg) = primary_action_style(palette, true);
            let cb_cancel = on_action.clone();
            let cb_confirm = on_action.clone();
            let pid = provider_id.to_string();
            auto_box =
                auto_box.child(
                    div()
                        .w_full()
                        .p(px(space::S2_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s1))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(rgba(palette.line2))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child(lang_format!(
                                    lang,
                                    "{} 자동 업데이트 켜기 확인",
                                    "Turn on automatic updates for {}",
                                    provider_label.unwrap_or(provider_id)
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.text_secondary))
                                .child(lang.text(
                                    AUTO_UPDATE_CONSENT_SUMMARY,
                                    AUTO_UPDATE_CONSENT_SUMMARY_EN,
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.text_tertiary))
                                .child(lang.text(
                                    AUTO_UPDATE_CONSENT_RETRY_NOTE,
                                    AUTO_UPDATE_CONSENT_RETRY_NOTE_EN,
                                )),
                        )
                        .child(
                            render_wrap_row_tight()
                                .child(cli_small_btn(
                                    palette,
                                    ("provider-cli-consent-cancel", idx),
                                    lang.text("취소", "Cancel"),
                                    move || {
                                        cb_cancel(
                                        ProviderSettingsAction::CancelProviderCliAutoUpdateConsent,
                                    );
                                    },
                                ))
                                .child(
                                    div()
                                        .id(("provider-cli-consent-confirm", idx))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2_5U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(confirm_bg)
                                        .text_size(px(type_scale::XS3))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(confirm_fg)
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            if auto_saving || is_unsupported {
                                                return;
                                            }
                                            cb_confirm(
                                                ProviderSettingsAction::SetProviderCliAutoUpdate {
                                                    provider_id: pid.clone(),
                                                    enabled: true,
                                                },
                                            );
                                        })
                                        .child(if auto_saving {
                                            lang.text("저장 중…", "Saving…")
                                        } else {
                                            lang.text("켜기", "Turn on")
                                        }),
                                ),
                        ),
                );
        }

        container = container.child(auto_box);
    }

    if let Some(post_check) = status.post_update_check.as_ref() {
        let (pc_label, pc_tone) = post_update_check_status_label(post_check.status, lang);
        let items = build_post_update_check_items(Some(post_check), lang);
        let has_login_failure = items
            .iter()
            .any(|item| item.domain == "login" && item.state == PostUpdateItemState::Needs);

        let mut pc_box = div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                render_wrap_row_between_clamped()
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_primary))
                            .child(lang.text(
                                "설치 후 기능 확인 (버전 판정과 분리)",
                                "Feature check after install (separate from the version result)",
                            )),
                    )
                    .child(status_pill(palette, "●", pc_label, pc_tone)),
            );

        for (item_idx, item) in items.into_iter().enumerate() {
            let mut item_row = render_wrap_row_between_clamped().child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_primary))
                            .child(item.label),
                    )
                    .when_some(item.detail, |col, detail| {
                        let (danger_fg, _, _) = danger_pill_colors(palette);
                        col.child(
                            div()
                                .text_size(px(type_scale::XS3))
                                .text_color(danger_fg)
                                .child(detail),
                        )
                    }),
            );

            match item.state {
                PostUpdateItemState::Ok => {
                    item_row = item_row.child(status_pill(
                        palette,
                        "●",
                        lang.text("정상", "OK"),
                        StatusTone::Done,
                    ));
                }
                PostUpdateItemState::Unverified => {
                    item_row = item_row.child(status_pill(
                        palette,
                        "●",
                        lang.text("미확인", "Not checked"),
                        StatusTone::Idle,
                    ));
                }
                PostUpdateItemState::Needs => {
                    let cb = on_action.clone();
                    let pid = provider_id.to_string();
                    item_row = item_row.child(cli_small_btn_stateful(
                        palette,
                        ("provider-cli-postcheck-recheck", idx * 16 + item_idx),
                        lang.text("상태 새로고침", "Refresh status"),
                        offline_locked || is_updating,
                        move || {
                            cb(ProviderSettingsAction::ReloadProviderCliUpdate(pid.clone()));
                        },
                    ));
                }
            }
            pc_box = pc_box.child(item_row);
        }

        if has_login_failure {
            pc_box = pc_box.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_tertiary))
                    .child(lang.text(
                        "로그인 확인 실패 때문에 앱 전체나 다른 계정을 로그아웃하지 않습니다.",
                        "A failed sign-in check never signs you out of the app or other accounts.",
                    )),
            );
        }

        container = container.child(pc_box);
    }

    if status.af_reinstall_needed {
        let mut banner = div()
            .w_full()
            .p(px(space::S2U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.text_primary))
                    .child(lang.text(
                        "이 프로바이더를 쓰는 af 프로젝트는 재설치가 필요합니다",
                        "af projects that use this provider need a reinstall",
                    )),
            );
        match &status.af_reinstall_roots {
            None => {
                let cb = on_action.clone();
                let pid = provider_id.to_string();
                banner = banner.child(cli_small_btn_stateful(
                    palette,
                    ("provider-cli-reinstall-reload-btn", idx),
                    lang.text("목록 다시 불러오기", "Reload list"),
                    offline_locked,
                    move || cb(ProviderSettingsAction::ReloadProviderCliUpdate(pid.clone())),
                ));
            }
            Some(roots) => {
                for (root_idx, root) in roots.iter().enumerate() {
                    let cb = on_action.clone();
                    let pid = provider_id.to_string();
                    let root_path = root.clone();
                    let busy = reinstalling_root == Some(root.as_str());
                    let btn_label = if busy {
                        lang.text("재설치 중…", "Reinstalling…")
                    } else {
                        lang.text("재설치", "Reinstall")
                    };
                    banner = banner.child(
                        render_wrap_row_between_clamped()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.text_secondary))
                                    .child(root.clone()),
                            )
                            .child(cli_small_btn_stateful(
                                palette,
                                ("provider-cli-reinstall-btn", idx * 64 + root_idx),
                                btn_label,
                                offline_locked || busy,
                                move || {
                                    cb(ProviderSettingsAction::ReinstallAfRoot {
                                        provider_id: pid.clone(),
                                        root: root_path.clone(),
                                    });
                                },
                            )),
                    );
                }
            }
        }
        if let Some(err) = reinstall_error_text {
            let (danger_fg, _, _) = danger_pill_colors(palette);
            banner = banner.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }
        container = container.child(banner);
    } else if let Some(err) = reinstall_error_text {
        let (danger_fg, _, _) = danger_pill_colors(palette);
        container = container.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(err.to_string()),
        );
    }

    container
}

fn cli_small_btn(
    palette: &'static ThemePalette,
    id: impl Into<ElementId>,
    label: &str,
    on_click: impl Fn() + 'static,
) -> Stateful<Div> {
    cli_small_btn_stateful(palette, id, label, false, on_click)
}

fn cli_small_btn_stateful(
    palette: &'static ThemePalette,
    id: impl Into<ElementId>,
    label: &str,
    disabled: bool,
    on_click: impl Fn() + 'static,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s3))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.line2))
        .text_size(px(type_scale::XS3))
        .font_weight(FontWeight::MEDIUM)
        .child(label.to_string());
    if disabled {
        base.opacity(opacity::MUTED)
            .text_color(rgb(palette.text_tertiary))
    } else {
        base.hover(|s| s.bg(rgb(palette.s1)))
            .text_color(rgb(palette.text_primary))
            .cursor_pointer()
            .on_click(move |_, _, _| on_click())
    }
}

#[cfg(test)]
mod tests {
    use desk_protocol::{ProviderDescriptorDto, ProviderInfo, ProviderRegistry};

    use super::*;

    fn sample_status(provider: &str) -> ProviderCliUpdateStatus {
        ProviderCliUpdateStatus {
            provider: provider.into(),
            installed: true,
            current_version: None,
            latest_version: None,
            new_version_available: None,
            check_status: None,
            latest_published_at: None,
            checked_at: None,
            install_method: None,
            executable_path: None,
            state: ProviderCliUpdateState::Idle,
            last_update: None,
            af_reinstall_needed: false,
            af_reinstall_roots: None,
            auto_update: None,
            post_update_check: None,
        }
    }

    #[test]
    fn check_status_distinguishes_all_four_states() {
        let up_to_date = ProviderCliUpdateStatus {
            current_version: Some("2.1.353".into()),
            latest_version: Some("2.1.353".into()),
            new_version_available: Some(false),
            check_status: Some(ProviderCliUpdateCheckStatus::UpToDate),
            ..sample_status("claude")
        };
        assert_eq!(
            resolve_check_status(&up_to_date),
            ProviderCliUpdateCheckStatus::UpToDate
        );
        assert_eq!(
            check_status_label_and_tone(
                ProviderCliUpdateCheckStatus::UpToDate,
                Some("2.1.353"),
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .0,
            "최신"
        );

        let update_avail = ProviderCliUpdateStatus {
            check_status: Some(ProviderCliUpdateCheckStatus::UpdateAvailable),
            latest_version: Some("0.180.0".into()),
            ..up_to_date.clone()
        };
        assert_eq!(
            check_status_label_and_tone(
                resolve_check_status(&update_avail),
                update_avail.latest_version.as_deref(),
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .0,
            "새 버전 있음 (0.180.0)"
        );

        let unsupported = ProviderCliUpdateStatus {
            check_status: Some(ProviderCliUpdateCheckStatus::UnsupportedInstallMethod),
            ..up_to_date.clone()
        };
        assert_eq!(
            check_status_label_and_tone(
                resolve_check_status(&unsupported),
                None,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .0,
            "지원하지 않는 설치 방식"
        );
        assert!(
            recovery_guidance(
                None,
                None,
                resolve_check_status(&unsupported),
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .is_some()
        );

        let unavailable = sample_status("agy");
        assert_eq!(
            resolve_check_status(&unavailable),
            ProviderCliUpdateCheckStatus::Unavailable
        );
    }

    #[test]
    fn deduplicates_installations_sharing_executable_path() {
        let mut state = ProviderAccountsViewState {
            registry: ProviderRegistry::new(vec![
                ProviderDescriptorDto {
                    id: "claude".into(),
                    display_name: "Claude".into(),
                    ..Default::default()
                },
                ProviderDescriptorDto {
                    id: "codex".into(),
                    display_name: "Codex".into(),
                    ..Default::default()
                },
            ]),
            installed_providers: vec![
                ProviderInfo {
                    id: "claude".into(),
                    display_name: "Claude".into(),
                    capabilities: Default::default(),
                    models: Vec::new(),
                    dropped_models: None,
                },
                ProviderInfo {
                    id: "codex".into(),
                    display_name: "Codex".into(),
                    capabilities: Default::default(),
                    models: Vec::new(),
                    dropped_models: None,
                },
            ],
            cli_update_available: true,
            ..Default::default()
        };
        state.cli_updates.insert(
            "claude".into(),
            ProviderCliUpdateStatus {
                executable_path: Some("/usr/local/bin/shared-cli".into()),
                ..sample_status("claude")
            },
        );
        state.cli_updates.insert(
            "codex".into(),
            ProviderCliUpdateStatus {
                executable_path: Some("/usr/local/bin/shared-cli".into()),
                ..sample_status("codex")
            },
        );
        let deduped = deduplicate_cli_update_provider_ids(&state);
        assert_eq!(deduped.len(), 1);

        let mut uncached_state = ProviderAccountsViewState {
            registry: state.registry.clone(),
            installed_providers: state.installed_providers.clone(),
            cli_update_available: true,
            ..Default::default()
        };
        uncached_state
            .cli_update_errors
            .insert("claude".into(), "timeout".into());
        let empty_targets = deduplicate_cli_update_provider_ids(&uncached_state);
        assert!(empty_targets.is_empty());
        let failed = collect_uncached_cli_check_errors(&uncached_state, &empty_targets);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, "claude");
        assert_eq!(failed[0].2, "timeout");
    }

    #[test]
    fn post_update_check_covers_all_eight_domains_and_isolates_failures() {
        let check = ProviderCliPostUpdateCheck {
            status: ProviderCliPostUpdateCheckStatus::Degraded,
            issues: vec![
                "login: check delayed".into(),
                "mcp: server disconnected".into(),
                "skills: manifest reload needed".into(),
                "project default restore failed".into(),
            ],
        };
        let items = build_post_update_check_items(
            Some(&check),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(items.len(), 9);
        assert_eq!(
            items.iter().find(|i| i.domain == "login").unwrap().state,
            PostUpdateItemState::Needs
        );
        assert_eq!(
            items.iter().find(|i| i.domain == "mcp").unwrap().state,
            PostUpdateItemState::Needs
        );
        assert_eq!(
            items.iter().find(|i| i.domain == "skills").unwrap().state,
            PostUpdateItemState::Needs
        );
        assert_eq!(
            items.iter().find(|i| i.domain == "other").unwrap().state,
            PostUpdateItemState::Needs
        );
        assert_eq!(
            items.iter().find(|i| i.domain == "accounts").unwrap().state,
            PostUpdateItemState::Unverified
        );

        let unverified = ProviderCliPostUpdateCheck {
            status: ProviderCliPostUpdateCheckStatus::Unverified,
            issues: Vec::new(),
        };
        let unverified_items = build_post_update_check_items(
            Some(&unverified),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(unverified_items.len(), 8);
        assert!(
            unverified_items
                .iter()
                .all(|i| i.state == PostUpdateItemState::Unverified)
        );

        let passed = ProviderCliPostUpdateCheck {
            status: ProviderCliPostUpdateCheckStatus::Passed,
            issues: Vec::new(),
        };
        let passed_items = build_post_update_check_items(
            Some(&passed),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(passed_items.len(), 8);
        assert!(
            passed_items
                .iter()
                .all(|i| i.state == PostUpdateItemState::Ok)
        );
    }

    #[test]
    fn defer_and_paused_reasons_produce_korean_guidance() {
        for reason in [
            "af_run_active",
            "provider_turn_running",
            "approval_pending",
            "auth_in_progress",
            "state_unknown",
            "release_soak_pending",
            "retry_backoff",
        ] {
            let text = defer_reason_label(
                Some(reason),
                crate::ui_components::nara::NaraDisplayLang::Ko,
            )
            .expect("defer text");
            assert!(text.contains(reason));
        }
        assert!(
            auto_paused_reason_label(
                Some("post_update_check_degraded"),
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .expect("paused")
            .contains("일시 중지")
        );
    }

    #[test]
    fn panel_auto_update_enabled_requires_provider_opt_in_flag() {
        let mut state = ProviderAccountsViewState {
            registry: ProviderRegistry::new(vec![ProviderDescriptorDto {
                id: "codex".into(),
                display_name: "Codex".into(),
                ..Default::default()
            }]),
            installed_providers: vec![ProviderInfo {
                id: "codex".into(),
                display_name: "Codex".into(),
                capabilities: Default::default(),
                models: Vec::new(),
                dropped_models: None,
            }],
            cli_update_available: true,
            cli_auto_update_available: true,
            ..Default::default()
        };
        state
            .cli_updates
            .insert("codex".into(), sample_status("codex"));
        let targets = deduplicate_cli_update_provider_ids(&state);
        assert_eq!(targets.len(), 1);
        assert!(!panel_auto_update_enabled(&state, &targets));

        state.account_capabilities_by_provider.insert(
            "codex".into(),
            desk_protocol::ProviderAccountCapabilities {
                opt_in_auto_update: true,
                ..desk_protocol::ProviderAccountCapabilities::DEFAULT_DISABLED
            },
        );
        assert!(panel_auto_update_enabled(&state, &targets));

        state.cli_auto_update_available = false;
        assert!(!panel_auto_update_enabled(&state, &targets));
    }
}
