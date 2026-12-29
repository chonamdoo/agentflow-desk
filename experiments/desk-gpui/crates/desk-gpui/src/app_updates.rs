use desk_ui_kit::lang_format;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use desk_protocol::{UpdateNotesResponse, UpdateStatusResponse};
use gpui::{
    AnyElement, Bounds, ClickEvent, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window, div, prelude::FluentBuilder, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemePalette, border, primary_action_style, radius, space, transparent, type_scale,
};
use crate::ui_components::nara::NaraDisplayLang;

pub type AppUpdateLayoutProbe = Arc<Mutex<BTreeMap<&'static str, Bounds<Pixels>>>>;

const MAX_INFO_PLIST_BYTES: u64 = 65_536;
const OFFICIAL_RELEASES_PREFIX: &str = "https://github.com/chonamdoo/agentflow-desk/releases";
const DESKTOP_UPDATE_SOURCE: &str = "desktop";

pub const MAC_INSTALL_STEPS: [[&str; 2]; 3] = [
    [
        "공식 배포 페이지에서 이 Mac에 맞는 설치 파일을 받으세요.",
        "Download the installer for this Mac from the official release page.",
    ],
    [
        "작업이 끝나면 앱을 종료하고 새 버전을 설치하세요.",
        "When your work is done, quit the app and install the new version.",
    ],
    [
        "앱을 다시 열고 설정에서 버전을 확인하세요.",
        "Open the app again and check the version in Settings.",
    ],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledBuildSource {
    MacAppBundle,
    CargoPackage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledMacAppBuild {
    pub version: String,
    pub build_number: Option<String>,
    pub source: InstalledBuildSource,
}

impl InstalledMacAppBuild {
    pub fn display_label(&self) -> String {
        match self.build_number.as_deref() {
            Some(build) if !build.is_empty() && build != self.version => {
                format!("{} ({build})", self.version)
            }
            _ => self.version.clone(),
        }
    }

    pub fn source_badge(&self, lang: NaraDisplayLang) -> &'static str {
        match self.source {
            InstalledBuildSource::MacAppBundle => lang.text("설치된 Mac 앱", "Installed Mac app"),
            InstalledBuildSource::CargoPackage => lang.text("로컬 빌드", "Local build"),
        }
    }
}

pub fn detect_installed_mac_app_build() -> InstalledMacAppBuild {
    if let Ok(exe) = std::env::current_exe()
        && let Some(bundle_build) = detect_mac_bundle_build_from_exe(&exe)
    {
        return bundle_build;
    }
    InstalledMacAppBuild {
        version: env!("CARGO_PKG_VERSION").to_string(),
        build_number: None,
        source: InstalledBuildSource::CargoPackage,
    }
}

pub fn detect_mac_bundle_build_from_exe(exe_path: &Path) -> Option<InstalledMacAppBuild> {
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
    let plist_path: PathBuf = contents_dir.join("Info.plist");
    parse_info_plist_file(&plist_path)
}

pub fn parse_info_plist_file(plist_path: &Path) -> Option<InstalledMacAppBuild> {
    let meta = std::fs::symlink_metadata(plist_path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_INFO_PLIST_BYTES {
        return None;
    }
    let xml = std::fs::read_to_string(plist_path).ok()?;
    parse_info_plist_xml(&xml)
}

pub fn parse_info_plist_xml(xml: &str) -> Option<InstalledMacAppBuild> {
    let short_ver = extract_plist_string_value(xml, "CFBundleShortVersionString")?;
    let build_number = extract_plist_string_value(xml, "CFBundleVersion");
    Some(InstalledMacAppBuild {
        version: short_ver,
        build_number,
        source: InstalledBuildSource::MacAppBundle,
    })
}

fn extract_plist_string_value(xml: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let idx = xml.find(&needle)?;
    let rest = &xml[idx + needle.len()..];
    let after_open = rest.trim_start().strip_prefix("<string>")?;
    let close = after_open.find("</string>")?;
    let value = after_open[..close].trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PrereleaseIdent {
    Numeric(u64),
    AlphaNum(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<Vec<PrereleaseIdent>>,
}

fn parse_prerelease_idents(pre: &str) -> Option<Vec<PrereleaseIdent>> {
    if pre.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for seg in pre.split('.') {
        if seg.is_empty() {
            return None;
        }
        if seg.bytes().all(|b| b.is_ascii_digit()) {
            let num = seg.parse::<u64>().ok()?;
            out.push(PrereleaseIdent::Numeric(num));
        } else {
            out.push(PrereleaseIdent::AlphaNum(seg.to_string()));
        }
    }
    Some(out)
}

fn parse_semver(raw: &str) -> Option<ParsedSemver> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        return None;
    }
    let without_build = stripped.split('+').next().unwrap_or(stripped);
    let (core, prerelease) = match without_build.split_once('-') {
        Some((c, pre)) => (c, Some(parse_prerelease_idents(pre)?)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn compare_prerelease_lists(a: &[PrereleaseIdent], b: &[PrereleaseIdent]) -> Ordering {
    for (ia, ib) in a.iter().zip(b.iter()) {
        let ord = match (ia, ib) {
            (PrereleaseIdent::Numeric(na), PrereleaseIdent::Numeric(nb)) => na.cmp(nb),
            (PrereleaseIdent::Numeric(_), PrereleaseIdent::AlphaNum(_)) => Ordering::Less,
            (PrereleaseIdent::AlphaNum(_), PrereleaseIdent::Numeric(_)) => Ordering::Greater,
            (PrereleaseIdent::AlphaNum(sa), PrereleaseIdent::AlphaNum(sb)) => sa.cmp(sb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

pub fn compare_release_versions(candidate: &str, installed: &str) -> Option<Ordering> {
    let a = parse_semver(candidate)?;
    let b = parse_semver(installed)?;
    let core_ord = (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch));
    if core_ord != Ordering::Equal {
        return Some(core_ord);
    }
    match (a.prerelease.as_deref(), b.prerelease.as_deref()) {
        (None, None) => Some(Ordering::Equal),
        (Some(_), None) => Some(Ordering::Less),
        (None, Some(_)) => Some(Ordering::Greater),
        (Some(pa), Some(pb)) => Some(compare_prerelease_lists(pa, pb)),
    }
}

pub fn is_official_release_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.chars().any(char::is_control)
        || trimmed.contains('@')
        || trimmed.contains("..")
        || trimmed.contains('\\')
    {
        return false;
    }
    trimmed == OFFICIAL_RELEASES_PREFIX
        || trimmed
            .strip_prefix(OFFICIAL_RELEASES_PREFIX)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub fn unconfigured_update_feed_notice(lang: NaraDisplayLang) -> &'static str {
    lang.text(
        "이 서버는 업데이트를 확인하지 않아요",
        "This server doesn't check for updates",
    )
}

pub fn is_unconfigured_update_feed(status: &UpdateStatusResponse) -> bool {
    match status.check_configured {
        Some(false) => true,
        Some(true) => false,
        None => status
            .error
            .as_deref()
            .is_some_and(is_unconfigured_update_feed_error_message),
    }
}

fn is_unconfigured_update_feed_error_message(message: &str) -> bool {
    let trimmed = message.trim();
    trimmed.contains("원격 업데이트 피드") && trimmed.contains("설정되지 않았")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacAppUpdatePhase {
    Available {
        latest: String,
        checked_at: Option<String>,
    },
    Current {
        checked_at: Option<String>,
    },
    Checking,
    Unconfigured,
    Error {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacAppUpdateState {
    pub installed: InstalledMacAppBuild,
    pub connection_generation: u64,
    pub checking: bool,
    pub request_seq: u64,
    pub active_request_seq: Option<u64>,
    pub last_applied_seq: u64,
    pub last_success: Option<UpdateStatusResponse>,
    pub current_error: Option<String>,
    pub feed_unconfigured: bool,
    pub notes_expanded: bool,
    pub guide_open: bool,
    pub deferred_notice_version: Option<String>,
}

impl MacAppUpdateState {
    pub fn new(installed: InstalledMacAppBuild) -> Self {
        Self {
            installed,
            connection_generation: 0,
            checking: false,
            request_seq: 0,
            active_request_seq: None,
            last_applied_seq: 0,
            last_success: None,
            current_error: None,
            feed_unconfigured: false,
            notes_expanded: false,
            guide_open: false,
            deferred_notice_version: None,
        }
    }

    pub fn detect_on_launch() -> Self {
        Self::new(detect_installed_mac_app_build())
    }

    pub fn reverify_installed_build(&mut self, fresh: InstalledMacAppBuild) {
        let changed = self.installed != fresh;
        self.installed = fresh;
        if changed {
            self.deferred_notice_version = None;
            self.guide_open = false;
        }
    }

    pub fn reset_for_connection(&mut self, generation: u64) {
        self.connection_generation = generation;
        self.checking = false;
        self.active_request_seq = None;
        self.request_seq = 0;
        self.last_applied_seq = 0;
        self.last_success = None;
        self.current_error = None;
        self.feed_unconfigured = false;
        self.guide_open = false;
    }

    pub fn begin_check(&mut self, generation: u64) -> Option<u64> {
        if self.checking {
            return None;
        }
        self.connection_generation = generation;
        self.request_seq = self.request_seq.saturating_add(1);
        let seq = self.request_seq;
        self.active_request_seq = Some(seq);
        self.checking = true;
        Some(seq)
    }

    pub fn apply_status_response(
        &mut self,
        generation: u64,
        seq: Option<u64>,
        result: Result<UpdateStatusResponse, String>,
    ) -> bool {
        if generation != self.connection_generation {
            return false;
        }
        match seq {
            Some(resp_seq) => {
                if resp_seq == 0 || resp_seq < self.request_seq || resp_seq <= self.last_applied_seq
                {
                    return false;
                }
                if let Some(active_seq) = self.active_request_seq
                    && resp_seq < active_seq
                {
                    return false;
                }
                self.last_applied_seq = resp_seq;
            }
            None => {
                if self.checking || self.active_request_seq.is_some() || self.request_seq > 0 {
                    return false;
                }
            }
        }
        self.checking = false;
        self.active_request_seq = None;

        match result {
            Ok(status) => {
                if is_unconfigured_update_feed(&status) {
                    self.current_error = None;
                    self.feed_unconfigured = true;
                    return true;
                }
                if status.enabled == Some(false) {
                    self.feed_unconfigured = false;
                    self.current_error = Some(
                        "업데이트 확인이 꺼져 있어 최신 여부를 판정하지 않았습니다.".to_string(),
                    );
                    return true;
                }
                if let Some(err) = status
                    .error
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.feed_unconfigured = false;
                    self.current_error = Some(err.to_string());
                    return true;
                }
                if status.source.as_deref() != Some(DESKTOP_UPDATE_SOURCE) {
                    self.feed_unconfigured = false;
                    self.current_error = Some(
                        "공식 Mac 앱 배포 피드가 연결되지 않아 서버 정보로 설치 버전을 판정하지 않습니다."
                            .to_string(),
                    );
                    return true;
                }
                let Some(latest) = status
                    .latest
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    self.feed_unconfigured = false;
                    self.current_error =
                        Some("공식 Mac 앱 최신 버전 정보가 비어 있습니다.".to_string());
                    return true;
                };
                if compare_release_versions(latest, &self.installed.version).is_none() {
                    self.feed_unconfigured = false;
                    self.current_error = Some(format!(
                        "배포 버전 형식({latest}) 또는 설치된 빌드({})를 비교할 수 없습니다.",
                        self.installed.version
                    ));
                    return true;
                }
                self.feed_unconfigured = false;
                self.current_error = None;
                self.last_success = Some(status);
                true
            }
            Err(err) => {
                let msg = err.trim();
                self.feed_unconfigured = false;
                self.current_error = Some(if msg.is_empty() {
                    "업데이트 확인 요청에 실패했습니다.".to_string()
                } else {
                    msg.to_string()
                });
                true
            }
        }
    }

    pub fn phase(&self) -> MacAppUpdatePhase {
        if self.checking {
            return MacAppUpdatePhase::Checking;
        }
        if self.feed_unconfigured {
            return MacAppUpdatePhase::Unconfigured;
        }
        if let Some(reason) = self.current_error.as_deref() {
            return MacAppUpdatePhase::Error {
                reason: reason.to_string(),
            };
        }
        if let Some(status) = self.last_success.as_ref()
            && status.source.as_deref() == Some(DESKTOP_UPDATE_SOURCE)
            && let Some(latest) = status
                .latest
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && let Some(ord) = compare_release_versions(latest, &self.installed.version)
        {
            let checked_at = status
                .checked_at
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            return match ord {
                Ordering::Greater => MacAppUpdatePhase::Available {
                    latest: latest.to_string(),
                    checked_at,
                },
                Ordering::Equal | Ordering::Less => MacAppUpdatePhase::Current { checked_at },
            };
        }
        MacAppUpdatePhase::Error {
            reason: "아직 공식 Mac 앱 배포 정보를 확인하지 못했습니다.".to_string(),
        }
    }

    pub fn available_version(&self) -> Option<String> {
        match self.phase() {
            MacAppUpdatePhase::Available { latest, .. } => Some(latest),
            _ => None,
        }
    }

    pub fn is_current_available_deferred(&self) -> bool {
        self.available_version()
            .as_deref()
            .is_some_and(|ver| self.deferred_notice_version.as_deref() == Some(ver))
    }

    pub fn toggle_defer_notice(&mut self) -> bool {
        let Some(latest) = self.available_version() else {
            return false;
        };
        if self.deferred_notice_version.as_deref() == Some(latest.as_str()) {
            self.deferred_notice_version = None;
            false
        } else {
            self.deferred_notice_version = Some(latest);
            true
        }
    }

    pub fn sidebar_notice_version(&self, notice_enabled: bool) -> Option<String> {
        if !notice_enabled {
            return None;
        }
        let latest = self.available_version()?;
        if self.deferred_notice_version.as_deref() == Some(latest.as_str()) {
            return None;
        }
        Some(latest)
    }

    pub fn open_install_guide(&mut self) -> bool {
        if self.available_version().is_some() {
            self.guide_open = true;
            true
        } else {
            false
        }
    }

    pub fn close_install_guide(&mut self) {
        self.guide_open = false;
    }

    pub fn toggle_notes_expanded(&mut self) -> bool {
        self.notes_expanded = !self.notes_expanded;
        self.notes_expanded
    }
}

pub fn extract_release_note_items(
    notes: Option<&UpdateNotesResponse>,
    target_version: &str,
) -> Vec<String> {
    let Some(notes) = notes else {
        return Vec::new();
    };
    if let Some(note_ver) = notes
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let same = note_ver.trim_start_matches(['v', 'V'])
            == target_version.trim().trim_start_matches(['v', 'V']);
        if !same {
            return Vec::new();
        }
    }
    let mut items = Vec::new();
    if let Some(body) = notes.body.as_deref() {
        for raw_line in body.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cleaned = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .or_else(|| line.strip_prefix("• "))
                .unwrap_or(line)
                .trim();
            if !cleaned.is_empty() {
                items.push(cleaned.to_string());
            }
        }
    }
    if items.is_empty() {
        for entry in &notes.notes {
            if let Some(s) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                items.push(s.to_string());
            } else if let Some(title) = entry
                .get("title")
                .or_else(|| entry.get("summary"))
                .or_else(|| entry.get("text"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                items.push(title.to_string());
            }
        }
    }
    items
}

fn versions_match_normalized(a: &str, b: &str) -> bool {
    a.trim().trim_start_matches(['v', 'V']) == b.trim().trim_start_matches(['v', 'V'])
}

pub fn validated_official_release_url(
    notes: Option<&UpdateNotesResponse>,
    target_version: &str,
) -> Option<String> {
    let notes = notes?;
    if let Some(note_ver) = notes
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !versions_match_normalized(note_ver, target_version)
    {
        return None;
    }
    let url = notes.url.as_deref()?.trim();
    if is_official_release_url(url) {
        Some(url.to_string())
    } else {
        None
    }
}

fn release_control(el: Div, id: &'static str, palette: &ThemePalette) -> Stateful<Div> {
    el.id(id)
        .tab_index(0)
        .focus(|s| s.border_color(rgb(palette.ring)))
}

fn release_button_control(id: &'static str, palette: &ThemePalette) -> Stateful<Div> {
    release_control(div(), id, palette)
        .border(px(border::HAIRLINE))
        .border_color(transparent())
}

fn button_min_height() -> f32 {
    space::S8U - space::S1U
}

fn mark_size() -> f32 {
    space::S8U - space::S0_5U
}

fn modal_width() -> f32 {
    space::S9U
        + space::S9U
        + space::S9U
        + space::S9U
        + space::S9U
        + space::S9U
        + space::S9U
        + space::S9U
        + space::S3_5U
}

fn render_release_button(
    id: &'static str,
    label: impl Into<SharedString>,
    primary: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let (bg, fg) = if primary {
        primary_action_style(palette, true)
    } else {
        (rgb(palette.surface_elevated), rgb(palette.text_primary))
    };
    release_button_control(id, palette)
        .min_h(px(button_min_height()))
        .px(px(space::S4U - border::HAIRLINE))
        .rounded(px(radius::LG))
        .bg(bg)
        .hover(|s| {
            if primary {
                s.border_color(rgb(palette.ring))
            } else {
                s.bg(rgb(palette.surface_popover))
            }
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::S2_5U))
        .text_size(px(type_scale::BODY))
        .line_height(px(type_scale::LH_BODY))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(on_click)
        .child(label.into())
}

pub fn render_update_notice_dot(id: &'static str, palette: &'static ThemePalette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(space::S1_5U))
        .flex_shrink_0()
        .rounded(px(radius::PILL))
        .bg(rgb(palette.amb))
}

pub fn confirmed_cli_update_version(
    summary_items: &[desk_protocol::ProviderCliUpdateSummaryItem],
    deferred_by_provider: &BTreeMap<String, String>,
) -> Option<String> {
    for item in summary_items {
        if item.display_state
            != desk_protocol::ProviderCliUpdateSummaryDisplayState::UpdateAvailable
        {
            continue;
        }
        let provider_key = item.provider.trim().to_ascii_lowercase();
        if let Some(latest) = item.latest_version.as_deref().map(str::trim)
            && !latest.is_empty()
        {
            if deferred_by_provider.get(&provider_key).map(String::as_str) == Some(latest) {
                continue;
            }
            return Some(latest.to_string());
        }
    }
    None
}

pub fn cli_summary_state_label(
    state: desk_protocol::ProviderCliUpdateSummaryDisplayState,
    latest_version: Option<&str>,
    lang: NaraDisplayLang,
) -> String {
    match state {
        desk_protocol::ProviderCliUpdateSummaryDisplayState::UpToDate => {
            lang.text("최신", "Up to date").to_string()
        }
        desk_protocol::ProviderCliUpdateSummaryDisplayState::UpdateAvailable => {
            match latest_version.map(str::trim).filter(|s| !s.is_empty()) {
                Some(ver) => lang_format!(lang, "새 버전 {}", "New version {}", ver),
                None => lang.text("새 버전 있음", "Update available").to_string(),
            }
        }
        desk_protocol::ProviderCliUpdateSummaryDisplayState::Unavailable => {
            lang.text("새 판 확인 불가", "Can't check").to_string()
        }
        desk_protocol::ProviderCliUpdateSummaryDisplayState::UnsupportedInstallMethod => lang
            .text("설치 방식 미지원", "Install method unsupported")
            .to_string(),
        desk_protocol::ProviderCliUpdateSummaryDisplayState::Updating => {
            lang.text("업데이트 중", "Updating").to_string()
        }
        desk_protocol::ProviderCliUpdateSummaryDisplayState::Unknown => {
            lang.text("미확인", "Unverified").to_string()
        }
    }
}

pub fn render_cli_summary_rows(
    summary_items: &[desk_protocol::ProviderCliUpdateSummaryItem],
    deferred_by_provider: &BTreeMap<String, String>,
    on_toggle_defer: Arc<dyn Fn(String, String, &mut gpui::App) + Send + Sync>,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Vec<Div> {
    summary_items
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let state_text =
                cli_summary_state_label(item.display_state, item.latest_version.as_deref(), lang);
            let current_text = item
                .current_version
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("-");
            let state_color = match item.display_state {
                desk_protocol::ProviderCliUpdateSummaryDisplayState::UpdateAvailable => {
                    rgb(palette.amb)
                }
                desk_protocol::ProviderCliUpdateSummaryDisplayState::UpToDate => rgb(palette.done),
                _ => rgb(palette.fg3),
            };
            let provider_key = item.provider.trim().to_ascii_lowercase();
            let latest_ver = item
                .latest_version
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let defer_btn = if item.display_state
                == desk_protocol::ProviderCliUpdateSummaryDisplayState::UpdateAvailable
                && let Some(ver) = latest_ver
            {
                let is_deferred = deferred_by_provider.get(&provider_key).map(String::as_str)
                    == Some(ver.as_str());
                let cb = on_toggle_defer.clone();
                let pk = provider_key.clone();
                let ver_clone = ver.clone();
                Some(
                    div()
                        .id(("cli-summary-defer-btn", idx))
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .cursor_pointer()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .on_click(move |_, _, cx| cb(pk.clone(), ver_clone.clone(), cx))
                        .child(if is_deferred {
                            lang.text("알림 다시 켜기", "Show notice again")
                        } else {
                            lang.text("나중에", "Later")
                        }),
                )
            } else {
                None
            };
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .py(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_nowrap()
                                .truncate()
                                .text_size(px(type_scale::BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .child(item.provider.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(current_text.to_string()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(state_color)
                                .child(state_text),
                        )
                        .children(defer_btn),
                )
        })
        .collect()
}

pub struct MacUpdateCardCallbacks {
    pub on_check: Arc<dyn Fn(&mut gpui::App) + Send + Sync>,
    pub on_toggle_notes: Arc<dyn Fn(&mut gpui::App) + Send + Sync>,
    pub on_open_guide: Arc<dyn Fn(&mut gpui::App) + Send + Sync>,
    pub on_toggle_defer: Arc<dyn Fn(&mut gpui::App) + Send + Sync>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MacUpdateMarkTone {
    Accent,
    Neutral,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MacUpdateCardCopy {
    title: &'static str,
    note: String,
    icon: IconName,
    tone: MacUpdateMarkTone,
    available_latest: Option<String>,
    shows_retry: bool,
}

fn update_reason_copy(reason: &str, lang: NaraDisplayLang) -> String {
    if lang == NaraDisplayLang::Ko {
        return reason.to_string();
    }
    if let Some((latest, installed)) = reason
        .strip_prefix("배포 버전 형식(")
        .and_then(|rest| rest.strip_suffix(")를 비교할 수 없습니다."))
        .and_then(|rest| rest.split_once(") 또는 설치된 빌드("))
    {
        return format!(
            "Can't compare the released version ({latest}) with the installed build ({installed})."
        );
    }
    match reason {
        "업데이트 확인이 꺼져 있어 최신 여부를 판정하지 않았습니다." => {
            "Update checks are off, so this version wasn't compared with the latest one."
        }
        "공식 Mac 앱 배포 피드가 연결되지 않아 서버 정보로 설치 버전을 판정하지 않습니다." => {
            "The official Mac app feed isn't connected, so the installed version wasn't checked."
        }
        "공식 Mac 앱 최신 버전 정보가 비어 있습니다." => {
            "The official Mac app's latest version info is empty."
        }
        "업데이트 확인 요청에 실패했습니다." => "The update check request failed.",
        "아직 공식 Mac 앱 배포 정보를 확인하지 못했습니다." => {
            "The official Mac app release info hasn't been checked yet."
        }
        other => other,
    }
    .to_string()
}

fn build_mac_update_card_copy(
    phase: &MacAppUpdatePhase,
    lang: NaraDisplayLang,
) -> MacUpdateCardCopy {
    match phase {
        MacAppUpdatePhase::Checking => MacUpdateCardCopy {
            title: lang.text("새 버전을 확인하고 있어요", "Checking for a new version"),
            note: lang.text("잠시만 기다려 주세요.", "Please wait a moment.").to_string(),
            icon: IconName::Download,
            tone: MacUpdateMarkTone::Accent,
            available_latest: None,
            shows_retry: false,
        },
        MacAppUpdatePhase::Unconfigured => MacUpdateCardCopy {
            title: unconfigured_update_feed_notice(lang),
            note: lang
                .text(
                    "새 버전 확인 주소가 설정되어 있지 않아요. 현재 버전을 계속 사용할 수 있어요.",
                    "No update check address is configured. You can keep using the current version.",
                )
                .to_string(),
            icon: IconName::Download,
            tone: MacUpdateMarkTone::Neutral,
            available_latest: None,
            shows_retry: false,
        },
        MacAppUpdatePhase::Error { reason } => MacUpdateCardCopy {
            title: lang.text("버전을 확인하지 못했어요", "Couldn't check the version"),
            note: lang_format!(lang, "현재 버전을 계속 사용할 수 있어요. {}", "You can keep using the current version. {}",
update_reason_copy(reason, lang)),
            icon: IconName::Alert,
            tone: MacUpdateMarkTone::Error,
            available_latest: None,
            shows_retry: true,
        },
        MacAppUpdatePhase::Current { checked_at } => MacUpdateCardCopy {
            title: lang.text("최신 버전입니다", "You're up to date"),
            note: match checked_at.as_deref() {
                Some(ts) => lang_format!(lang, "마지막 확인: {ts}", "Last checked: {ts}"),
                None => lang.text("방금 확인했어요.", "Checked just now.").to_string(),
            },
            icon: IconName::Check,
            tone: MacUpdateMarkTone::Accent,
            available_latest: None,
            shows_retry: false,
        },
        MacAppUpdatePhase::Available { latest, checked_at } => MacUpdateCardCopy {
            title: lang.text("새 버전이 있습니다", "A new version is available"),
            note: match checked_at.as_deref() {
                Some(ts) => lang_format!(lang, "설치된 Mac 앱보다 새 배포가 있습니다. (확인: {ts})", "A release newer than the installed Mac app is available. (Checked: {ts})"),
                None => lang.text("설치된 Mac 앱보다 새 배포가 있습니다.", "A release newer than the installed Mac app is available.").to_string(),
            },
            icon: IconName::Download,
            tone: MacUpdateMarkTone::Accent,
            available_latest: Some(latest.clone()),
            shows_retry: false,
        },
    }
}

pub fn render_mac_app_update_card(
    state: &MacAppUpdateState,
    notes: Option<&UpdateNotesResponse>,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    probe: Option<AppUpdateLayoutProbe>,
    callbacks: MacUpdateCardCallbacks,
) -> Div {
    let phase = state.phase();
    let deferred = state.is_current_available_deferred();
    let card_copy = build_mac_update_card_copy(&phase, lang);
    let title = card_copy.title;
    let note_copy = card_copy.note;
    let mark_icon = card_copy.icon;
    let available_latest = card_copy.available_latest;

    let (mark_bg, mark_fg) = match card_copy.tone {
        MacUpdateMarkTone::Accent => (rgb(palette.brand_tile_bg), rgb(palette.brand_amber)),
        MacUpdateMarkTone::Neutral => (rgb(palette.surface_elevated), rgb(palette.text_secondary)),
        MacUpdateMarkTone::Error => (rgb(palette.surface_elevated), rgb(palette.text_primary)),
    };

    let mut version_row = div()
        .id("mac-update-version")
        .mt(px(space::S1U))
        .flex()
        .items_center()
        .gap(px(space::S2_5U))
        .text_size(px(type_scale::BODY))
        .line_height(px(type_scale::LH_BODY))
        .text_color(rgb(palette.text_tertiary))
        .child(lang_format!(
            lang,
            "현재 {}",
            "Current {}",
            state.installed.display_label()
        ));

    if let Some(latest) = available_latest.as_deref() {
        version_row = version_row.child("→").child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.brand_amber))
                .child(latest.to_string()),
        );
    }

    let mark = div()
        .flex_shrink_0()
        .when_some(probe.clone(), |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock()
                    && let Some(bounds) = children.first().copied()
                {
                    map.insert("mac-update-mark", bounds);
                }
            })
        })
        .child(
            div()
                .id("mac-update-mark")
                .size(px(mark_size()))
                .flex_shrink_0()
                .rounded(px(radius::XL))
                .bg(mark_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(mark_icon, space::S5U, Hsla::from(mark_fg))),
        );

    let top_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2_5U))
        .child(
            div()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_primary))
                .child("Nara · Mac"),
        )
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.text_tertiary))
                .child(state.installed.source_badge(lang)),
        );

    let body_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S3_5U))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("mac-update-title")
                        .text_size(px(type_scale::H2))
                        .line_height(px(type_scale::LH_H2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(title),
                )
                .child(version_row),
        );

    let mut card = div()
        .id("mac-update-card")
        .w_full()
        .p(px(space::S6U))
        .rounded(px(radius::XXL))
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .child(top_row)
        .child(body_row)
        .child(
            div()
                .w_full()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.text_tertiary))
                .child(note_copy),
        );

    if let Some(latest) = available_latest.as_deref() {
        let on_toggle_notes = callbacks.on_toggle_notes.clone();
        let chevron = if state.notes_expanded {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let notes_probe = probe.clone();
        let mut notes_section = div()
            .w_full()
            .flex()
            .flex_col()
            .when_some(notes_probe, |el, p| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = p.lock()
                        && let Some(bounds) = children.first().copied()
                    {
                        map.insert("mac-update-notes-toggle", bounds);
                    }
                })
            })
            .child(
                release_control(
                    div().when_some(probe.clone(), |el, p| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = p.lock()
                                && let Some(arrow) = children.get(1).copied()
                            {
                                map.insert("mac-update-notes-arrow", arrow);
                            }
                        })
                    }),
                    "mac-update-notes-toggle",
                    palette,
                )
                .w_full()
                .min_h(px(mark_size()))
                .pr(px(space::S3U))
                .border_t_1()
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_primary))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_, _, cx| on_toggle_notes(cx))
                .child(lang.text("변경 내용", "What's new"))
                .child(icon_svg(
                    chevron,
                    space::S5U,
                    Hsla::from(rgb(palette.text_primary)),
                )),
            );

        if state.notes_expanded {
            let note_items = extract_release_note_items(notes, latest);
            let mut list = div()
                .id("mac-update-notes-list")
                .w_full()
                .pt(px(space::S3U))
                .pl(px(space::S5U))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.text_tertiary));
            if note_items.is_empty() {
                list = list.child(lang.text(
                    "• 이 버전의 변경 내용을 불러오지 않았거나 기록된 항목이 없습니다.",
                    "• The changes in this version haven't loaded or have no entries.",
                ));
            } else {
                for item in note_items {
                    list = list.child(format!("• {item}"));
                }
            }
            notes_section = notes_section.child(list);
        }
        card = card.child(notes_section);
    }

    let controls_probe = probe.clone();
    let controls = match phase {
        MacAppUpdatePhase::Available { .. } => {
            let on_open_guide = callbacks.on_open_guide.clone();
            let on_toggle_defer = callbacks.on_toggle_defer.clone();
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2_5U))
                .when_some(controls_probe, |el, p| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = p.lock() {
                            if let Some(primary) = children.first().copied() {
                                map.insert("mac-update-primary-btn", primary);
                            }
                            if let Some(secondary) = children.get(1).copied() {
                                map.insert("mac-update-secondary-btn", secondary);
                            }
                        }
                    })
                })
                .child(render_release_button(
                    "mac-update-guide-btn",
                    lang.text("설치 방법 보기", "How to install"),
                    true,
                    palette,
                    move |_, _, cx| on_open_guide(cx),
                ))
                .child(render_release_button(
                    "mac-update-later-btn",
                    if deferred {
                        lang.text("알림 숨기기 취소", "Show notice again")
                    } else {
                        lang.text("나중에", "Later")
                    },
                    false,
                    palette,
                    move |_, _, cx| on_toggle_defer(cx),
                ))
        }
        MacAppUpdatePhase::Checking => div().w_full().child(
            div()
                .id("mac-update-checking-label")
                .w_full()
                .min_h(px(button_min_height()))
                .flex()
                .items_center()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.text_tertiary))
                .child(lang.text("확인 중…", "Checking…")),
        ),
        MacAppUpdatePhase::Current { .. } => {
            let on_check = callbacks.on_check.clone();
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2_5U))
                .when_some(controls_probe, |el, p| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = p.lock()
                            && let Some(primary) = children.first().copied()
                        {
                            map.insert("mac-update-primary-btn", primary);
                        }
                    })
                })
                .child(render_release_button(
                    "mac-update-check-btn",
                    lang.text("업데이트 확인", "Check for updates"),
                    true,
                    palette,
                    move |_, _, cx| on_check(cx),
                ))
        }
        MacAppUpdatePhase::Unconfigured => div(),
        MacAppUpdatePhase::Error { .. } => {
            let on_check = callbacks.on_check.clone();
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2_5U))
                .when_some(controls_probe, |el, p| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = p.lock()
                            && let Some(primary) = children.first().copied()
                        {
                            map.insert("mac-update-primary-btn", primary);
                        }
                    })
                })
                .child(render_release_button(
                    "mac-update-retry-btn",
                    lang.text("다시 시도", "Try again"),
                    true,
                    palette,
                    move |_, _, cx| on_check(cx),
                ))
        }
    };

    card = card.when(phase != MacAppUpdatePhase::Unconfigured, |el| {
        el.child(controls)
    });

    if deferred && available_latest.is_some() {
        card = card.child(
            div()
                .id("mac-update-deferred-copy")
                .w_full()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.text_tertiary))
                .child(lang.text(
                    "이번에 앱을 사용하는 동안 알림을 숨겼어요.",
                    "The notice is hidden while you use the app this time.",
                )),
        );
    }

    if let Some(last_ok) = state.last_success.as_ref()
        && state.current_error.is_some()
        && let Some(ts) = last_ok
            .checked_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        card = card.child(
            div()
                .id("mac-update-last-success-note")
                .w_full()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.text_tertiary))
                .child(lang_format!(
                    lang,
                    "마지막 성공 확인: {ts}",
                    "Last successful check: {ts}"
                )),
        );
    }

    div()
        .w_full()
        .when_some(probe, |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock()
                    && let Some(bounds) = children.first().copied()
                {
                    map.insert("mac-update-card", bounds);
                }
            })
        })
        .child(card)
}

