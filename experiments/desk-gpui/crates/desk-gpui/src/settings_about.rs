use super::*;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use desk_protocol::{
    ProviderCliUpdateSummaryDisplayState, ProviderCliUpdateSummaryItem, SetupCheck,
    SetupCheckState, SetupStatusResponse,
};

use crate::app_updates::{
    InstalledBuildSource, InstalledMacAppBuild, cli_summary_state_label, compare_release_versions,
};

const MAX_BUNDLED_NOTICES_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RENDERED_NOTICE_ENTRIES: usize = 120;
const MAX_RENDERED_RAW_LINES: usize = 200;
const NOTICES_RELATIVE_PATH: &str = "Contents/Resources/THIRD_PARTY_NOTICES.txt";

#[derive(Clone)]
pub struct AboutNavigationCallbacks {
    pub on_open_updates: Arc<dyn Fn() + Send + Sync>,
    pub on_open_mobile_pairing: Arc<dyn Fn() + Send + Sync>,
    pub on_open_setup: Arc<dyn Fn() + Send + Sync>,
    pub on_open_privacy: Arc<dyn Fn() + Send + Sync>,
    pub on_open_safety: Arc<dyn Fn() + Send + Sync>,
}

impl Default for AboutNavigationCallbacks {
    fn default() -> Self {
        Self {
            on_open_updates: Arc::new(|| {}),
            on_open_mobile_pairing: Arc::new(|| {}),
            on_open_setup: Arc::new(|| {}),
            on_open_privacy: Arc::new(|| {}),
            on_open_safety: Arc::new(|| {}),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AboutSubview {
    #[default]
    Main,
    Notices,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AboutNoticesMode {
    #[default]
    List,
    Raw,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeEntry {
    pub section: String,
    pub name: String,
    pub version: Option<String>,
    pub license: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticesVersionStatus {
    Matched(String),
    UnstampedInBundle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundledNoticesLoadState {
    Loaded {
        path_display: String,
        full_text: String,
        version_status: NoticesVersionStatus,
        entries: Vec<NoticeEntry>,
    },
    Missing {
        expected_path: String,
    },
    UnsupportedEnvironment {
        detail: String,
    },
    VersionMismatch {
        path_display: String,
        expected_version: String,
        found_version: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct AboutSettingsState {
    pub(crate) subview: AboutSubview,
    pub(crate) notices_mode: AboutNoticesMode,
    pub(crate) notices_state: BundledNoticesLoadState,
    pub(crate) notices_loaded_for_version: Option<String>,
    pub(crate) notices_search_input: ComposerBuffer,
    pub(crate) notices_raw_limit: usize,
}

impl Default for AboutSettingsState {
    fn default() -> Self {
        Self {
            subview: AboutSubview::Main,
            notices_mode: AboutNoticesMode::List,
            notices_state: BundledNoticesLoadState::UnsupportedEnvironment {
                detail: String::new(),
            },
            notices_loaded_for_version: None,
            notices_search_input: ComposerBuffer::new(),
            notices_raw_limit: MAX_RENDERED_RAW_LINES,
        }
    }
}

impl AboutSettingsState {
    pub(crate) fn ensure_notices_loaded(&mut self, installed: &InstalledMacAppBuild) {
        let key = format!("{:?}:{}", installed.source, installed.display_label());
        if self.notices_loaded_for_version.as_deref() == Some(key.as_str()) {
            return;
        }
        let exe = std::env::current_exe().ok();
        self.notices_state = load_bundled_notices_from_exe(exe.as_deref(), installed);
        self.notices_loaded_for_version = Some(key);
        self.notices_raw_limit = MAX_RENDERED_RAW_LINES;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_notices_state_for_test(
        &mut self,
        installed: &InstalledMacAppBuild,
        state: BundledNoticesLoadState,
    ) {
        let key = format!("{:?}:{}", installed.source, installed.display_label());
        self.notices_state = state;
        self.notices_loaded_for_version = Some(key);
        self.notices_raw_limit = MAX_RENDERED_RAW_LINES;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutVersionTone {
    Ok,
    Warn,
    Bad,
    Neutral,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutVersionRow {
    pub id: String,
    pub label: String,
    pub version: String,
    pub detail: String,
    pub checked_at: String,
    pub badge: String,
    pub tone: AboutVersionTone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutVersionSnapshot {
    pub banner: Option<(AboutVersionTone, String, String)>,
    pub app_row: AboutVersionRow,
    pub server_row: AboutVersionRow,
    pub cli_rows: Vec<AboutVersionRow>,
}

pub fn resolve_bundled_notices_path_from_exe(exe_path: &Path) -> Option<PathBuf> {
    let macos_dir = exe_path.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let app_bundle = contents_dir.parent()?;
    if app_bundle.extension()?.to_str()? != "app" {
        return None;
    }
    Some(
        contents_dir
            .join("Resources")
            .join("THIRD_PARTY_NOTICES.txt"),
    )
}

fn normalize_version_token(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    without_v
        .split_whitespace()
        .next()
        .unwrap_or(without_v)
        .trim_end_matches(|c: char| matches!(c, ',' | ';' | ')'))
        .to_string()
}

fn declared_notices_version_matches(found: &str, installed: &InstalledMacAppBuild) -> bool {
    let trimmed = found.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (ver_part, build_part) = match without_v.split_once(char::is_whitespace) {
        Some((ver, rest)) => {
            let rest = rest.trim();
            if rest.is_empty() {
                (ver, None)
            } else if let Some(inner) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
                let inner = inner.trim();
                if inner.is_empty() {
                    return false;
                }
                (ver, Some(inner))
            } else {
                return false;
            }
        }
        None => (without_v, None),
    };
    let norm_found = normalize_version_token(ver_part);
    let norm_expected = normalize_version_token(&installed.version);
    if norm_found.is_empty() || norm_found != norm_expected {
        return false;
    }
    match build_part {
        Some(found_build) => installed
            .build_number
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some_and(|expected_build| found_build == expected_build),
        None => true,
    }
}

pub fn extract_declared_notices_version(text: &str) -> Option<String> {
    for raw_line in text.lines().take(24) {
        let line = raw_line.trim();
        for prefix in [
            "Distribution version:",
            "App version:",
            "Nara version:",
            "Bundle version:",
            "Version:",
        ] {
            if let Some(rest) = line.strip_prefix(prefix) {
                let value = rest.trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn is_notice_package_section(section: &str) -> bool {
    section.starts_with("JavaScript / Node Packages") || section.starts_with("Rust Crates")
}

pub fn parse_notice_entries(text: &str) -> Vec<NoticeEntry> {
    let mut entries = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut current_section = String::from("General");
    let mut in_package_section = false;
    let mut ix = 0usize;

    while ix < lines.len() {
        let trimmed = lines[ix].trim();
        if ix + 1 < lines.len() {
            let next_trimmed = lines[ix + 1].trim();
            let is_rule = !next_trimmed.is_empty()
                && (next_trimmed.bytes().all(|b| b == b'-')
                    || next_trimmed.bytes().all(|b| b == b'='));
            if is_rule && !trimmed.is_empty() {
                current_section = trimmed.to_string();
                in_package_section = is_notice_package_section(&current_section);
                ix += 2;
                continue;
            }
        }
        if in_package_section && let Some(rest) = trimmed.strip_prefix("- ") {
            if let Some(entry) = parse_package_bullet_line(&current_section, rest) {
                entries.push(entry);
            }
        }
        ix += 1;
    }

    entries
}

fn parse_package_bullet_line(section: &str, rest: &str) -> Option<NoticeEntry> {
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (head, detail) = match trimmed.split_once(" - ") {
        Some((left, right)) => (left.trim(), right.trim().to_string()),
        None => (trimmed, String::new()),
    };
    let (name_ver, license) = if let Some(open) = head.rfind(" (") {
        if head.ends_with(')') {
            let lic = head[open + 2..head.len() - 1].trim();
            (
                head[..open].trim(),
                (!lic.is_empty()).then(|| lic.to_string()),
            )
        } else {
            (head, None)
        }
    } else {
        (head, None)
    };

    let (name, version) = split_package_name_version(name_ver);
    if name.is_empty() {
        return None;
    }
    Some(NoticeEntry {
        section: section.to_string(),
        name,
        version,
        license,
        detail,
    })
}

fn split_package_name_version(name_ver: &str) -> (String, Option<String>) {
    let trimmed = name_ver.trim();
    let search_start = if trimmed.starts_with('@') { 1 } else { 0 };
    if let Some(rel_at) = trimmed[search_start..].rfind('@') {
        let at_idx = search_start + rel_at;
        let name = trimmed[..at_idx].trim();
        let ver = trimmed[at_idx + 1..].trim();
        if !name.is_empty() && !ver.is_empty() {
            return (name.to_string(), Some(ver.to_string()));
        }
    }
    (trimmed.to_string(), None)
}

pub fn load_bundled_notices_from_exe(
    exe_path: Option<&Path>,
    installed: &InstalledMacAppBuild,
) -> BundledNoticesLoadState {
    if installed.source != InstalledBuildSource::MacAppBundle {
        return BundledNoticesLoadState::UnsupportedEnvironment {
            detail: format!(
                "{NOTICES_RELATIVE_PATH} is bundled only in packaged Mac .app builds (add-macos-notices.sh)."
            ),
        };
    }

    let Some(notices_path) = exe_path.and_then(resolve_bundled_notices_path_from_exe) else {
        return BundledNoticesLoadState::UnsupportedEnvironment {
            detail: format!("Unable to resolve .app bundle path for {NOTICES_RELATIVE_PATH}."),
        };
    };

    let Ok(meta) = std::fs::symlink_metadata(&notices_path) else {
        return BundledNoticesLoadState::Missing {
            expected_path: NOTICES_RELATIVE_PATH.to_string(),
        };
    };
    if meta.file_type().is_symlink()
        || !meta.is_file()
        || meta.len() == 0
        || meta.len() > MAX_BUNDLED_NOTICES_BYTES
    {
        return BundledNoticesLoadState::Missing {
            expected_path: NOTICES_RELATIVE_PATH.to_string(),
        };
    }

    let Ok(full_text) = std::fs::read_to_string(&notices_path) else {
        return BundledNoticesLoadState::Missing {
            expected_path: NOTICES_RELATIVE_PATH.to_string(),
        };
    };
    if full_text.trim().is_empty() {
        return BundledNoticesLoadState::Missing {
            expected_path: NOTICES_RELATIVE_PATH.to_string(),
        };
    }

    let version_status = match extract_declared_notices_version(&full_text) {
        Some(found) => {
            if !declared_notices_version_matches(&found, installed) {
                return BundledNoticesLoadState::VersionMismatch {
                    path_display: NOTICES_RELATIVE_PATH.to_string(),
                    expected_version: installed.display_label(),
                    found_version: found,
                };
            }
            NoticesVersionStatus::Matched(found)
        }
        None => NoticesVersionStatus::UnstampedInBundle,
    };

    let entries = parse_notice_entries(&full_text);
    BundledNoticesLoadState::Loaded {
        path_display: NOTICES_RELATIVE_PATH.to_string(),
        full_text,
        version_status,
        entries,
    }
}

pub fn filter_notice_entries<'a>(entries: &'a [NoticeEntry], query: &str) -> Vec<&'a NoticeEntry> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|entry| {
            entry.name.to_lowercase().contains(&needle)
                || entry.version.as_deref().is_some_and(|v| {
                    v.to_lowercase().contains(&needle)
                        || format!("{}@{v}", entry.name)
                            .to_lowercase()
                            .contains(&needle)
                        || format!("{} @{v}", entry.name)
                            .to_lowercase()
                            .contains(&needle)
                })
                || entry
                    .license
                    .as_deref()
                    .is_some_and(|l| l.to_lowercase().contains(&needle))
                || entry.section.to_lowercase().contains(&needle)
                || entry.detail.to_lowercase().contains(&needle)
        })
        .collect()
}

pub fn filter_notice_raw_window(
    full_text: &str,
    query: &str,
    max_lines: usize,
) -> (String, usize, usize, usize) {
    let needle = query.trim().to_lowercase();
    let total_lines = full_text.lines().count();
    let mut matched = 0usize;
    let mut shown = Vec::new();
    for (idx, line) in full_text.lines().enumerate() {
        let keep = needle.is_empty() || line.to_lowercase().contains(&needle);
        if keep {
            matched += 1;
            if shown.len() < max_lines {
                if needle.is_empty() {
                    shown.push(line.to_string());
                } else {
                    shown.push(format!("L{}: {line}", idx + 1));
                }
            }
        }
    }
    let shown_count = shown.len();
    (shown.join("\n"), shown_count, matched, total_lines)
}

pub fn filter_notice_raw_excerpt(
    full_text: &str,
    query: &str,
    max_lines: usize,
) -> (String, usize, usize) {
    let (excerpt, _shown, matched, total_lines) =
        filter_notice_raw_window(full_text, query, max_lines);
    (excerpt, matched, total_lines)
}

fn format_checked_label(raw: Option<&str>, fallback: &str) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.to_string())
}

fn build_cli_row_from_setup_check(
    check: &SetupCheck,
    summary_match: Option<&ProviderCliUpdateSummaryItem>,
    setup_checked_at: Option<&str>,
    lang: NaraDisplayLang,
) -> AboutVersionRow {
    let label = if check.label.trim().is_empty() {
        check.id.clone()
    } else {
        check.label.trim().to_string()
    };
    let checked_at = format_checked_label(
        summary_match
            .and_then(|s| s.checked_at.as_deref())
            .or(setup_checked_at),
        lang.text("확인 시각 없음", "No check timestamp"),
    );

    if !check.installed {
        if check.state == SetupCheckState::Missing {
            let detail = if !check.message.trim().is_empty() {
                check.message.trim().to_string()
            } else {
                lang.text(
                    "이 컴퓨터에 실행 파일이 없습니다. 설치 도움말만 제공합니다.",
                    "Executable not found on this machine. Help guidance only.",
                )
                .to_string()
            };
            return AboutVersionRow {
                id: check.id.clone(),
                label,
                version: lang.text("미설치", "Not installed").to_string(),
                detail,
                checked_at,
                badge: lang.text("미설치", "Not installed").to_string(),
                tone: AboutVersionTone::Neutral,
            };
        }
        let is_err = check.state == SetupCheckState::Error;
        return AboutVersionRow {
            id: check.id.clone(),
            label,
            version: lang.text("확인 불가", "Unavailable").to_string(),
            detail: if !check.message.trim().is_empty() {
                check.message.trim().to_string()
            } else {
                lang.text(
                    "설치 상태를 확인하지 못했습니다. 최신으로 표시하지 않습니다.",
                    "Could not verify installation status. Not marked up to date.",
                )
                .to_string()
            },
            checked_at,
            badge: if is_err {
                lang.text("확인 실패", "Check failed").to_string()
            } else {
                lang.text("미확인", "Unverified").to_string()
            },
            tone: if is_err {
                AboutVersionTone::Bad
            } else {
                AboutVersionTone::Neutral
            },
        };
    }

    let version = check
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            summary_match
                .and_then(|s| s.current_version.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(ToOwned::to_owned);

    if matches!(check.state, SetupCheckState::Error) {
        return AboutVersionRow {
            id: check.id.clone(),
            label,
            version: version.unwrap_or_else(|| lang.text("확인 불가", "Unavailable").to_string()),
            detail: if !check.message.trim().is_empty() {
                check.message.trim().to_string()
            } else {
                lang.text(
                    "버전 확인에 실패했습니다. 최신으로 표시하지 않습니다.",
                    "Version check failed. Not marked up to date.",
                )
                .to_string()
            },
            checked_at,
            badge: lang.text("확인 실패", "Check failed").to_string(),
            tone: AboutVersionTone::Bad,
        };
    }

    if let Some(summary) = summary_match {
        let badge = cli_summary_state_label(
            summary.display_state,
            summary.latest_version.as_deref(),
            lang,
        );
        let tone = match summary.display_state {
            ProviderCliUpdateSummaryDisplayState::UpToDate => AboutVersionTone::Ok,
            ProviderCliUpdateSummaryDisplayState::UpdateAvailable => AboutVersionTone::Warn,
            ProviderCliUpdateSummaryDisplayState::Unavailable => AboutVersionTone::Bad,
            _ => AboutVersionTone::Neutral,
        };
        let detail = match summary.display_state {
            ProviderCliUpdateSummaryDisplayState::Unavailable
            | ProviderCliUpdateSummaryDisplayState::Unknown => lang
                .text(
                    "최신 여부를 확인하지 못했습니다. 최신으로 표시하지 않습니다.",
                    "Could not verify whether a newer version exists. Not marked up to date.",
                )
                .to_string(),
            ProviderCliUpdateSummaryDisplayState::UnsupportedInstallMethod => lang
                .text(
                    "현재 설치 방식은 자동 비교를 지원하지 않습니다.",
                    "Current install method does not support automatic update checks.",
                )
                .to_string(),
            _ => lang
                .text(
                    "실행 경로에서 확인된 명령줄 도구 버전입니다.",
                    "CLI version detected from the executable path.",
                )
                .to_string(),
        };
        return AboutVersionRow {
            id: check.id.clone(),
            label,
            version: version.unwrap_or_else(|| lang.text("확인 불가", "Unavailable").to_string()),
            detail,
            checked_at,
            badge,
            tone,
        };
    }

    match version {
        Some(ver) => AboutVersionRow {
            id: check.id.clone(),
            label,
            version: ver,
            detail: lang
                .text(
                    "서버 도구 점검에서 확인한 실제 설치 버전입니다.",
                    "Installed version verified by server tool check.",
                )
                .to_string(),
            checked_at,
            badge: lang.text("확인됨", "Verified").to_string(),
            tone: AboutVersionTone::Ok,
        },
        None => AboutVersionRow {
            id: check.id.clone(),
            label,
            version: lang.text("확인 불가", "Unavailable").to_string(),
            detail: lang
                .text(
                    "실행 파일은 있으나 버전 응답을 확인하지 못했습니다.",
                    "Executable found, but version output could not be verified.",
                )
                .to_string(),
            checked_at,
            badge: lang.text("미확인", "Unverified").to_string(),
            tone: AboutVersionTone::Neutral,
        },
    }
}

fn build_cli_row_from_summary(
    item: &ProviderCliUpdateSummaryItem,
    lang: NaraDisplayLang,
) -> AboutVersionRow {
    let version = item
        .current_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| lang.text("확인 불가", "Unavailable").to_string());
    let checked_at = format_checked_label(
        item.checked_at.as_deref(),
        lang.text("확인 시각 없음", "No check timestamp"),
    );
    let badge = cli_summary_state_label(item.display_state, item.latest_version.as_deref(), lang);
    let tone = match item.display_state {
        ProviderCliUpdateSummaryDisplayState::UpToDate => AboutVersionTone::Ok,
        ProviderCliUpdateSummaryDisplayState::UpdateAvailable => AboutVersionTone::Warn,
        ProviderCliUpdateSummaryDisplayState::Unavailable => AboutVersionTone::Bad,
        _ => AboutVersionTone::Neutral,
    };
    let detail = match item.display_state {
        ProviderCliUpdateSummaryDisplayState::Unavailable
        | ProviderCliUpdateSummaryDisplayState::Unknown => lang
            .text(
                "버전 또는 최신 여부를 확인하지 못했습니다. 최신으로 표시하지 않습니다.",
                "Could not verify version or update status. Not marked up to date.",
            )
            .to_string(),
        _ => lang
            .text(
                "서버 CLI 업데이트 요약에서 확인한 버전입니다.",
                "Version reported by the server CLI update summary.",
            )
            .to_string(),
    };
    AboutVersionRow {
        id: item.provider.clone(),
        label: item.provider.clone(),
        version,
        detail,
        checked_at,
        badge,
        tone,
    }
}

pub fn build_about_version_snapshot(
    installed: &InstalledMacAppBuild,
    server_connected: bool,
    server_switched_unverified: bool,
    server_version: &str,
    server_checked_at: Option<&str>,
    setup_status: Option<&SetupStatusResponse>,
    setup_status_error: Option<&str>,
    updates: Option<&UpdateStatusResponse>,
    lang: NaraDisplayLang,
) -> AboutVersionSnapshot {
    let trimmed_server = server_version.trim();
    let can_show_cli = server_connected && !server_switched_unverified;
    let server_verified = can_show_cli && !trimmed_server.is_empty();

    let app_detail = match installed.source {
        InstalledBuildSource::MacAppBundle => lang
            .text("Contents/Info.plist 기준", "From Contents/Info.plist")
            .to_string(),
        InstalledBuildSource::CargoPackage => lang
            .text(
                "로컬 Cargo 빌드 상수 기준",
                "From local Cargo build metadata",
            )
            .to_string(),
    };

    let mut app_badge = installed.source_badge(lang).to_string();
    let mut app_tone = AboutVersionTone::Ok;
    let mut app_detail_final = app_detail;
    let mut banner: Option<(AboutVersionTone, String, String)> = None;

    if !server_connected {
        banner = Some((
            AboutVersionTone::Bad,
            lang.text(
                "연결이 끊겨 버전을 확인하지 못했습니다",
                "Couldn't verify versions while offline",
            )
            .to_string(),
            lang.text(
                "이전 서버의 확인 결과는 재사용하지 않습니다. 확인하지 못한 항목은 최신으로 표시하지 않습니다.",
                "Results from a previous server are never reused. Unverified items are never marked up to date.",
            )
            .to_string(),
        ));
    } else if server_switched_unverified {
        banner = Some((
            AboutVersionTone::Warn,
            lang.text(
                "새 서버의 버전을 아직 확인하지 못했습니다",
                "Server version is not verified yet",
            )
            .to_string(),
            lang.text(
                "서버가 교체되어 이전 서버 결과는 비웠습니다. 새 서버 응답 전까지 최신으로 표시하지 않습니다.",
                "Previous server results were cleared after switching servers. Nothing is marked up to date until verified.",
            )
            .to_string(),
        ));
    } else if trimmed_server.is_empty() {
        banner = Some((
            AboutVersionTone::Warn,
            lang.text(
                "연결된 서버 버전을 확인하지 못했습니다",
                "Connected server version is unavailable",
            )
            .to_string(),
            lang.text(
                "서버가 버전 정보를 보내지 않았습니다. 최신으로 표시하지 않으며 명령줄 도구 상태는 따로 표시합니다.",
                "The server did not report a version. It is not marked up to date; CLI tool status is shown separately.",
            )
            .to_string(),
        ));
    } else if let Some(ord) = compare_release_versions(trimmed_server, &installed.version)
        && ord != Ordering::Equal
    {
        if ord == Ordering::Greater {
            app_badge = lang.text("업데이트 있음", "Update available").to_string();
            app_tone = AboutVersionTone::Warn;
            app_detail_final = lang
                .text(
                    "연결된 서버보다 이전 앱 빌드입니다.",
                    "Installed app build is older than the connected server.",
                )
                .to_string();
        } else {
            app_tone = AboutVersionTone::Info;
            app_detail_final = lang
                .text(
                    "설치된 Mac 앱과 연결된 서버 버전이 서로 다릅니다.",
                    "Installed Mac app and connected server versions differ.",
                )
                .to_string();
        }
        banner = Some((
            AboutVersionTone::Warn,
            lang.text(
                "앱과 서버 버전이 다릅니다",
                "App and server versions differ",
            )
            .to_string(),
            lang.text(
                "설치된 Mac 앱 빌드와 연결된 서버 버전을 따로 표시합니다. 확인하지 못한 도구는 최신으로 표시하지 않습니다.",
                "Installed Mac app build and connected server version are shown separately. Unverified tools are never marked up to date.",
            )
            .to_string(),
        ));
    }

    let app_row = AboutVersionRow {
        id: "mac-app".to_string(),
        label: lang.text("Mac 앱", "Mac app").to_string(),
        version: installed.display_label(),
        detail: app_detail_final,
        checked_at: lang.text("로컬 읽기", "Local read").to_string(),
        badge: app_badge,
        tone: app_tone,
    };

    let server_row = if !server_verified {
        AboutVersionRow {
            id: "server".to_string(),
            label: lang.text("연결 서버", "Connected server").to_string(),
            version: lang.text("확인 불가", "Unavailable").to_string(),
            detail: if !server_connected {
                lang.text(
                    "오프라인 상태입니다. 이전 서버 결과는 표시하지 않습니다.",
                    "Offline. Previous server results are not displayed.",
                )
                .to_string()
            } else if server_switched_unverified {
                lang.text(
                    "현재 연결된 서버의 버전 응답을 기다리고 있습니다.",
                    "Waiting for a verified version from the connected server.",
                )
                .to_string()
            } else {
                lang.text(
                    "연결된 서버가 버전 정보를 내려주지 않았습니다.",
                    "Connected server did not report a version.",
                )
                .to_string()
            },
            checked_at: lang.text("확인 실패", "Not verified").to_string(),
            badge: if !server_connected {
                lang.text("오프라인", "Offline").to_string()
            } else {
                lang.text("미확인", "Unverified").to_string()
            },
            tone: if !server_connected {
                AboutVersionTone::Bad
            } else {
                AboutVersionTone::Warn
            },
        }
    } else {
        AboutVersionRow {
            id: "server".to_string(),
            label: lang.text("연결 서버", "Connected server").to_string(),
            version: trimmed_server.to_string(),
            detail: lang
                .text(
                    "현재 연결된 서버 응답 기준입니다.",
                    "Reported by the currently connected server.",
                )
                .to_string(),
            checked_at: format_checked_label(
                server_checked_at,
                lang.text("확인 시각 없음", "No check timestamp"),
            ),
            badge: lang.text("연결됨", "Connected").to_string(),
            tone: AboutVersionTone::Ok,
        }
    };

    let mut cli_rows = Vec::new();
    if !can_show_cli {
        cli_rows.push(AboutVersionRow {
            id: "cli-offline".to_string(),
            label: lang.text("명령줄 도구", "CLI tools").to_string(),
            version: lang.text("확인 불가", "Unavailable").to_string(),
            detail: lang
                .text(
                    "서버 연결이 확인되기 전에는 명령줄 도구 상태를 단정하지 않습니다.",
                    "CLI tool versions are not assumed while offline or unverified.",
                )
                .to_string(),
            checked_at: lang
                .text("서버 연결 후 확인", "Check after reconnecting")
                .to_string(),
            badge: lang.text("확인 불가", "Unavailable").to_string(),
            tone: AboutVersionTone::Neutral,
        });
    } else {
        let summary_items = updates
            .map(|u| u.cli_update_summary.as_slice())
            .unwrap_or(&[]);
        let mut seen_ids = BTreeSet::new();

        if let Some(setup) = setup_status {
            for check in &setup.checks {
                let key = check.id.trim().to_ascii_lowercase();
                if key.is_empty() || !seen_ids.insert(key.clone()) {
                    continue;
                }
                let summary_match = summary_items
                    .iter()
                    .find(|item| item.provider.trim().to_ascii_lowercase() == key);
                cli_rows.push(build_cli_row_from_setup_check(
                    check,
                    summary_match,
                    setup.checked_at.as_deref(),
                    lang,
                ));
            }
        } else if let Some(err) = setup_status_error
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            cli_rows.push(AboutVersionRow {
                id: "cli-check-failed".to_string(),
                label: lang.text("명령줄 도구", "CLI tools").to_string(),
                version: lang.text("확인 불가", "Unavailable").to_string(),
                detail: err.to_string(),
                checked_at: lang.text("확인 실패", "Check failed").to_string(),
                badge: lang.text("확인 실패", "Check failed").to_string(),
                tone: AboutVersionTone::Bad,
            });
        }

        for item in summary_items {
            let key = item.provider.trim().to_ascii_lowercase();
            if key.is_empty() || !seen_ids.insert(key) {
                continue;
            }
            cli_rows.push(build_cli_row_from_summary(item, lang));
        }

        if cli_rows.is_empty() {
            cli_rows.push(AboutVersionRow {
                id: "cli-unloaded".to_string(),
                label: lang.text("명령줄 도구", "CLI tools").to_string(),
                version: lang.text("미확인", "Unverified").to_string(),
                detail: lang
                    .text(
                        "아직 서버에서 명령줄 도구 버전 정보를 받지 못했습니다. 최신으로 표시하지 않습니다.",
                        "No CLI version report received from the server yet. Not marked up to date.",
                    )
                    .to_string(),
                checked_at: lang.text("확인 기록 없음", "Not checked yet").to_string(),
                badge: lang.text("미확인", "Unverified").to_string(),
                tone: AboutVersionTone::Neutral,
            });
        }
    }

    AboutVersionSnapshot {
        banner,
        app_row,
        server_row,
        cli_rows,
    }
}

fn tone_to_status_pill(tone: AboutVersionTone) -> (&'static str, StatusTone) {
    match tone {
        AboutVersionTone::Ok => ("✓", StatusTone::Done),
        AboutVersionTone::Warn => ("!", StatusTone::Needs),
        AboutVersionTone::Bad => ("✕", StatusTone::Failed),
        AboutVersionTone::Info => ("●", StatusTone::Running),
        AboutVersionTone::Neutral => ("•", StatusTone::Idle),
    }
}

fn render_about_banner(
    palette: &'static ThemePalette,
    tone: AboutVersionTone,
    title: String,
    body: String,
) -> gpui::Div {
    let (fg, bg, border_color) = match tone {
        AboutVersionTone::Bad => danger_pill_colors(palette),
        AboutVersionTone::Warn => (
            rgb(palette.needs),
            palette.tint_bg(palette.needs),
            palette.tint_border(palette.needs),
        ),
        AboutVersionTone::Ok => (
            rgb(palette.done),
            palette.tint_bg(palette.done),
            palette.tint_border(palette.done),
        ),
        AboutVersionTone::Info | AboutVersionTone::Neutral => {
            (rgb(palette.fg), rgb(palette.s2), rgba(palette.line2))
        }
    };
    div()
        .w_full()
        .min_w(px(0.0))
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .rounded(px(radius::LG))
        .bg(bg)
        .border(px(border::HAIRLINE))
        .border_color(border_color)
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child(title),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(body),
        )
}

impl SettingsPane {
    pub(super) fn render_about_tab(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.about_state
            .ensure_notices_loaded(&self.app_update.installed);
        match self.about_state.subview {
            AboutSubview::Main => self.render_about_main(palette, cx),
            AboutSubview::Notices => {
                self.render_about_notices(palette, is_focused, caret_visible, cx)
            }
        }
    }

    fn render_about_main(
        &mut self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let is_remote = settings_privacy::is_remote_client_connection(self.client_slot.as_ref());
        let snapshot = build_about_version_snapshot(
            &self.app_update.installed,
            self.server_connected,
            self.server_switched_unverified,
            &self.server_version,
            self.server_version_checked_at.as_deref(),
            self.setup_status.as_ref(),
            self.setup_status_error.as_deref(),
            self.updates.as_ref(),
            lang,
        );

        let mut col = render_section_stack();

        if let Some((tone, title, body)) = snapshot.banner {
            col = col.child(render_about_banner(palette, tone, title, body));
        }
        if is_remote {
            col = col.child(render_about_banner(
                palette,
                AboutVersionTone::Info,
                lang.text("읽기 전용 원격 세션으로 보고 있습니다", "Viewing as a read-only remote session")
                    .to_string(),
                lang.text(
                    "버전·고지·진단 미리보기는 열 수 있습니다. 휴대폰 연결 발급·업데이트 변경·기기 승인은 잠겨 있습니다.",
                    "Versions, open-source notices, and diagnostics preview are readable. Phone pairing issuance, update mutations, and device approvals are locked.",
                )
                .to_string(),
            ));
        }

        let hero = div()
            .id("settings-about-hero")
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.surface_card))
            .border(px(border::HAIRLINE))
            .border_color(rgba(palette.border_subtle))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                render_wrap_row_tight_clamped()
                    .child(
                        div()
                            .text_size(px(type_scale::H2))
                            .line_height(px(type_scale::LH_H2))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("Nara"),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg2))
                            .child(lang_format!(
                                lang,
                                "앱 {}",
                                "App {}",
                                snapshot.app_row.version
                            )),
                    )
                    .child(status_pill(
                        palette,
                        "●",
                        lang.text("Mac 기준", "Mac desktop"),
                        StatusTone::Running,
                    ))
                    .when(is_remote, |row| {
                        row.child(status_pill(
                            palette,
                            "!",
                            lang.text("읽기 전용", "Read-only"),
                            StatusTone::Needs,
                        ))
                    }),
            )
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg2))
                    .child(lang.text(
                        "이 기기에 설치한 앱과 연결한 서버의 버전을 따로 확인할 수 있습니다.",
                        "View the installed app build and connected server version separately.",
                    )),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang_format!(
                        lang,
                        "연결 서버 {} · 설치·업데이트·기기 승인 자동 실행 없음",
                        "Connected server {} · No automatic install, update, or device approval",
                        snapshot.server_row.version
                    )),
            );
        col = col.child(hero);

        let mut versions_card = Self::render_section_card(
            palette,
            lang.text("앱 · 서버 · 명령줄 도구 버전", "App, server, and CLI versions"),
            Some(lang.text(
                "확인하지 못한 항목이나 오프라인 상태는 최신으로 표시하지 않습니다. 서버 교체 시 이전 결과는 비웁니다.",
                "Unverified or offline entries are never marked up to date. Switching servers clears prior results.",
            )),
        );
        for row in std::iter::once(snapshot.app_row)
            .chain(std::iter::once(snapshot.server_row))
            .chain(snapshot.cli_rows.into_iter())
        {
            let (glyph, pill_tone) = tone_to_status_pill(row.tone);
            let title = format!("{} {}", row.label, row.version);
            let help = lang_format!(
                lang,
                "{} · 확인: {}",
                "{} · Checked: {}",
                row.detail,
                row.checked_at
            );
            versions_card = versions_card.child(Self::render_setting_row(
                palette,
                title,
                Some(help),
                status_pill(palette, glyph, row.badge, pill_tone),
            ));
        }
        col = col.child(versions_card);

        let nav_card = Self::render_section_card(
            palette,
            lang.text("이동", "Navigation"),
            Some(lang.text(
                "권한에 맞는 기존 화면으로 이동합니다. 열기만으로 설치·업데이트·승인이 실행되지 않습니다.",
                "Opens existing screens matching your permissions without triggering installs, updates, or approvals.",
            )),
        )
        .child(Self::render_setting_row(
            palette,
            lang.text("업데이트", "Updates"),
            Some(
                lang.text(
                    "업데이트 확인 방식은 업데이트 화면 한 곳에서만 바꿀 수 있습니다.",
                    "Update check mode is managed exclusively on the Updates screen.",
                )
                .to_string(),
            ),
            Self::render_action_button(
                "settings-about-go-updates",
                lang.text("열기", "Open"),
                false,
                palette,
                |this, _, _| (this.about_callbacks.on_open_updates)(),
                cx,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("휴대폰 연결", "Phone pairing"),
            Some(if is_remote {
                lang.text(
                    "읽기 전용 세션이라 연결 상태와 목록만 확인할 수 있습니다.",
                    "Read-only session: view connection state and paired devices only.",
                )
                .to_string()
            } else {
                lang.text(
                    "기기 요청·범위·만료·취소를 확인합니다. 열기만으로 승인되지 않습니다.",
                    "Inspect device requests, scope, expiry, and cancellation. Opening does not approve any device.",
                )
                .to_string()
            }),
            Self::render_action_button(
                "settings-about-go-pairing",
                lang.text("열기", "Open"),
                false,
                palette,
                |this, _, _| (this.about_callbacks.on_open_mobile_pairing)(),
                cx,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("초기 설정", "Initial setup"),
            Some(
                lang.text(
                    "닫아도 기존 저장값과 정보 화면 초점을 유지합니다.",
                    "Closing restores saved settings and returns focus to About.",
                )
                .to_string(),
            ),
            Self::render_action_button(
                "settings-about-go-setup",
                lang.text("열기", "Open"),
                false,
                palette,
                |this, _, _| (this.about_callbacks.on_open_setup)(),
                cx,
            ),
        ));
        col = col.child(nav_card);

        let (notice_badge, notice_tone, notice_desc) = match &self.about_state.notices_state {
            BundledNoticesLoadState::Loaded {
                path_display,
                version_status,
                entries,
                ..
            } => match version_status {
                NoticesVersionStatus::Matched(ver) => (
                    lang_format!(lang, "수록 고지 {ver}", "Bundled {ver}"),
                    StatusTone::Done,
                    lang_format!(
                        lang,
                        "배포본 경로: {path_display} · 패키지 {}건",
                        "Bundled path: {path_display} · {} entries",
                        entries.len()
                    ),
                ),
                NoticesVersionStatus::UnstampedInBundle => (
                    lang.text("수록됨 · 버전 미표기", "Bundled · unstamped")
                        .to_string(),
                    StatusTone::Needs,
                    lang_format!(
                        lang,
                        "배포본 경로: {path_display} · 고지 파일 내 버전 표기 없음(일치 단정 안 함)",
                        "Bundled path: {path_display} · No version stamp inside file (match unverified)"
                    ),
                ),
            },
            BundledNoticesLoadState::Missing { expected_path } => (
                lang.text("파일 없음", "Missing").to_string(),
                StatusTone::Failed,
                lang_format!(
                    lang,
                    "Mac 앱 번들에서 {expected_path} 파일을 찾지 못했습니다.",
                    "{expected_path} was not found in the Mac app bundle."
                ),
            ),
            BundledNoticesLoadState::UnsupportedEnvironment { detail } => (
                lang.text("미지원 환경", "Unsupported").to_string(),
                StatusTone::Needs,
                if detail.is_empty() {
                    lang.text(
                        "로컬 개발 빌드에는 앱 번들 고지 파일이 포함되지 않습니다.",
                        "Local development builds do not include the .app bundle notice file.",
                    )
                    .to_string()
                } else {
                    detail.clone()
                },
            ),
            BundledNoticesLoadState::VersionMismatch {
                expected_version,
                found_version,
                ..
            } => (
                lang.text("버전 불일치", "Version mismatch").to_string(),
                StatusTone::Failed,
                lang_format!(
                    lang,
                    "고지 파일 버전({found_version})과 실행 중인 Mac 앱({expected_version})이 다릅니다.",
                    "Notice version ({found_version}) does not match running Mac app ({expected_version})."
                ),
            ),
        };

        let help_card = Self::render_section_card(
            palette,
            lang.text(
                "오픈소스 고지 · 개인정보 · 진단",
                "Open-source notices, privacy, and diagnostics",
            ),
            Some(lang.text(
                "읽기 전용 경로입니다. 고지를 열어도 진단 복사·외부 전송·통계 설정 변경은 일어나지 않습니다.",
                "Read-only links. Opening notices never copies diagnostics, transmits externally, or changes telemetry.",
            )),
        )
        .child(Self::render_setting_row(
            palette,
            lang.text(
                "오픈소스 고지 (THIRD_PARTY_NOTICES.txt)",
                "Open-source notices (THIRD_PARTY_NOTICES.txt)",
            ),
            Some(notice_desc),
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U))
                .child(status_pill(palette, "•", notice_badge, notice_tone))
                .child(Self::render_action_button(
                    "settings-about-open-notices",
                    lang.text("열기", "Open"),
                    false,
                    palette,
                    |this, _, cx| {
                        this.about_state.subview = AboutSubview::Notices;
                        this.privacy_state.diagnostics_copy_confirm = false;
                        cx.notify();
                    },
                    cx,
                )),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("개인정보와 기기 권한", "Privacy and device permissions"),
            Some(
                lang.text(
                    "사용 통계 전송 안 함 · 진단 미리보기(복사 전 확인·취소) · OS 권한 상태 확인",
                    "No usage telemetry · Diagnostics preview with copy confirmation · OS permission status",
                )
                .to_string(),
            ),
            Self::render_action_button(
                "settings-about-go-privacy",
                lang.text("열기", "Open"),
                false,
                palette,
                |this, _, _| (this.about_callbacks.on_open_privacy)(),
                cx,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("안전·진단", "Safety & diagnostics"),
            Some(
                lang.text(
                    "연결·실행 장애 기록 및 문제 해결 화면으로 이동합니다.",
                    "Open existing incidents and troubleshooting diagnostics.",
                )
                .to_string(),
            ),
            Self::render_action_button(
                "settings-about-go-safety",
                lang.text("열기", "Open"),
                false,
                palette,
                |this, _, _| (this.about_callbacks.on_open_safety)(),
                cx,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("개인정보 처리방침 주소", "Privacy policy URL"),
            Some(
                lang.text(
                    "미확인 사유: 저장소에 공개 정책 주소가 없습니다. 담당 범위: 저장소 문서·배포 설정 확인 필요.",
                    "Unverified: no public policy URL is configured in this repository. Owner scope: repository docs and release configuration.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "!",
                lang.text("미확인", "Unverified"),
                StatusTone::Needs,
            ),
        ));
        col = col.child(help_card);

        col
    }

    fn render_about_notices(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut col = render_section_stack();

        let subhead = render_wrap_row_between_clamped()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(Self::render_action_button(
                        "settings-about-notices-back",
                        lang.text("← 정보로 돌아가기", "← Back to About"),
                        false,
                        palette,
                        |this, _, cx| {
                            this.about_state.subview = AboutSubview::Main;
                            this.about_state.notices_raw_limit = MAX_RENDERED_RAW_LINES;
                            this.end_field_editing(cx);
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::TITLE))
                            .line_height(px(type_scale::LH_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang.text("오픈소스 고지", "Open-source notices")),
                    ),
            )
            .child(status_pill(
                palette,
                "•",
                lang.text("읽기 전용 · 오프라인", "Read-only · Offline"),
                StatusTone::Idle,
            ));
        col = col.child(subhead);

        match self.about_state.notices_state.clone() {
            BundledNoticesLoadState::Missing { expected_path } => {
                col = col.child(render_about_banner(
                    palette,
                    AboutVersionTone::Bad,
                    lang.text("고지 파일을 찾을 수 없습니다", "Notice file not found")
                        .to_string(),
                    lang_format!(
                        lang,
                        "이 배포본에 {expected_path} 파일이 빠져 있습니다. 이전 버전이나 외부 문서로 대신하지 않습니다.",
                        "{expected_path} is missing from this build. Older versions or external pages are never substituted."
                    ),
                ));
            }
            BundledNoticesLoadState::UnsupportedEnvironment { detail } => {
                col = col.child(render_about_banner(
                    palette,
                    AboutVersionTone::Warn,
                    lang.text(
                        "현재 환경에서는 수록 고지를 바로 열 수 없습니다",
                        "Bundled notices are unavailable in this environment",
                    )
                    .to_string(),
                    lang_format!(
                        lang,
                        "파일 누락이 아니라 개발 빌드 환경입니다. {detail}",
                        "This is a development environment rather than a missing bundle file. {detail}"
                    ),
                ));
            }
            BundledNoticesLoadState::VersionMismatch {
                path_display,
                expected_version,
                found_version,
            } => {
                col = col.child(render_about_banner(
                    palette,
                    AboutVersionTone::Bad,
                    lang.text(
                        "고지 파일의 버전이 현재 배포본과 다릅니다",
                        "Notice version does not match this build",
                    )
                    .to_string(),
                    lang_format!(
                        lang,
                        "경로: {path_display} · 실행 버전({expected_version})과 고지 표기({found_version})가 다릅니다. 이전 버전 고지를 현재 버전 고지처럼 표시하지 않습니다.",
                        "Path: {path_display} · Running version ({expected_version}) differs from notice header ({found_version})."
                    ),
                ));
            }
            BundledNoticesLoadState::Loaded {
                path_display,
                full_text,
                version_status,
                entries,
            } => {
                if let NoticesVersionStatus::UnstampedInBundle = version_status {
                    col = col.child(render_about_banner(
                        palette,
                        AboutVersionTone::Warn,
                        lang.text(
                            "현재 앱 번들의 고지 파일을 열었습니다 (버전 표기 없음)",
                            "Opened bundled notices (no version stamp inside file)",
                        )
                        .to_string(),
                        lang_format!(
                            lang,
                            "경로: {path_display} · add-macos-notices.sh 출력에 앱 버전 헤더가 없어 버전 일치 여부를 단정하지 않습니다.",
                            "Path: {path_display} · Generator output does not include an app version header, so version match is not asserted."
                        ),
                    ));
                }

                let query = self.about_state.notices_search_input.text().to_string();
                let has_query = !query.trim().is_empty();
                let filtered = filter_notice_entries(&entries, &query);
                let mode = self.about_state.notices_mode;

                let search_bar = render_wrap_row()
                    .child(div().flex_1().min_w(px(dim::legacy::D200)).child(
                        self.render_input_box(
                            SettingsInputSpec {
                                id: "settings-about-notices-search",
                                field: SettingsTextField::NoticesSearch,
                                placeholder: lang.text(
                                    "패키지명·버전·라이선스 찾기 (오프라인)",
                                    "Find package, version, or license (offline)",
                                ),
                                masked: false,
                            },
                            palette,
                            is_focused,
                            caret_visible,
                            cx,
                        ),
                    ))
                    .when(has_query, |row| {
                        row.child(Self::render_action_button(
                            "settings-about-notices-clear",
                            lang.text("지우기", "Clear"),
                            false,
                            palette,
                            |this, _, cx| {
                                this.about_state.notices_search_input = ComposerBuffer::new();
                                this.about_state.notices_raw_limit = MAX_RENDERED_RAW_LINES;
                                cx.notify();
                            },
                            cx,
                        ))
                    })
                    .child(Self::render_pill_button(
                        "settings-about-notices-mode-list",
                        lang.text("목록", "List"),
                        mode == AboutNoticesMode::List,
                        palette,
                        |this, _, cx| {
                            this.about_state.notices_mode = AboutNoticesMode::List;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(Self::render_pill_button(
                        "settings-about-notices-mode-raw",
                        lang.text("원문", "Raw text"),
                        mode == AboutNoticesMode::Raw,
                        palette,
                        |this, _, cx| {
                            this.about_state.notices_mode = AboutNoticesMode::Raw;
                            cx.notify();
                        },
                        cx,
                    ));

                let mut notices_card = Self::render_section_card(
                    palette,
                    lang.text("수록 고지 찾기", "Search bundled notices"),
                    Some(lang.text(
                        "고지를 열거나 검색해도 진단 복사·외부 전송·통계 설정 변경은 일어나지 않습니다.",
                        "Opening or searching notices never copies diagnostics, sends data externally, or changes telemetry.",
                    )),
                )
                .child(search_bar);

                match mode {
                    AboutNoticesMode::List => {
                        let summary = lang_format!(
                            lang,
                            "일치 항목 {} / {}건",
                            "Showing {} of {} entries",
                            filtered.len(),
                            entries.len()
                        );
                        notices_card = notices_card.child(
                            div()
                                .px(px(space::S2U))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(summary),
                        );
                        if filtered.is_empty() {
                            notices_card = notices_card.child(
                                well_surface(palette)
                                    .w_full()
                                    .p(px(space::S3U))
                                    .rounded(px(radius::MD))
                                    .border(px(border::HAIRLINE))
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::UI))
                                    .text_color(rgb(palette.fg3))
                                    .child(lang.text(
                                        "일치하는 패키지가 없습니다.",
                                        "No matching packages found.",
                                    )),
                            );
                        } else {
                            for entry in filtered.iter().take(MAX_RENDERED_NOTICE_ENTRIES) {
                                let title = match entry.version.as_deref() {
                                    Some(ver) => format!("{} @{ver}", entry.name),
                                    None => entry.name.clone(),
                                };
                                let sub = if entry.detail.is_empty() {
                                    entry.section.clone()
                                } else {
                                    format!("{} · {}", entry.section, entry.detail)
                                };
                                let badge = entry
                                    .license
                                    .as_deref()
                                    .unwrap_or(lang.text("고지 본문 참조", "See notice text"))
                                    .to_string();
                                notices_card = notices_card.child(Self::render_setting_row(
                                    palette,
                                    title,
                                    Some(sub),
                                    status_pill(palette, "•", badge, StatusTone::Idle),
                                ));
                            }
                            if filtered.len() > MAX_RENDERED_NOTICE_ENTRIES {
                                notices_card = notices_card.child(
                                    div()
                                        .px(px(space::S2U))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(lang_format!(
                                            lang,
                                            "처음 {}건만 표시했습니다. 검색어로 범위를 좁혀 보세요.",
                                            "Showing first {} entries. Narrow your search query.",
                                            MAX_RENDERED_NOTICE_ENTRIES
                                        )),
                                );
                            }
                        }
                    }
                    AboutNoticesMode::Raw => {
                        let raw_limit = self
                            .about_state
                            .notices_raw_limit
                            .max(MAX_RENDERED_RAW_LINES);
                        let (excerpt, shown_lines, matched_lines, total_lines) =
                            filter_notice_raw_window(&full_text, &query, raw_limit);
                        let summary = format_notice_raw_summary(
                            lang,
                            shown_lines,
                            matched_lines,
                            total_lines,
                        );
                        let truncated = shown_lines < matched_lines;
                        notices_card = notices_card
                            .child(
                                div()
                                    .px(px(space::S2U))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(summary),
                            )
                            .child(
                                well_surface(palette)
                                    .w_full()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .p(px(space::S3U))
                                    .rounded(px(radius::MD))
                                    .border(px(border::HAIRLINE))
                                    .border_color(rgba(palette.line))
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg2))
                                    .child(if excerpt.is_empty() {
                                        lang.text("일치하는 줄이 없습니다.", "No matching lines.")
                                            .to_string()
                                    } else {
                                        excerpt
                                    }),
                            );
                        if truncated {
                            notices_card = notices_card.child(
                                render_wrap_row()
                                    .child(Self::render_action_button(
                                        "settings-about-notices-raw-more",
                                        lang.text("더 보기", "Show more"),
                                        false,
                                        palette,
                                        |this, _, cx| {
                                            this.about_state.notices_raw_limit = this
                                                .about_state
                                                .notices_raw_limit
                                                .max(MAX_RENDERED_RAW_LINES)
                                                .saturating_add(MAX_RENDERED_RAW_LINES);
                                            cx.notify();
                                        },
                                        cx,
                                    ))
                                    .child(Self::render_action_button(
                                        "settings-about-notices-raw-all",
                                        lang.text("끝까지 보기", "Show all"),
                                        false,
                                        palette,
                                        move |this, _, cx| {
                                            this.about_state.notices_raw_limit =
                                                matched_lines.max(MAX_RENDERED_RAW_LINES);
                                            cx.notify();
                                        },
                                        cx,
                                    )),
                            );
                        }
                    }
                }

                col = col.child(self.probe_children("about_notices_raw_card", notices_card));
            }
        }

        let footer_links = render_wrap_row()
            .child(Self::render_action_button(
                "settings-about-notices-to-privacy",
                lang.text("개인정보와 기기 권한", "Privacy & permissions"),
                false,
                palette,
                |this, _, _| (this.about_callbacks.on_open_privacy)(),
                cx,
            ))
            .child(Self::render_action_button(
                "settings-about-notices-to-safety",
                lang.text("안전·진단", "Safety & diagnostics"),
                false,
                palette,
                |this, _, _| (this.about_callbacks.on_open_safety)(),
                cx,
            ));
        col = col.child(footer_links);

        col
    }
}

fn format_notice_raw_summary(
    lang: NaraDisplayLang,
    shown_lines: usize,
    matched_lines: usize,
    total_lines: usize,
) -> String {
    if shown_lines < matched_lines {
        lang_format!(
            lang,
            "원문 일치 줄 {matched_lines} / {total_lines}줄 중 {shown_lines}줄 표시 (잘림)",
            "Showing {shown_lines} of {matched_lines} matched lines ({total_lines} total, truncated)"
        )
    } else {
        lang_format!(
            lang,
            "원문 일치 줄 {matched_lines} / {total_lines}줄",
            "Matched {matched_lines} of {total_lines} lines"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn mac_bundle_build(ver: &str, build: &str) -> InstalledMacAppBuild {
        InstalledMacAppBuild {
            version: ver.to_string(),
            build_number: Some(build.to_string()),
            source: InstalledBuildSource::MacAppBundle,
        }
    }

    fn cargo_build(ver: &str) -> InstalledMacAppBuild {
        InstalledMacAppBuild {
            version: ver.to_string(),
            build_number: None,
            source: InstalledBuildSource::CargoPackage,
        }
    }

    fn temp_bundle_exe(label: &str) -> (PathBuf, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-about-notices-{label}-{}-{nanos}",
            std::process::id()
        ));
        let macos_dir = root.join("Nara.app/Contents/MacOS");
        let resources_dir = root.join("Nara.app/Contents/Resources");
        std::fs::create_dir_all(&macos_dir).expect("mkdir macos");
        std::fs::create_dir_all(&resources_dir).expect("mkdir resources");
        let exe = macos_dir.join("desk-gpui");
        std::fs::write(&exe, b"bin").expect("write exe");
        (root, exe)
    }

    #[test]
    fn about_versions_distinguish_app_server_cli_split_offline_and_server_switch() {
        let installed = mac_bundle_build("0.7.14", "6");
        let setup = SetupStatusResponse {
            checked_at: Some("2026-12-31T04:40:00Z".to_string()),
            checks: vec![
                SetupCheck {
                    id: "claude".to_string(),
                    label: "Claude CLI".to_string(),
                    state: SetupCheckState::Error,
                    installed: true,
                    version: None,
                    executable_path: None,
                    logged_in: None,
                    auth_method: None,
                    account: None,
                    login_expires_at: None,
                    message: "version check timed out".to_string(),
                    detail: None,
                    broken: Vec::new(),
                    fix: None,
                    login_deferred_to_session: false,
                    duration_ms: 0,
                },
                SetupCheck {
                    id: "codex".to_string(),
                    label: "Codex CLI".to_string(),
                    state: SetupCheckState::Missing,
                    installed: false,
                    version: None,
                    executable_path: None,
                    logged_in: None,
                    auth_method: None,
                    account: None,
                    login_expires_at: None,
                    message: String::new(),
                    detail: None,
                    broken: Vec::new(),
                    fix: None,
                    login_deferred_to_session: false,
                    duration_ms: 0,
                },
                SetupCheck {
                    id: "git".to_string(),
                    label: "Git".to_string(),
                    state: SetupCheckState::Ok,
                    installed: true,
                    version: Some("2.47.0".to_string()),
                    executable_path: None,
                    logged_in: None,
                    auth_method: None,
                    account: None,
                    login_expires_at: None,
                    message: String::new(),
                    detail: None,
                    broken: Vec::new(),
                    fix: None,
                    login_deferred_to_session: false,
                    duration_ms: 0,
                },
            ],
            ..Default::default()
        };

        let split = build_about_version_snapshot(
            &installed,
            true,
            false,
            "0.7.15",
            Some("2026-12-31T04:42:00Z"),
            Some(&setup),
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert_eq!(split.app_row.version, "0.7.14 (6)");
        assert_eq!(split.app_row.tone, AboutVersionTone::Warn);
        assert_eq!(split.server_row.version, "0.7.15");
        assert_eq!(split.server_row.tone, AboutVersionTone::Ok);
        assert!(split.banner.is_some());
        let claude = split.cli_rows.iter().find(|r| r.id == "claude").unwrap();
        assert_eq!(claude.tone, AboutVersionTone::Bad);
        assert!(!claude.badge.contains("최신"));
        let codex = split.cli_rows.iter().find(|r| r.id == "codex").unwrap();
        assert_eq!(codex.version, "미설치");
        assert_eq!(codex.tone, AboutVersionTone::Neutral);
        let git = split.cli_rows.iter().find(|r| r.id == "git").unwrap();
        assert_eq!(git.version, "2.47.0");

        let feed = UpdateStatusResponse {
            checked_at: Some("2026-01-01T00:00:00Z".to_string()),
            ..Default::default()
        };
        let no_feed_ts = build_about_version_snapshot(
            &installed,
            true,
            false,
            "0.7.15",
            None,
            Some(&setup),
            None,
            Some(&feed),
            NaraDisplayLang::Ko,
        );
        assert_eq!(no_feed_ts.server_row.checked_at, "확인 시각 없음");

        let older_server = build_about_version_snapshot(
            &installed,
            true,
            false,
            "",
            None,
            Some(&setup),
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert_eq!(older_server.server_row.version, "확인 불가");
        assert_eq!(older_server.server_row.badge, "미확인");
        assert_ne!(older_server.server_row.badge, "오프라인");
        assert!(older_server.cli_rows.iter().any(|r| r.id == "git"));

        let setup_failed = build_about_version_snapshot(
            &installed,
            true,
            false,
            "0.7.15",
            Some("2026-12-31T04:42:00Z"),
            None,
            Some("status endpoint failed"),
            None,
            NaraDisplayLang::Ko,
        );
        let cli_err = setup_failed
            .cli_rows
            .iter()
            .find(|r| r.id == "cli-check-failed")
            .unwrap();
        assert_eq!(cli_err.tone, AboutVersionTone::Bad);
        assert_eq!(cli_err.badge, "확인 실패");
        assert_eq!(cli_err.detail, "status endpoint failed");

        let offline = build_about_version_snapshot(
            &installed,
            false,
            false,
            "0.7.14",
            Some("2026-12-31T04:40:00Z"),
            Some(&setup),
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert_eq!(offline.app_row.version, "0.7.14 (6)");
        assert_eq!(offline.server_row.version, "확인 불가");
        assert_eq!(offline.server_row.badge, "오프라인");
        assert!(!offline.server_row.badge.contains("최신"));
        assert_eq!(offline.cli_rows.len(), 1);
        assert_eq!(offline.cli_rows[0].version, "확인 불가");

        let switched = build_about_version_snapshot(
            &installed,
            true,
            true,
            "0.7.14",
            Some("2026-12-31T04:40:00Z"),
            Some(&setup),
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert_eq!(switched.server_row.version, "확인 불가");
        assert_eq!(switched.server_row.badge, "미확인");
        assert_eq!(switched.cli_rows.len(), 1);
        assert_eq!(switched.cli_rows[0].version, "확인 불가");
    }

    #[test]
    fn bundled_notices_distinguish_loaded_unstamped_missing_unsupported_and_mismatch() {
        let dev = cargo_build("0.7.14");
        assert!(matches!(
            load_bundled_notices_from_exe(None, &dev),
            BundledNoticesLoadState::UnsupportedEnvironment { .. }
        ));

        let installed = mac_bundle_build("0.7.14", "6");

        let (root_missing, exe_missing) = temp_bundle_exe("missing");
        assert!(matches!(
            load_bundled_notices_from_exe(Some(&exe_missing), &installed),
            BundledNoticesLoadState::Missing { .. }
        ));
        let _ = std::fs::remove_dir_all(&root_missing);

        let (root_unstamped, exe_unstamped) = temp_bundle_exe("unstamped");
        let notices_file =
            root_unstamped.join("Nara.app/Contents/Resources/THIRD_PARTY_NOTICES.txt");
        let sample = concat!(
            "Nara Third-Party Notices\n",
            "==================================\n\n",
            "JavaScript / Node Packages (2)\n",
            "------------------------------\n",
            "- react@19.3.1 (MIT) - https://react.dev\n",
            "- @tanstack/react-router@1.170.46 (MIT)\n\n",
            "Rust Crates (Mac app and bundled tools) (1)\n",
            "-------------------------------------------\n",
            "- serde@1.0.229 (MIT OR Apache-2.0) - https://serde.rs\n\n",
            "License Texts (1)\n",
            "-----------------\n",
            "- crate:serde@1.0.229 (LICENSE-MIT)\n",
            "- Permission is hereby granted, free of charge\n",
        );
        std::fs::write(&notices_file, sample).expect("write unstamped");
        let loaded = load_bundled_notices_from_exe(Some(&exe_unstamped), &installed);
        match loaded {
            BundledNoticesLoadState::Loaded {
                version_status,
                entries,
                full_text,
                ..
            } => {
                assert_eq!(version_status, NoticesVersionStatus::UnstampedInBundle);
                assert_eq!(entries.len(), 3);
                let found_serde = filter_notice_entries(&entries, "1.0.229");
                assert_eq!(found_serde.len(), 1);
                assert_eq!(found_serde[0].name, "serde");
                let found_combined = filter_notice_entries(&entries, "serde@1.0.229");
                assert_eq!(found_combined.len(), 1);
                assert_eq!(found_combined[0].name, "serde");
                let found_spaced = filter_notice_entries(&entries, "serde @1.0.229");
                assert_eq!(found_spaced.len(), 1);
                assert_eq!(found_spaced[0].name, "serde");
                let found_scoped = filter_notice_entries(&entries, "react-router");
                assert_eq!(found_scoped.len(), 1);
                assert_eq!(found_scoped[0].name, "@tanstack/react-router");
                assert_eq!(found_scoped[0].version.as_deref(), Some("1.170.46"));
                let (raw_hit, count, _) = filter_notice_raw_excerpt(&full_text, "serde", 50);
                assert_eq!(count, 2);
                assert!(raw_hit.contains("serde@1.0.229"));
                let (_part, shown_part, matched_all, total_all) =
                    filter_notice_raw_window(&full_text, "", 3);
                assert_eq!(shown_part, 3);
                assert!(matched_all > shown_part);
                assert_eq!(matched_all, total_all);
                let (_full, shown_full, matched_full, _) =
                    filter_notice_raw_window(&full_text, "", total_all);
                assert_eq!(shown_full, matched_full);
                assert_eq!(
                    format_notice_raw_summary(NaraDisplayLang::Ko, 200, 350, 1000),
                    "원문 일치 줄 350 / 1000줄 중 200줄 표시 (잘림)"
                );
                assert_eq!(
                    format_notice_raw_summary(NaraDisplayLang::En, 200, 350, 1000),
                    "Showing 200 of 350 matched lines (1000 total, truncated)"
                );
                assert_eq!(
                    format_notice_raw_summary(NaraDisplayLang::Ko, 10, 10, 100),
                    "원문 일치 줄 10 / 100줄"
                );
            }
            other => panic!("expected Loaded, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&root_unstamped);

        let (root_mismatch, exe_mismatch) = temp_bundle_exe("mismatch");
        let mismatch_file =
            root_mismatch.join("Nara.app/Contents/Resources/THIRD_PARTY_NOTICES.txt");
        std::fs::write(
            &mismatch_file,
            "Nara Third-Party Notices\nDistribution version: 0.7.12\n- serde@1.0.229 (MIT)\n",
        )
        .expect("write mismatch");
        assert!(matches!(
            load_bundled_notices_from_exe(Some(&exe_mismatch), &installed),
            BundledNoticesLoadState::VersionMismatch {
                ref expected_version,
                ref found_version,
                ..
            } if expected_version == "0.7.14 (6)" && found_version == "0.7.12"
        ));
        let _ = std::fs::remove_dir_all(&root_mismatch);

        let (root_matched, exe_matched) = temp_bundle_exe("matched");
        let matched_file = root_matched.join("Nara.app/Contents/Resources/THIRD_PARTY_NOTICES.txt");
        std::fs::write(
            &matched_file,
            "Nara Third-Party Notices\nDistribution version: 0.7.14\n- serde@1.0.229 (MIT)\n",
        )
        .expect("write matched");
        assert!(matches!(
            load_bundled_notices_from_exe(Some(&exe_matched), &installed),
            BundledNoticesLoadState::Loaded {
                version_status: NoticesVersionStatus::Matched(ref v),
                ..
            } if v == "0.7.14"
        ));
        let _ = std::fs::remove_dir_all(&root_matched);

        let (root_matched_build, exe_matched_build) = temp_bundle_exe("matched-build");
        let matched_build_file =
            root_matched_build.join("Nara.app/Contents/Resources/THIRD_PARTY_NOTICES.txt");
        std::fs::write(
            &matched_build_file,
            "Nara Third-Party Notices\n==================================\nDistribution version: 0.7.14 (6)\n- serde@1.0.229 (MIT)\n",
        )
        .expect("write matched build");
        assert!(matches!(
            load_bundled_notices_from_exe(Some(&exe_matched_build), &installed),
            BundledNoticesLoadState::Loaded {
                version_status: NoticesVersionStatus::Matched(ref v),
                ..
            } if v == "0.7.14 (6)"
        ));
        let installed_no_build = InstalledMacAppBuild {
            version: "0.7.14".to_string(),
            build_number: None,
            source: InstalledBuildSource::MacAppBundle,
        };
        assert!(matches!(
            load_bundled_notices_from_exe(Some(&exe_matched_build), &installed_no_build),
            BundledNoticesLoadState::VersionMismatch {
                ref expected_version,
                ref found_version,
                ..
            } if expected_version == "0.7.14" && found_version == "0.7.14 (6)"
        ));
        let _ = std::fs::remove_dir_all(&root_matched_build);

        let (root_build_mismatch, exe_build_mismatch) = temp_bundle_exe("build-mismatch");
        let build_mismatch_file =
            root_build_mismatch.join("Nara.app/Contents/Resources/THIRD_PARTY_NOTICES.txt");
        std::fs::write(
            &build_mismatch_file,
            "Nara Third-Party Notices\n==================================\nDistribution version: 0.7.14 (5)\n- serde@1.0.229 (MIT)\n",
        )
        .expect("write build mismatch");
        assert!(matches!(
            load_bundled_notices_from_exe(Some(&exe_build_mismatch), &installed),
            BundledNoticesLoadState::VersionMismatch {
                ref expected_version,
                ref found_version,
                ..
            } if expected_version == "0.7.14 (6)" && found_version == "0.7.14 (5)"
        ));
        let _ = std::fs::remove_dir_all(&root_build_mismatch);

        let (root_trailing, exe_trailing) = temp_bundle_exe("trailing");
        let trailing_file =
            root_trailing.join("Nara.app/Contents/Resources/THIRD_PARTY_NOTICES.txt");
        std::fs::write(
            &trailing_file,
            "Nara Third-Party Notices\n==================================\nDistribution version: 0.7.14 stale\n- serde@1.0.229 (MIT)\n",
        )
        .expect("write trailing");
        assert!(matches!(
            load_bundled_notices_from_exe(Some(&exe_trailing), &installed),
            BundledNoticesLoadState::VersionMismatch {
                ref expected_version,
                ref found_version,
                ..
            } if expected_version == "0.7.14 (6)" && found_version == "0.7.14 stale"
        ));
        let _ = std::fs::remove_dir_all(&root_trailing);
    }
}