pub fn render_mac_manual_install_guide_modal(
    target_version: &str,
    official_url: Option<&str>,
    palette: &'static ThemePalette,
    probe: Option<AppUpdateLayoutProbe>,
    on_close: Arc<dyn Fn(&mut gpui::App) + Send + Sync>,
    lang: NaraDisplayLang,
) -> AnyElement {
    let close_top = on_close.clone();
    let close_scrim = on_close.clone();
    let close_confirm = on_close;

    let mut steps_col = div()
        .w_full()
        .pl(px(space::S5U))
        .pt(px(space::S4U))
        .pb(px(space::S5U))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .text_size(px(type_scale::BODY))
        .line_height(px(type_scale::LH_BODY))
        .text_color(rgb(palette.text_tertiary));

    for (idx, step) in MAC_INSTALL_STEPS.iter().enumerate() {
        let step = lang.text(step[0], step[1]);
        let num = idx + 1;
        steps_col = steps_col.child(format!("{num}. {step}"));
    }

    let safe_url = official_url.filter(|u| is_official_release_url(u));

    let modal_card = div()
        .id("mac-update-guide-modal")
        .w(px(modal_width()))
        .max_w_full()
        .p(px(space::S6U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_popover))
        .border_1()
        .border_color(rgba(palette.border_strong))
        .shadow(palette.lift_3())
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .w_full()
                .pb(px(space::S3U))
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .text_size(px(type_scale::H2))
                        .line_height(px(type_scale::LH_H2))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(lang.text("Mac 앱 설치", "Install the Mac app")),
                )
                .child(
                    release_button_control("mac-update-guide-close", palette)
                        .size(px(space::S7U))
                        .rounded(px(radius::MD))
                        .hover(|s| s.bg(rgb(palette.surface_elevated)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| close_top(cx))
                        .child(icon_svg(
                            IconName::Close,
                            space::S4U,
                            Hsla::from(rgb(palette.text_secondary)),
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(type_scale::BODY))
                        .line_height(px(type_scale::LH_BODY))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(lang_format!(lang, "Mac 앱 · {target_version}", "Mac app · {target_version}")),
                )
                .child(steps_col)
                .when_some(safe_url, |el, url| {
                    el.child(
                        div()
                            .id("mac-update-guide-official-url")
                            .pb(px(space::S3U))
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.ring))
                            .child(lang_format!(lang, "공식 배포 페이지: {url}", "Official release page: {url}")),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .pt(px(space::S3_5U))
                        .border_t_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::BODY))
                        .line_height(px(type_scale::LH_BODY))
                        .text_color(rgb(palette.text_tertiary))
                        .child(
                            lang.text("이 안내에서는 자동 다운로드·설치·재시작을 실행하지 않습니다. 새 버전을 설치한 뒤 앱을 다시 실행하면 설치된 빌드를 다시 확인합니다.", "This guide doesn't download, install, or restart anything for you. After you install the new version, open the app again and it will check the installed build."),
                        ),
                ),
        )
        .child(
            render_release_button(
                "mac-update-guide-confirm",
                lang.text("확인", "OK"),
                true,
                palette,
                move |_, _, cx| close_confirm(cx),
            )
            .w_full(),
        );

    let modal_wrap = div()
        .flex()
        .items_center()
        .justify_center()
        .when_some(probe, |el, p| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = p.lock()
                    && let Some(bounds) = children.first().copied()
                {
                    map.insert("mac-update-guide-modal", bounds);
                }
            })
        })
        .child(modal_card);

    div()
        .id("mac-update-guide-scrim")
        .absolute()
        .inset_0()
        .bg(rgba(palette.scrim))
        .p(px(space::S6U))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            close_scrim(cx);
        })
        .child(modal_wrap)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop_status(latest: Option<&str>, error: Option<&str>) -> UpdateStatusResponse {
        UpdateStatusResponse {
            current: Some("9.9.9".to_string()),
            latest: latest.map(ToOwned::to_owned),
            update_available: Some(true),
            enabled: Some(true),
            checked_at: Some("2026-12-13T03:00:00Z".to_string()),
            error: error.map(ToOwned::to_owned),
            source: Some("desktop".to_string()),
            ..Default::default()
        }
    }

    fn installed(ver: &str) -> InstalledMacAppBuild {
        InstalledMacAppBuild {
            version: ver.to_string(),
            build_number: Some("100".to_string()),
            source: InstalledBuildSource::MacAppBundle,
        }
    }

    #[test]
    fn plist_xml_extracts_installed_mac_app_version_and_build() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>CFBundleShortVersionString</key>
  <string>1.2.3</string>
  <key>CFBundleVersion</key>
  <string>456</string>
</dict></plist>"#;
        let build = parse_info_plist_xml(xml).expect("parse plist");
        assert_eq!(build.version, "1.2.3");
        assert_eq!(build.build_number.as_deref(), Some("456"));
        assert_eq!(build.source, InstalledBuildSource::MacAppBundle);
    }

    #[test]
    fn compares_against_installed_mac_build_not_server_version() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        let seq = st.begin_check(1).expect("first check");
        assert!(st.apply_status_response(1, Some(seq), Ok(desktop_status(Some("1.2.4"), None))));
        assert_eq!(st.available_version().as_deref(), Some("1.2.4"));

        st.reverify_installed_build(installed("1.2.4"));
        assert!(matches!(st.phase(), MacAppUpdatePhase::Current { .. }));
        assert_eq!(st.available_version(), None);
        assert!(!st.guide_open);
    }

    #[test]
    fn rejects_non_desktop_source_as_unverified_not_current_or_available() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        let seq = st.begin_check(1).expect("check");
        let server_only = UpdateStatusResponse {
            current: Some("1.2.3".to_string()),
            latest: Some("1.2.4".to_string()),
            update_available: Some(true),
            enabled: Some(true),
            source: Some("source".to_string()),
            ..Default::default()
        };
        assert!(st.apply_status_response(1, Some(seq), Ok(server_only)));
        assert!(matches!(st.phase(), MacAppUpdatePhase::Error { .. }));
        assert_eq!(st.sidebar_notice_version(true), None);
    }

    #[test]
    fn blocks_duplicate_checks_and_drops_stale_responses() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        let seq1 = st.begin_check(1).expect("seq1");
        assert_eq!(st.begin_check(1), None);
        assert!(matches!(st.phase(), MacAppUpdatePhase::Checking));

        assert!(!st.apply_status_response(2, Some(seq1), Ok(desktop_status(Some("1.2.4"), None))));
        assert!(st.checking);

        assert!(st.apply_status_response(1, Some(seq1), Ok(desktop_status(Some("1.2.4"), None))));
        assert!(!st.checking);
        assert_eq!(st.available_version().as_deref(), Some("1.2.4"));

        let seq2 = st.begin_check(1).expect("seq2");
        assert!(!st.apply_status_response(1, Some(seq1), Err("late error".to_string())));
        assert!(st.checking);

        assert!(st.apply_status_response(1, Some(seq2), Err("offline".to_string())));
        assert!(matches!(st.phase(), MacAppUpdatePhase::Error { .. }));
        assert!(st.last_success.is_some());
    }

    #[test]
    fn defer_hides_only_matching_version_and_cancel_restores() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        let seq = st.begin_check(1).expect("check");
        st.apply_status_response(1, Some(seq), Ok(desktop_status(Some("1.2.4"), None)));
        assert_eq!(st.sidebar_notice_version(true).as_deref(), Some("1.2.4"));
        assert_eq!(st.sidebar_notice_version(false), None);

        assert!(st.toggle_defer_notice());
        assert_eq!(st.sidebar_notice_version(true), None);
        assert!(st.is_current_available_deferred());

        assert!(!st.toggle_defer_notice());
        assert_eq!(st.sidebar_notice_version(true).as_deref(), Some("1.2.4"));

        assert!(st.toggle_defer_notice());
        let seq2 = st.begin_check(1).expect("check2");
        st.apply_status_response(1, Some(seq2), Ok(desktop_status(Some("1.2.5"), None)));
        assert_eq!(st.sidebar_notice_version(true).as_deref(), Some("1.2.5"));
    }

    #[test]
    fn official_release_url_allowlist_blocks_arbitrary_urls() {
        assert!(is_official_release_url(
            "https://github.com/chonamdoo/agentflow-desk/releases"
        ));
        assert!(is_official_release_url(
            "https://github.com/chonamdoo/agentflow-desk/releases/tag/v1.2.4"
        ));
        assert!(!is_official_release_url(
            "http://github.com/chonamdoo/agentflow-desk/releases"
        ));
        assert!(!is_official_release_url(
            "https://evil.example.com/releases"
        ));
        assert!(!is_official_release_url(
            "https://github.com/chonamdoo/agentflow-desk/releases/../evil"
        ));
        assert!(!is_official_release_url(
            "https://user@github.com/chonamdoo/agentflow-desk/releases"
        ));
        assert!(!is_official_release_url("javascript:alert(1)"));
    }

    #[test]
    fn release_notes_filter_mismatched_version() {
        let notes = UpdateNotesResponse {
            version: Some("1.2.4".to_string()),
            body: Some("- 답장 입력창 정렬 개선\n- 사이드바 업데이트 알림 추가".to_string()),
            url: Some(
                "https://github.com/chonamdoo/agentflow-desk/releases/tag/v1.2.4".to_string(),
            ),
            notes: Vec::new(),
        };
        assert_eq!(extract_release_note_items(Some(&notes), "1.2.4").len(), 2);
        assert!(extract_release_note_items(Some(&notes), "1.2.5").is_empty());
        assert!(validated_official_release_url(Some(&notes), "v1.2.4").is_some());
        assert!(validated_official_release_url(Some(&notes), "1.2.5").is_none());
    }

    #[test]
    fn plist_parsing_rejects_non_string_and_non_app_bundle() {
        let xml = r#"<plist><dict>
  <key>CFBundleShortVersionString</key>
  <true/>
  <key>OtherKey</key>
  <string>9.9.9</string>
</dict></plist>"#;
        assert!(parse_info_plist_xml(xml).is_none());

        let non_app = PathBuf::from("/tmp/NotAnApp/Contents/MacOS/desk-gpui");
        assert!(detect_mac_bundle_build_from_exe(&non_app).is_none());
    }

    #[test]
    fn semver_prerelease_rejects_empty_and_orders_numeric_identifiers() {
        assert!(compare_release_versions("1.0.0-", "1.0.0").is_none());
        assert!(compare_release_versions("1.0.0-alpha..1", "1.0.0").is_none());
        assert_eq!(
            compare_release_versions("1.0.0-alpha.10", "1.0.0-alpha.2"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_release_versions("1.0.0-alpha.1", "1.0.0-alpha.beta"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_release_versions("1.0.0", "1.0.0-rc.1"),
            Some(Ordering::Greater)
        );
    }

    #[test]
    fn unsequenced_or_late_responses_cannot_overwrite_newer_check() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        let seq1 = st.begin_check(1).expect("seq1");
        assert!(!st.apply_status_response(1, None, Ok(desktop_status(Some("1.2.4"), None))));
        assert!(st.checking);
        assert!(st.apply_status_response(1, Some(seq1), Ok(desktop_status(Some("1.2.4"), None))));
        assert!(!st.apply_status_response(1, Some(seq1), Err("duplicate".to_string())));
        assert!(!st.apply_status_response(1, None, Err("stale unsequenced".to_string())));
        assert_eq!(st.available_version().as_deref(), Some("1.2.4"));
    }

    #[test]
    fn unconfigured_feed_shows_neutral_ko_en_notice_without_alert_or_retry() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        let seq1 = st.begin_check(1).expect("seq1");
        let unconfigured_with_error = UpdateStatusResponse {
            current: Some("1.2.3".to_string()),
            latest: Some("9.9.9".to_string()),
            update_available: Some(false),
            enabled: Some(true),
            source: Some("source".to_string()),
            error: Some(
                "원격 업데이트 피드(AFDESK_UPDATE_CHECK_URL)가 설정되지 않았습니다; 소스 빌드는 git pull로 업데이트하세요"
                    .to_string(),
            ),
            check_configured: Some(false),
            ..Default::default()
        };
        assert!(st.apply_status_response(1, Some(seq1), Ok(unconfigured_with_error)));
        assert_eq!(st.phase(), MacAppUpdatePhase::Unconfigured);
        assert_eq!(st.current_error, None);
        assert_eq!(st.sidebar_notice_version(true), None);
        assert!(!st.open_install_guide());

        let ko = build_mac_update_card_copy(&st.phase(), NaraDisplayLang::Ko);
        assert_eq!(ko.title, "이 서버는 업데이트를 확인하지 않아요");
        assert_eq!(ko.icon, IconName::Download);
        assert_eq!(ko.tone, MacUpdateMarkTone::Neutral);
        assert!(!ko.shows_retry);
        assert!(!ko.note.contains("AFDESK_UPDATE_CHECK_URL"));

        let en = build_mac_update_card_copy(&st.phase(), NaraDisplayLang::En);
        assert_eq!(en.title, "This server doesn't check for updates");
        assert_eq!(en.icon, IconName::Download);
        assert_eq!(en.tone, MacUpdateMarkTone::Neutral);
        assert!(!en.shows_retry);
        assert!(!en.note.contains("AFDESK_UPDATE_CHECK_URL"));

        let seq2 = st.begin_check(1).expect("seq2");
        let unconfigured_initial = UpdateStatusResponse {
            current: Some("1.2.3".to_string()),
            enabled: Some(true),
            source: Some("source".to_string()),
            check_configured: Some(false),
            ..Default::default()
        };
        assert!(st.apply_status_response(1, Some(seq2), Ok(unconfigured_initial)));
        assert_eq!(st.phase(), MacAppUpdatePhase::Unconfigured);

        let seq3 = st.begin_check(1).expect("seq3");
        let legacy_unconfigured = UpdateStatusResponse {
            current: Some("1.2.3".to_string()),
            enabled: Some(true),
            source: Some("source".to_string()),
            error: Some(
                "원격 업데이트 피드(AFDESK_UPDATE_CHECK_URL)가 설정되지 않았습니다; 소스 빌드는 git pull로 업데이트하세요"
                    .to_string(),
            ),
            check_configured: None,
            ..Default::default()
        };
        assert!(st.apply_status_response(1, Some(seq3), Ok(legacy_unconfigured)));
        assert_eq!(st.phase(), MacAppUpdatePhase::Unconfigured);

        st.reset_for_connection(2);
        assert!(!st.feed_unconfigured);
    }

    #[test]
    fn disabled_check_is_neutral_only_when_feed_is_unconfigured() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        for (check_configured, expects_retry) in [(Some(false), false), (Some(true), true)] {
            let seq = st.begin_check(1).expect("seq");
            let disabled = UpdateStatusResponse {
                enabled: Some(false),
                source: Some("source".to_string()),
                check_configured,
                ..Default::default()
            };
            assert!(st.apply_status_response(1, Some(seq), Ok(disabled)));
            assert_eq!(
                st.phase() == MacAppUpdatePhase::Unconfigured,
                !expects_retry
            );
            assert_eq!(
                build_mac_update_card_copy(&st.phase(), NaraDisplayLang::Ko).shows_retry,
                expects_retry
            );
        }
    }

    #[test]
    fn genuine_network_or_http_error_keeps_error_phase_and_retry() {
        let mut st = MacAppUpdateState::new(installed("1.2.3"));
        let seq1 = st.begin_check(1).expect("seq1");
        assert!(st.apply_status_response(
            1,
            Some(seq1),
            Err("업데이트 서버 연결 실패: connection refused".to_string()),
        ));
        assert!(matches!(st.phase(), MacAppUpdatePhase::Error { .. }));
        assert!(!st.feed_unconfigured);
        let net_copy = build_mac_update_card_copy(&st.phase(), NaraDisplayLang::Ko);
        assert_eq!(net_copy.icon, IconName::Alert);
        assert_eq!(net_copy.tone, MacUpdateMarkTone::Error);
        assert!(net_copy.shows_retry);

        let seq2 = st.begin_check(1).expect("seq2");
        let configured_http_error = UpdateStatusResponse {
            current: Some("1.2.3".to_string()),
            enabled: Some(true),
            source: Some("desktop".to_string()),
            error: Some("업데이트 피드 오류 (HTTP 500)".to_string()),
            check_configured: Some(true),
            ..Default::default()
        };
        assert!(st.apply_status_response(1, Some(seq2), Ok(configured_http_error)));
        assert!(matches!(st.phase(), MacAppUpdatePhase::Error { .. }));
        assert!(!st.feed_unconfigured);
        assert!(build_mac_update_card_copy(&st.phase(), NaraDisplayLang::En).shows_retry);
        assert!(!is_unconfigured_update_feed(&UpdateStatusResponse {
            error: Some(
                "원격 업데이트 피드(AFDESK_UPDATE_CHECK_URL)가 설정되지 않았습니다".to_string(),
            ),
            check_configured: Some(true),
            ..Default::default()
        }));

        let seq3 = st.begin_check(1).expect("seq3");
        let unconfigured_then_error = UpdateStatusResponse {
            enabled: Some(true),
            source: Some("source".to_string()),
            check_configured: Some(false),
            ..Default::default()
        };
        assert!(st.apply_status_response(1, Some(seq3), Ok(unconfigured_then_error)));
        assert_eq!(st.phase(), MacAppUpdatePhase::Unconfigured);
        let seq4 = st.begin_check(1).expect("seq4");
        assert!(st.apply_status_response(1, Some(seq4), Err("timeout".to_string())));
        assert!(matches!(st.phase(), MacAppUpdatePhase::Error { .. }));
        assert!(!st.feed_unconfigured);
    }
}
