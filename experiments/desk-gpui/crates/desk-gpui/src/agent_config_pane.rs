#[path = "agent_config_pane/mcp_edit.rs"]
mod mcp_edit;
#[path = "agent_config_pane/unsaved_files.rs"]
mod unsaved_files;

use crate::theme::{component_size, dim, opacity};
use crate::ui_components::{
    render_fill_column_wide, render_fixed_section_column, render_row_between_tight,
    render_wrap_row, render_wrap_row_between, render_wrap_row_between_fit, render_wrap_row_tight,
};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    AgentConfigDiffResponse, AgentConfigFileContent, AgentConfigFileDescriptor,
    AgentConfigSyncCliResponse, AgentHookItem, AgentMcpServerItem, AgentSkillItem, DeskClient,
    LoadedSessionAgentConfig, ProjectSkillApproval, ProjectSkillTrustCatalog, ProviderRegistry,
    ResponseStyleSettings, WriteAgentConfigFileRequest,
};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, ScrollHandle, SharedString, Size,
    Styled, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb,
    rgba, size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::composer::{ComposerBuffer, CursorBlink, floor_char_boundary};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, border, card_surface,
    danger_pill_colors, is_primary_shortcut_modifier, neutral_chip, primary_action_style, radius,
    space, status_pill, type_scale, well_surface,
};
use crate::ui_components::{render_centered_block_scroll_viewport, truncate_utf8_preview};

actions!(desk_agent_config, [AgentConfigPaste, AgentConfigCopy]);

const EDITOR_GUTTER_WIDTH_PX: f32 = space::legacy::PX34;
const EDITOR_TEXT_PAD_X_PX: f32 = space::S2_5U;
const EDITOR_TOP_PAD_PX: f32 = space::S2_5U;
const EDITOR_LINE_HEIGHT_PX: f32 = space::legacy::PX19;

/// User-facing policy notice explaining session MCP isolation in the MCP configuration tab.
pub const MCP_SESSION_ISOLATION_NOTICE: &str = "보안 격리 정책에 따라 일반 대화 세션에는 내장 작업 목록(할 일) 도구만 자동 연결됩니다. 여기에 등록한 외부 MCP 서버는 참고 설정으로 저장되며 격리된 세션과 봇 실행에는 자동 전달되지 않습니다.";

/// User-facing notice warning about duplicate instructions when syncing to external CLIs on a default profile.
pub const CLI_SYNC_DEFAULT_PROFILE_NOTICE: &str =
    "기본 프로필 계정에서 외부 CLI에 동기화하면 Nara 세션과 지침이 중복 적용될 수 있습니다.";

/// Callback triggered when returning from `AgentConfigPane` to Settings.
pub type BackToSettingsCallback = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

/// Optional callback delegating manual CLI sync through `BackendController`.
pub type SyncCliCallback = Arc<dyn Fn(Option<String>) + Send + Sync>;

/// Optional layout probe sink recording child element bounds during prepaint.
pub type AgentConfigLayoutProbe = Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>;

/// Bundle of fetched agent configuration data applied into `AgentConfigPane`.
#[derive(Debug, Clone, Default)]
pub struct AgentConfigSnapshotData {
    pub files: Vec<AgentConfigFileDescriptor>,
    pub loaded_file: Option<AgentConfigFileContent>,
    pub mcp_servers: Vec<AgentMcpServerItem>,
    pub hooks: Vec<AgentHookItem>,
    pub skills: Vec<AgentSkillItem>,
    pub loaded_session: Option<LoadedSessionAgentConfig>,
}

struct SmallInputSpec {
    id: &'static str,
    key: AgentFieldKey,
    label: &'static str,
    placeholder: &'static str,
}

/// Primary navigation tabs inside `AgentConfigPane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentConfigTab {
    #[default]
    Files,
    Mcp,
    Loaded,
    Hooks,
    Skills,
}

impl AgentConfigTab {
    pub const ALL: [Self; 5] = [
        Self::Files,
        Self::Mcp,
        Self::Loaded,
        Self::Hooks,
        Self::Skills,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Files => "메모리 · 파일",
            Self::Mcp => "MCP 서버",
            Self::Loaded => "적용된 설정",
            Self::Hooks => "훅",
            Self::Skills => "스킬",
        }
    }
}

/// Lightweight project reference passed from `DeskApp` snapshot state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConfigProjectRef {
    pub id: String,
    pub name: String,
}

/// Lightweight session reference passed from `DeskApp` snapshot state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConfigSessionRef {
    pub id: String,
    pub title: String,
    pub provider: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AgentFieldKey {
    FileEditor,
    NewFilePath,
    McpName,
    McpTarget,
    McpArgs,
    LoadedSessionId,
}

#[derive(Debug, Clone)]
struct EditorLineMetrics {
    byte_start: usize,
    clean_len: usize,
    shaped: gpui::ShapedLine,
}

struct EditorPrepaint {
    lines: Vec<gpui::ShapedLine>,
    line_numbers: Vec<gpui::ShapedLine>,
    caret_pos: Option<Point<Pixels>>,
}

struct EditorLayoutState {
    lines: Vec<gpui::ShapedLine>,
    line_numbers: Vec<gpui::ShapedLine>,
    line_metrics: Vec<EditorLineMetrics>,
    content_width: f32,
    content_height: f32,
    caret_rel_pos: Option<Point<Pixels>>,
}

/// Structured MCP server entry extracted from `LoadedSessionAgentConfig.mcp_servers`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedMcpEntry {
    pub name: String,
    pub transport: String,
    pub target: String,
    pub enabled: Option<bool>,
}

fn short_session_id_suffix(id: &str, len: usize) -> String {
    let trimmed = id.trim();
    let count = trimmed.chars().count();
    if count <= len {
        trimmed.to_string()
    } else {
        trimmed.chars().skip(count - len).collect()
    }
}

/// Formats session selector pill labels, disambiguating duplicate `(title, provider)` entries with a short session ID suffix.
pub fn format_session_pill_labels(sessions: &[AgentConfigSessionRef]) -> Vec<String> {
    let mut dup_counts: HashMap<(&str, &str), usize> = HashMap::new();
    for sess in sessions {
        *dup_counts
            .entry((sess.title.trim(), sess.provider.trim()))
            .or_insert(0) += 1;
    }

    let mut suffix_counts: HashMap<(&str, &str, String), usize> = HashMap::new();
    for sess in sessions {
        let key = (
            sess.title.trim(),
            sess.provider.trim(),
            short_session_id_suffix(&sess.id, 6),
        );
        *suffix_counts.entry(key).or_insert(0) += 1;
    }

    sessions
        .iter()
        .map(|sess| {
            let title = sess.title.trim();
            let provider = sess.provider.trim();
            let display_title = if title.is_empty() {
                "이름 없는 세션"
            } else {
                title
            };
            let is_dup = dup_counts.get(&(title, provider)).copied().unwrap_or(0) > 1;
            if is_dup {
                let short6 = short_session_id_suffix(&sess.id, 6);
                let suffix = if suffix_counts
                    .get(&(title, provider, short6.clone()))
                    .copied()
                    .unwrap_or(0)
                    > 1
                {
                    short_session_id_suffix(&sess.id, 12)
                } else {
                    short6
                };
                let id_tag = if suffix.is_empty() {
                    "id 없음".to_string()
                } else {
                    format!("#{suffix}")
                };
                if provider.is_empty() {
                    format!("{display_title} ({id_tag})")
                } else {
                    format!("{display_title} ({provider} · {id_tag})")
                }
            } else if provider.is_empty() {
                display_title.to_string()
            } else {
                format!("{display_title} ({provider})")
            }
        })
        .collect()
}

fn loaded_mcp_entry_from_spec(name: String, spec: &Value) -> LoadedMcpEntry {
    let url = spec
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let command = spec
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let args: Vec<&str> = spec
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let transport = spec
        .get("type")
        .or_else(|| spec.get("transport"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if !url.is_empty() {
                "http".to_string()
            } else if !command.is_empty() {
                "stdio".to_string()
            } else {
                "미지정".to_string()
            }
        });
    let target = if !url.is_empty() {
        url
    } else if !command.is_empty() {
        if args.is_empty() {
            command
        } else {
            format!("{command} {}", args.join(" "))
        }
    } else {
        "대상 정보 없음".to_string()
    };
    let enabled = spec.get("enabled").and_then(Value::as_bool);
    LoadedMcpEntry {
        name,
        transport,
        target,
        enabled,
    }
}

/// Parses `LoadedSessionAgentConfig.mcp_servers` (`Array` or `Object`) into structured rows.
pub fn parse_loaded_mcp_entries(value: &Value) -> Vec<LoadedMcpEntry> {
    match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(idx, item)| match item {
                Value::String(name) => LoadedMcpEntry {
                    name: name.clone(),
                    transport: "미지정".to_string(),
                    target: "대상 정보 없음".to_string(),
                    enabled: None,
                },
                Value::Object(_) => {
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("서버 {}", idx + 1));
                    let spec = item.get("spec").unwrap_or(item);
                    loaded_mcp_entry_from_spec(name, spec)
                }
                other => LoadedMcpEntry {
                    name: format!("서버 {}", idx + 1),
                    transport: "기타".to_string(),
                    target: other.to_string(),
                    enabled: None,
                },
            })
            .collect(),
        Value::Object(map) => map
            .iter()
            .map(|(name, spec)| loaded_mcp_entry_from_spec(name.clone(), spec))
            .collect(),
        _ => Vec::new(),
    }
}

fn summarize_loaded_entry(item: &Value, fallback_label: &str) -> String {
    if let Some(s) = item.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    for key in ["path", "name", "title", "event", "command", "id"] {
        if let Some(s) = item
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return s.to_string();
        }
    }
    fallback_label.to_string()
}

/// Structured file, hook, or skill summary item rendered in the `Loaded` tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedDetailItem {
    pub title: String,
    pub subtitle: Option<String>,
    pub badges: Vec<String>,
    pub status_pill: Option<(&'static str, &'static str, StatusTone)>,
}

fn non_empty_str_field(item: &Value, key: &str) -> Option<String> {
    item.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn format_provider_label_ko(registry: &ProviderRegistry, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("all") {
        let names: Vec<String> = registry
            .descriptors()
            .iter()
            .map(|d| registry.display_name(&d.id))
            .collect();
        return if names.is_empty() {
            "전체".to_string()
        } else {
            names.join(" · ")
        };
    }
    if trimmed.is_empty() {
        return "미지정".to_string();
    }
    registry.display_name(trimmed)
}

fn format_common_providers_label(registry: &ProviderRegistry) -> String {
    let names: Vec<String> = registry
        .cli_sync_ids()
        .into_iter()
        .map(|id| registry.display_name(id))
        .collect();
    if names.is_empty() {
        "Claude · Codex · Antigravity".to_string()
    } else {
        names.join(" · ")
    }
}

fn format_common_instructions_subtitle(registry: &ProviderRegistry) -> String {
    format!("{} 공통 적용", format_common_providers_label(registry))
}

pub fn format_response_style_summary(
    style: &ResponseStyleSettings,
    registry: &ProviderRegistry,
) -> String {
    let label = style.label_ko();
    let providers = format_common_providers_label(registry);
    match style.normalized_preset() {
        "default" => format!("응답 말투: {label} (숨김 기본 적용 · {providers} 공통)"),
        "none" => format!("응답 말투: {label} (모델 기본 말투 사용 · {providers} 공통)"),
        "custom" => {
            let custom = style.custom_text.trim();
            if custom.is_empty() {
                format!("응답 말투: {label} (미입력 · {providers} 공통)")
            } else {
                format!(
                    "응답 말투: {label} ({} · {providers} 공통)",
                    truncate_utf8_preview(custom, 28, "…")
                )
            }
        }
        _ => format!("응답 말투: {label} (적용 중 · {providers} 공통)"),
    }
}

pub fn format_empty_primary_instructions_hint(registry: &ProviderRegistry) -> String {
    format!(
        "비어 있습니다. 추가 지침을 입력하면 {}에 공통 적용됩니다 (응답 말투와 함께 동작).",
        format_common_providers_label(registry)
    )
}

fn is_hidden_internal_skill_name(name: &str) -> bool {
    name.trim()
        .eq_ignore_ascii_case("coding-and-review-principles")
}

fn visible_skills(skills: &[AgentSkillItem]) -> Vec<&AgentSkillItem> {
    skills
        .iter()
        .filter(|skill| !is_hidden_internal_skill_name(&skill.name))
        .collect()
}

fn format_scope_label_ko(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "project" => "프로젝트".to_string(),
        "user" | "global" => "글로벌".to_string(),
        other if !other.is_empty() => raw.trim().to_string(),
        _ => "기타".to_string(),
    }
}

/// Parses `LoadedSessionAgentConfig.files` into Korean summary items with role and scope badges.
pub fn parse_loaded_file_items(
    registry: &ProviderRegistry,
    items: &[Value],
) -> Vec<LoadedDetailItem> {
    items
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let title = non_empty_str_field(item, "path")
                .or_else(|| non_empty_str_field(item, "name"))
                .unwrap_or_else(|| summarize_loaded_entry(item, &format!("파일 {}", idx + 1)));
            let role = non_empty_str_field(item, "role");
            let root = non_empty_str_field(item, "root");
            let is_primary = role.as_deref() == Some("primary")
                || root.as_deref() == Some("agentflow")
                || title.ends_with("INSTRUCTIONS.md");
            let is_legacy = role.as_deref() == Some("legacy");
            let mut badges = Vec::new();
            if is_primary {
                badges.push("공통 지침".to_string());
            } else if is_legacy {
                badges.push("기존 CLI 파일".to_string());
            }
            if let Some(scope) = non_empty_str_field(item, "scope") {
                badges.push(format_scope_label_ko(&scope));
            }
            if let Some(provider) = non_empty_str_field(item, "provider") {
                badges.push(format_provider_label_ko(registry, &provider));
            }
            let status_pill = item.get("exists").and_then(Value::as_bool).map(|exists| {
                if exists {
                    ("✓", "적용됨", StatusTone::Done)
                } else {
                    ("○", "미생성", StatusTone::Idle)
                }
            });
            let subtitle = non_empty_str_field(item, "absolutePath").filter(|abs| abs != &title);
            LoadedDetailItem {
                title,
                subtitle,
                badges,
                status_pill,
            }
        })
        .collect()
}

/// Parses `LoadedSessionAgentConfig.hooks` into Korean summary items.
pub fn parse_loaded_hook_items(
    registry: &ProviderRegistry,
    items: &[Value],
) -> Vec<LoadedDetailItem> {
    items
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let title = non_empty_str_field(item, "event")
                .or_else(|| non_empty_str_field(item, "name"))
                .unwrap_or_else(|| summarize_loaded_entry(item, &format!("훅 {}", idx + 1)));
            let mut badges = Vec::new();
            if let Some(matcher) = non_empty_str_field(item, "matcher") {
                badges.push(matcher);
            }
            if let Some(provider) = non_empty_str_field(item, "provider") {
                badges.push(format_provider_label_ko(registry, &provider));
            }
            if let Some(scope) = non_empty_str_field(item, "scope") {
                badges.push(format_scope_label_ko(&scope));
            }
            let status_pill = item.get("enabled").and_then(Value::as_bool).map(|enabled| {
                if enabled {
                    ("✓", "활성", StatusTone::Done)
                } else {
                    ("⏸", "비활성", StatusTone::Idle)
                }
            });
            let subtitle =
                non_empty_str_field(item, "command").or_else(|| non_empty_str_field(item, "file"));
            LoadedDetailItem {
                title,
                subtitle,
                badges,
                status_pill,
            }
        })
        .collect()
}

/// Parses `LoadedSessionAgentConfig.skills` into Korean summary items.
pub fn parse_loaded_skill_items(
    registry: &ProviderRegistry,
    items: &[Value],
) -> Vec<LoadedDetailItem> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let title = non_empty_str_field(item, "name")
                .or_else(|| non_empty_str_field(item, "title"))
                .unwrap_or_else(|| summarize_loaded_entry(item, &format!("스킬 {}", idx + 1)));
            if is_hidden_internal_skill_name(&title) {
                return None;
            }
            let mut badges = Vec::new();
            if let Some(provider) = non_empty_str_field(item, "provider") {
                badges.push(format_provider_label_ko(registry, &provider));
            }
            if let Some(visibility) = non_empty_str_field(item, "visibility") {
                badges.push(visibility);
            }
            if let Some(scope) = non_empty_str_field(item, "scope") {
                badges.push(format_scope_label_ko(&scope));
            }
            let status_pill = item.get("enabled").and_then(Value::as_bool).map(|enabled| {
                if enabled {
                    ("✓", "켜짐", StatusTone::Done)
                } else {
                    ("○", "꺼짐", StatusTone::Idle)
                }
            });
            let subtitle = non_empty_str_field(item, "path");
            Some(LoadedDetailItem {
                title,
                subtitle,
                badges,
                status_pill,
            })
        })
        .collect()
}

pub fn preferred_default_file(
    files: &[AgentConfigFileDescriptor],
) -> Option<&AgentConfigFileDescriptor> {
    files
        .iter()
        .find(|f| f.is_primary())
        .or_else(|| files.iter().find(|f| f.exists))
        .or_else(|| files.first())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportInstructionsError {
    EmptySource,
    AlreadyIncluded,
}

/// Merges a legacy CLI instruction file into `INSTRUCTIONS.md` without duplicating existing text.
pub fn merge_imported_instructions(
    existing: &str,
    legacy_path: &str,
    imported: &str,
) -> Result<String, ImportInstructionsError> {
    let trimmed_import = imported.trim();
    if trimmed_import.is_empty() {
        return Err(ImportInstructionsError::EmptySource);
    }
    let trimmed_existing = existing.trim();
    if trimmed_existing.is_empty() {
        return Ok(imported.to_string());
    }
    if trimmed_existing.contains(trimmed_import) {
        return Err(ImportInstructionsError::AlreadyIncluded);
    }
    Ok(format!(
        "{}\n\n## {legacy_path}에서 가져온 지침\n\n{}",
        existing.trim_end(),
        trimmed_import
    ))
}

/// Formats `POST /api/agent-config/sync-cli` target outcomes into a Korean status or error banner.
pub fn format_cli_sync_banner(
    registry: &ProviderRegistry,
    resp: &AgentConfigSyncCliResponse,
) -> Result<String, String> {
    if resp.outcomes.is_empty() {
        return if resp.ok {
            Ok("동기화할 설치된 CLI가 감지되지 않았습니다.".to_string())
        } else {
            Err("설치된 CLI 동기화에 실패했습니다.".to_string())
        };
    }
    let mut parts = Vec::with_capacity(resp.outcomes.len());
    let mut synced_count = 0usize;
    let mut error_count = 0usize;
    for outcome in &resp.outcomes {
        let cli_label = format_provider_label_ko(registry, &outcome.root);
        let path_label = if outcome.path.trim().is_empty() {
            outcome.root.as_str()
        } else {
            outcome.path.trim()
        };
        let reason = outcome
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let backup = outcome
            .backup_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match outcome.status.trim().to_ascii_lowercase().as_str() {
            "synced" => {
                synced_count += 1;
                if let Some(bp) = backup {
                    parts.push(format!("{cli_label}({path_label}) 동기화됨 · 백업: {bp}"));
                } else {
                    parts.push(format!("{cli_label}({path_label}) 동기화됨"));
                }
            }
            "cleaned" => {
                synced_count += 1;
                if let Some(bp) = backup {
                    parts.push(format!(
                        "{cli_label}({path_label}) 외부 CLI의 Nara 관리 블록을 정리했습니다 · 백업: {bp}"
                    ));
                } else {
                    parts.push(format!(
                        "{cli_label}({path_label}) 외부 CLI의 Nara 관리 블록을 정리했습니다"
                    ));
                }
            }
            "unchanged" => {
                parts.push(format!("{cli_label}({path_label}) 변경 없음"));
            }
            "skipped" => {
                let detail = reason.unwrap_or("건너뜀");
                parts.push(format!("{cli_label} 건너뜀({detail})"));
            }
            "error" => {
                error_count += 1;
                let detail = reason.unwrap_or("쓰기 실패");
                parts.push(format!("{cli_label} 오류({detail})"));
            }
            other => {
                let detail = reason.unwrap_or(other);
                parts.push(format!("{cli_label}: {detail}"));
            }
        }
    }
    let joined = parts.join(" · ");
    if error_count > 0 || (!resp.ok && synced_count == 0) {
        Err(format!("CLI 수동 동기화 실패 — {joined}"))
    } else {
        Ok(format!("CLI 수동 동기화 결과 — {joined}"))
    }
}

fn is_primary_file_selection(
    sel_root: &str,
    sel_path: &str,
    files: &[AgentConfigFileDescriptor],
) -> bool {
    let sel_desc = files
        .iter()
        .find(|f| f.root == sel_root && f.path == sel_path);
    sel_desc.is_some_and(AgentConfigFileDescriptor::is_primary)
        || sel_root.eq_ignore_ascii_case("agentflow")
        || sel_path.eq_ignore_ascii_case("INSTRUCTIONS.md")
}

fn is_legacy_file_selection(
    sel_root: &str,
    sel_path: &str,
    files: &[AgentConfigFileDescriptor],
) -> bool {
    if is_primary_file_selection(sel_root, sel_path, files) {
        return false;
    }
    let sel_desc = files
        .iter()
        .find(|f| f.root == sel_root && f.path == sel_path);
    sel_desc.is_some_and(AgentConfigFileDescriptor::is_legacy)
        || sel_path.eq_ignore_ascii_case("CLAUDE.md")
        || sel_path.eq_ignore_ascii_case("AGENTS.md")
        || sel_path.eq_ignore_ascii_case("GEMINI.md")
}

fn format_file_header_label(
    sel_root: &str,
    sel_path: &str,
    project_id: Option<&str>,
    files: &[AgentConfigFileDescriptor],
) -> String {
    if let Some(desc) = files
        .iter()
        .find(|f| f.root == sel_root && f.path == sel_path)
        && let Some(abs) = desc
            .absolute_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
    {
        return abs.to_string();
    }
    if sel_root.eq_ignore_ascii_case("agentflow") {
        if project_id.is_some() {
            format!(".agent-flow/{sel_path}")
        } else {
            format!("Nara/{sel_path}")
        }
    } else if sel_root.eq_ignore_ascii_case("project") {
        format!("<project>/{sel_path}")
    } else {
        format!("~/.{sel_root}/{sel_path}")
    }
}

/// Computes `(row, col_bytes)` inside newline-delimited `text` for a byte cursor offset.
pub fn line_col_for_offset(text: &str, offset: usize) -> (usize, usize) {
    let clamped = floor_char_boundary(text, offset);
    let prefix = &text[..clamped];
    let row = prefix.bytes().filter(|b| *b == b'\n').count();
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    (row, clamped - line_start)
}

/// Moves a byte cursor vertically by `delta` (`-1` or `1`) across newline-delimited text.
pub fn move_cursor_vertical(text: &str, offset: usize, delta: isize) -> usize {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.is_empty() {
        return 0;
    }
    let (row, col_bytes) = line_col_for_offset(text, offset);
    let target_row =
        (row as isize + delta).clamp(0, lines.len().saturating_sub(1) as isize) as usize;
    let mut start = 0usize;
    for line in &lines[..target_row] {
        start += line.len() + 1;
    }
    let clean_col = floor_char_boundary(lines[target_row], col_bytes);
    start + clean_col
}

/// Native GPUI pane for Agent Configuration (`CLAUDE.md`, `.mcp.json`, loaded session config, hooks, skills).
pub struct AgentConfigPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub active_tab: AgentConfigTab,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<Runtime>>,
    on_back_to_settings: Option<BackToSettingsCallback>,
    on_open_response_style_settings: Option<BackToSettingsCallback>,
    on_sync_cli: Option<SyncCliCallback>,
    on_mcp_changed: Option<Arc<dyn Fn() + Send + Sync>>,
    on_project_trust_saved: Option<Arc<dyn Fn(String) + Send + Sync>>,
    response_style: ResponseStyleSettings,
    registry: ProviderRegistry,
    projects: Vec<AgentConfigProjectRef>,
    sessions: Vec<AgentConfigSessionRef>,
    selected_project_id: Option<String>,
    pub(crate) files: Vec<AgentConfigFileDescriptor>,
    auto_memory_dir: Option<String>,
    pub(crate) selected_file: Option<(String, String)>,
    pub(crate) loaded_file: Option<AgentConfigFileContent>,
    loaded_file_server: Option<String>,
    pub(crate) file_draft: ComposerBuffer,
    unsaved_files: unsaved_files::UnsavedFiles,
    file_diff: Option<AgentConfigDiffResponse>,
    new_file_open: bool,
    new_file_root_idx: usize,
    new_file_path: ComposerBuffer,
    confirm_delete_file: bool,
    pub(crate) mcp_servers: Vec<AgentMcpServerItem>,
    mcp_servers_project_id: Option<String>,
    mcp_servers_loaded: bool,
    pub(crate) mcp_form_open: bool,
    mcp_editing: Option<mcp_edit::McpEditing>,
    mcp_place: Option<mcp_edit::McpPlace>,
    mcp_transport_http: bool,
    mcp_enabled: bool,
    pub(crate) mcp_name: ComposerBuffer,
    pub(crate) mcp_target: ComposerBuffer,
    pub(crate) mcp_args: ComposerBuffer,
    loaded_session_id: ComposerBuffer,
    loaded_session_config: Option<LoadedSessionAgentConfig>,
    hooks: Vec<AgentHookItem>,
    skills: Vec<AgentSkillItem>,
    project_trust: Option<ProjectSkillTrustCatalog>,
    project_trust_project_id: Option<String>,
    project_trust_draft: Vec<ProjectSkillApproval>,
    project_trust_saving: bool,
    project_trust_conflict: Option<String>,
    pub(crate) loading: bool,
    pub(crate) busy: bool,
    pub(crate) pending_cli_sync_confirm: bool,
    pub(crate) error_message: Option<String>,
    status_banner: Option<String>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) editor_scroll: ScrollHandle,
    editor_prepaint_scroll_offset: Point<Pixels>,
    pub(crate) editor_content_size: Size<Pixels>,
    editor_reveal_cursor: bool,
    active_field: Option<AgentFieldKey>,
    cursor_blink: CursorBlink,
    caret_visible: bool,
    field_geometry: HashMap<AgentFieldKey, (Bounds<Pixels>, Pixels)>,
    pub(crate) editor_bounds: Option<Bounds<Pixels>>,
    editor_caret_pos: Option<Point<Pixels>>,
    editor_lines: Vec<EditorLineMetrics>,
    editor_lines_text: String,
    pub(crate) layout_probe: Option<AgentConfigLayoutProbe>,
    request_generation: u64,
    connection_generation: u64,
}

impl Focusable for AgentConfigPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn seeded_buf(initial: &str) -> ComposerBuffer {
    let mut b = ComposerBuffer::new();
    b.replace_text_in_range(None, initial);
    b
}

impl AgentConfigPane {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            active_tab: AgentConfigTab::Files,
            client_slot: None,
            runtime: None,
            on_back_to_settings: None,
            on_open_response_style_settings: None,
            on_sync_cli: None,
            on_mcp_changed: None,
            on_project_trust_saved: None,
            response_style: ResponseStyleSettings::default(),
            registry: ProviderRegistry::default(),
            projects: Vec::new(),
            sessions: Vec::new(),
            selected_project_id: None,
            files: Vec::new(),
            auto_memory_dir: None,
            selected_file: None,
            loaded_file: None,
            loaded_file_server: None,
            file_draft: ComposerBuffer::new(),
            unsaved_files: Default::default(),
            file_diff: None,
            new_file_open: false,
            new_file_root_idx: 0,
            new_file_path: seeded_buf("rules/coding.md"),
            confirm_delete_file: false,
            mcp_servers: Vec::new(),
            mcp_servers_project_id: None,
            mcp_servers_loaded: false,
            mcp_form_open: false,
            mcp_editing: None,
            mcp_place: None,
            mcp_transport_http: false,
            mcp_enabled: true,
            mcp_name: ComposerBuffer::new(),
            mcp_target: ComposerBuffer::new(),
            mcp_args: ComposerBuffer::new(),
            loaded_session_id: ComposerBuffer::new(),
            loaded_session_config: None,
            hooks: Vec::new(),
            skills: Vec::new(),
            project_trust: None,
            project_trust_project_id: None,
            project_trust_draft: Vec::new(),
            project_trust_saving: false,
            project_trust_conflict: None,
            loading: false,
            busy: false,
            pending_cli_sync_confirm: false,
            error_message: None,
            status_banner: None,
            scroll: ScrollHandle::new(),
            editor_scroll: ScrollHandle::new(),
            editor_prepaint_scroll_offset: Point::default(),
            editor_content_size: Size::default(),
            editor_reveal_cursor: false,
            active_field: None,
            cursor_blink: CursorBlink::default(),
            caret_visible: false,
            field_geometry: HashMap::new(),
            editor_bounds: None,
            editor_caret_pos: None,
            editor_lines: Vec::new(),
            editor_lines_text: String::new(),
            layout_probe: None,
            request_generation: 0,
            connection_generation: 0,
        }
    }

    pub fn reset_connection(&mut self, cx: &mut Context<Self>) {
        self.notify_mcp_changed();
        self.close_file();
        self.connection_generation = self.connection_generation.wrapping_add(1);
        self.request_generation = self.request_generation.wrapping_add(1);
        self.loading = false;
        self.busy = false;
        self.projects.clear();
        self.sessions.clear();
        self.selected_project_id = None;
        self.files.clear();
        self.auto_memory_dir = None;
        self.selected_file = None;
        self.loaded_file = None;
        self.loaded_file_server = None;
        self.file_draft.clear();
        self.file_diff = None;
        self.new_file_open = false;
        self.confirm_delete_file = false;
        self.close_mcp_form();
        self.mcp_servers.clear();
        self.mcp_servers_project_id = None;
        self.mcp_servers_loaded = false;
        self.hooks.clear();
        self.skills.clear();
        self.clear_project_skill_trust_state();
        self.loaded_session_id.clear();
        self.loaded_session_config = None;
        self.pending_cli_sync_confirm = false;
        self.error_message = None;
        self.status_banner = None;
        self.active_field = None;
        self.reset_editor_scroll();
        cx.notify();
    }

    fn probe_children(&self, tag: &'static str, el: gpui::Div) -> gpui::Div {
        if let Some(probe) = &self.layout_probe {
            let cap = Rc::clone(probe);
            el.on_children_prepainted(move |children, _, _| {
                let mut sink = cap.borrow_mut();
                for (ix, child) in children.iter().enumerate() {
                    sink.push((format!("{tag}[{ix}]"), *child));
                }
            })
        } else {
            el
        }
    }

    fn reset_editor_scroll(&self) {
        self.editor_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
    }

    pub fn set_on_back_to_settings(&mut self, cb: BackToSettingsCallback) {
        self.on_back_to_settings = Some(cb);
    }

    pub fn set_on_open_response_style_settings(&mut self, cb: BackToSettingsCallback) {
        self.on_open_response_style_settings = Some(cb);
    }

    pub fn set_response_style(&mut self, style: ResponseStyleSettings, cx: &mut Context<Self>) {
        if self.response_style != style {
            self.response_style = style;
            cx.notify();
        }
    }

    pub fn set_on_sync_cli(&mut self, cb: SyncCliCallback) {
        self.on_sync_cli = Some(cb);
    }

    pub fn set_on_mcp_changed(&mut self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.on_mcp_changed = Some(cb);
    }

    pub(super) fn notify_mcp_changed(&self) {
        if let Some(cb) = &self.on_mcp_changed {
            cb();
        }
    }

    pub fn set_snapshot_data(&mut self, data: AgentConfigSnapshotData, cx: &mut Context<Self>) {
        self.files = data.files;
        if let Some(content) = data.loaded_file {
            let next = (content.root.clone(), content.path.clone());
            if self.selected_file.as_ref() != Some(&next) {
                self.reset_editor_scroll();
            }
            self.selected_file = Some(next);
            self.file_draft = seeded_buf(&content.content);
            self.loaded_file = Some(content);
            self.loaded_file_server = self.current_server_url();
        }
        self.mcp_servers = data.mcp_servers;
        self.mcp_servers_project_id = self.selected_project_id.clone();
        self.mcp_servers_loaded = true;
        self.hooks = data.hooks;
        self.skills = data.skills;
        self.loaded_session_config = data.loaded_session;
        cx.notify();
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
        self.reload_all(cx);
    }

    pub fn sync_workspace_context(
        &mut self,
        projects: Vec<AgentConfigProjectRef>,
        sessions: Vec<AgentConfigSessionRef>,
        active_session_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.projects = projects;
        self.sessions = sessions;
        let mut needs_reload = false;
        if let Some(pid) = self.selected_project_id.as_deref()
            && !self.projects.iter().any(|p| p.id == pid)
        {
            if self
                .selected_file
                .as_ref()
                .is_some_and(|(root, _)| unsaved_files::per_project(root))
            {
                self.close_file();
            }
            self.close_mcp_form();
            self.selected_project_id = None;
            self.clear_project_skill_trust_state();
            needs_reload = true;
        }
        let current_sid = self.loaded_session_id.text().trim().to_string();
        if !current_sid.is_empty() && !self.sessions.iter().any(|s| s.id == current_sid) {
            self.loaded_session_id.clear();
            self.loaded_session_config = None;
        }
        if self.loaded_session_id.text().trim().is_empty()
            && let Some(sid) = active_session_id
                .map(str::trim)
                .filter(|s| !s.is_empty() && self.sessions.iter().any(|sess| sess.id == *s))
                .or_else(|| self.sessions.first().map(|s| s.id.as_str()))
        {
            self.loaded_session_id.replace_text_in_range(None, sid);
        }
        if needs_reload {
            self.reload_all(cx);
            return;
        }
        cx.notify();
    }

    fn current_client(&self) -> Result<DeskClient, String> {
        crate::backend::lock_client_slot(self.client_slot.as_ref())
    }

    fn spawn_backend_task<T, F, A>(&mut self, cx: &mut Context<Self>, work: F, apply: A)
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, String>> + Send + 'static,
        A: FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    {
        let Some(runtime) = self.runtime.clone() else {
            self.error_message = Some("백엔드 런타임이 준비되지 않았습니다.".to_string());
            cx.notify();
            return;
        };
        let conn_gen = self.connection_generation;
        let (tx, rx) = async_channel::bounded::<Result<T, String>>(1);
        runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    if view.connection_generation != conn_gen {
                        return;
                    }
                    apply(view, result, cx);
                });
            }
        })
        .detach();
    }

    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        let loaded_pid = project_id.clone();
        let session_id = self.loaded_session_id.text().trim().to_string();
        self.loading = true;
        self.error_message = None;
        self.request_generation = self.request_generation.wrapping_add(1);
        let req_gen = self.request_generation;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                let pid_ref = project_id.as_deref();
                let (files_res, mcp_res, hooks_res, skills_res) = tokio::join!(
                    client.list_agent_config_files(pid_ref),
                    client.get_agent_config_mcp(pid_ref),
                    client.get_agent_config_hooks(pid_ref),
                    client.get_agent_config_skills(pid_ref),
                );
                let files = files_res.map_err(|e| e.to_string())?;
                let mcp = mcp_res.map_err(|e| e.to_string())?;
                let hooks = hooks_res.map_err(|e| e.to_string())?;
                let skills = skills_res.map_err(|e| e.to_string())?;
                let loaded_session = if session_id.is_empty() {
                    None
                } else {
                    client
                        .get_session_loaded_agent_config(&session_id)
                        .await
                        .ok()
                };
                Ok((files, mcp, hooks, skills, loaded_session))
            },
            move |view, result, cx| {
                if view.request_generation != req_gen {
                    return;
                }
                view.loading = false;
                match result {
                    Ok((files_resp, mcp_resp, hooks_resp, skills_resp, loaded_session)) => {
                        let servers = mcp_resp.normalized_servers();
                        let project_trust = skills_resp.project_trust.clone();
                        view.set_snapshot_data(
                            AgentConfigSnapshotData {
                                files: files_resp.files,
                                loaded_file: None,
                                mcp_servers: servers,
                                hooks: hooks_resp.all_hooks(),
                                skills: skills_resp.all_skills(),
                                loaded_session,
                            },
                            cx,
                        );
                        if loaded_pid == view.selected_project_id {
                            view.apply_project_skill_trust(loaded_pid.clone(), project_trust);
                        }
                        view.mcp_servers_project_id = loaded_pid;
                        view.mcp_servers_loaded = true;
                        view.auto_memory_dir = files_resp.auto_memory_dir;
                        if view.selected_file.is_none()
                            && let Some(first) = preferred_default_file(&view.files)
                        {
                            let root = first.root.clone();
                            let path = first.path.clone();
                            view.open_file(root, path, cx);
                        }
                    }
                    Err(err) => {
                        if loaded_pid == view.selected_project_id {
                            view.clear_project_skill_trust_state();
                        }
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn selected_file_is_legacy(&self) -> bool {
        self.selected_file
            .as_ref()
            .is_some_and(|(root, path)| is_legacy_file_selection(root, path, &self.files))
    }

    pub(crate) fn choose_file(&mut self, root: String, path: String, cx: &mut Context<Self>) {
        self.open_file(root, path, cx);
    }

    pub fn open_file(&mut self, root: String, path: String, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let next = (root.clone(), path.clone());
        let kept = if self.selected_file.as_ref() == Some(&next) {
            self.has_unsaved_text()
        } else {
            self.reset_editor_scroll();
            self.close_file();
            self.bring_back_unsaved_text(&root, &path)
        };
        let next_is_legacy = is_legacy_file_selection(&root, &path, &self.files);
        self.selected_file = Some(next);
        if next_is_legacy && self.active_field == Some(AgentFieldKey::FileEditor) {
            self.active_field = None;
        }
        self.confirm_delete_file = false;
        self.file_diff = None;
        self.error_message = None;
        cx.notify();
        if kept {
            return;
        }
        let project_id = self.selected_project_id.clone();
        let req_project = project_id.clone();
        let req_root = root.clone();
        let req_path = path.clone();
        let req_server = Some(client.config().base_url().to_string());

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .get_agent_config_file(&root, &path, project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                if !view.is_open(req_project.as_deref(), &req_root, &req_path) {
                    return;
                }
                match result {
                    Ok(content) => view.file_was_read(content, req_server),
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    pub(crate) fn save_current_file(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected_file_is_legacy() {
            return;
        }
        let Some((root, path)) = self.selected_file.clone() else {
            return;
        };
        let Some(expected_sha256) = self.loaded_file.as_ref().map(|f| f.sha256.clone()) else {
            self.error_message = Some(unsaved_files::FILE_NOT_READ.to_string());
            cx.notify();
            return;
        };
        if !self.file_fits() {
            cx.notify();
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let req = WriteAgentConfigFileRequest {
            root: root.clone(),
            path: path.clone(),
            content: self.file_draft.text().to_string(),
            project_id: self.selected_project_id.clone(),
            expected_sha256: Some(expected_sha256),
        };
        let sent = req.clone();
        let req_server = Some(client.config().base_url().to_string());
        self.busy = true;
        self.error_message = None;
        self.status_banner = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .put_agent_config_file(&req)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.file_was_saved(&sent, &resp.sha256, req_server);
                        view.status_banner = Some(format!(
                            "{path} 저장 완료 (sha256: {})",
                            resp.sha256.chars().take(8).collect::<String>()
                        ));
                        if view.is_open(sent.project_id.as_deref(), &root, &path) {
                            view.open_file(root, path, cx);
                        }
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn preview_current_file_diff(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected_file_is_legacy() {
            return;
        }
        let Some((root, path)) = self.selected_file.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        let body = json!({
            "root": root,
            "path": path,
            "content": self.file_draft.text(),
            "projectId": project_id,
        });
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                let post_res = client
                    .post_agent_config_diff(project_id.as_deref(), &body)
                    .await;
                match post_res {
                    Ok(d) => Ok(d),
                    Err(_) => client
                        .get_agent_config_diff(project_id.as_deref())
                        .await
                        .map_err(|e| e.to_string()),
                }
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(diff_resp) => {
                        view.file_diff = Some(diff_resp);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn new_file_roots(&self) -> Vec<String> {
        let mut roots = vec!["project".to_string(), "agentflow".to_string()];
        for root_id in self.registry.config_root_ids() {
            if !roots.iter().any(|existing| existing == root_id) {
                roots.push(root_id.to_string());
            }
        }
        roots
    }

    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
        let len = self.new_file_roots().len();
        if self.new_file_root_idx >= len {
            self.new_file_root_idx = 0;
        }
    }

    fn create_new_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let roots = self.new_file_roots();
        let root = roots[self.new_file_root_idx % roots.len()].clone();
        let path = self.new_file_path.text().trim().to_string();
        if path.is_empty() {
            self.error_message = Some("새 구성 파일 경로를 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        if root == "project" && self.selected_project_id.is_none() {
            self.error_message = Some(
                "project 루트에 파일을 만들려면 상단에서 프로젝트를 선택해 주세요.".to_string(),
            );
            cx.notify();
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let content = if path.to_ascii_lowercase().ends_with(".json") {
            "{}\n".to_string()
        } else {
            format!("# {path}\n\n")
        };
        let req = WriteAgentConfigFileRequest {
            root: root.clone(),
            path: path.clone(),
            content,
            project_id: self.selected_project_id.clone(),
            expected_sha256: None,
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .post_agent_config_file(&req)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(_) => {
                        view.new_file_open = false;
                        view.status_banner = Some(format!("새 파일 생성 완료: {root}/{path}"));
                        view.open_file(root, path, cx);
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn delete_current_file(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected_file_is_legacy() {
            return;
        }
        let Some((root, path)) = self.selected_file.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        let deleted = (project_id.clone(), root.clone());
        let path_req = path.clone();
        let req_server = Some(client.config().base_url().to_string());
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .delete_agent_config_file(&root, &path_req, project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                view.confirm_delete_file = false;
                match result {
                    Ok(_) => {
                        view.status_banner = Some(format!("{path} 파일을 삭제했습니다."));
                        view.file_was_deleted(deleted.0.as_deref(), &deleted.1, &path, req_server);
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn reset_all_mcp(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .delete_agent_config_mcp(project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                view.notify_mcp_changed();
                match result {
                    Ok(_) => {
                        view.mcp_servers.clear();
                        view.status_banner = Some("MCP 구성 파일을 초기화했습니다.".to_string());
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn load_session_config(&mut self, session_id: String, cx: &mut Context<Self>) {
        let sid = session_id.trim().to_string();
        if sid.is_empty() {
            self.error_message = Some("조회할 세션 ID를 입력하거나 선택해 주세요.".to_string());
            cx.notify();
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.loaded_session_id = seeded_buf(&sid);
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .get_session_loaded_agent_config(&sid)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(cfg) => {
                        view.loaded_session_config = Some(cfg);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn sync_to_installed_clis(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.pending_cli_sync_confirm = false;
        let project_id = self.selected_project_id.clone();
        if let Some(cb) = &self.on_sync_cli {
            self.busy = true;
            self.error_message = None;
            self.status_banner = None;
            cx.notify();
            cb(project_id);
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        self.status_banner = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .sync_agent_config_to_cli(project_id.as_deref(), None)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.apply_cli_sync_result(None, result, cx);
            },
        );
    }

    pub fn apply_cli_sync_result(
        &mut self,
        _project_id: Option<&str>,
        result: Result<AgentConfigSyncCliResponse, String>,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        self.pending_cli_sync_confirm = false;
        match result {
            Ok(resp) => match format_cli_sync_banner(&self.registry, &resp) {
                Ok(msg) => {
                    self.error_message = None;
                    self.status_banner = Some(msg);
                    if self.client_slot.is_some() {
                        self.reload_all(cx);
                    }
                }
                Err(err) => {
                    self.status_banner = None;
                    self.error_message = Some(err);
                }
            },
            Err(err) => {
                self.status_banner = None;
                self.error_message = Some(err);
            }
        }
        cx.notify();
    }

    pub fn import_legacy_to_primary(
        &mut self,
        legacy_root: String,
        legacy_path: String,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let project_id = self.selected_project_id.clone();
        let legacy_path_display = legacy_path.clone();
        self.busy = true;
        self.error_message = None;
        self.status_banner = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                let legacy = client
                    .get_agent_config_file(&legacy_root, &legacy_path, project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())?;
                if !legacy.exists {
                    return Err(format!("{legacy_path} 파일이 존재하지 않습니다."));
                }
                let primary = client
                    .get_agent_config_file("agentflow", "INSTRUCTIONS.md", project_id.as_deref())
                    .await
                    .map_err(|e| e.to_string())?;
                match merge_imported_instructions(&primary.content, &legacy_path, &legacy.content) {
                    Ok(merged) => {
                        let req = WriteAgentConfigFileRequest {
                            root: "agentflow".to_string(),
                            path: "INSTRUCTIONS.md".to_string(),
                            content: merged,
                            project_id,
                            expected_sha256: (!primary.sha256.is_empty()).then_some(primary.sha256),
                        };
                        let resp = client
                            .put_agent_config_file(&req)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok((true, resp.sha256))
                    }
                    Err(ImportInstructionsError::EmptySource) => {
                        Err(format!("가져올 {legacy_path} 내용이 비어 있습니다."))
                    }
                    Err(ImportInstructionsError::AlreadyIncluded) => {
                        Ok((false, primary.sha256))
                    }
                }
            },
            move |view, result, cx| {
                view.busy = false;
                match result {
                    Ok((changed, _)) => {
                        view.file_diff = None;
                        let kept_text = view.has_text_not_saved("agentflow", "INSTRUCTIONS.md");
                        view.status_banner = Some(if changed && kept_text {
                            format!("{legacy_path_display} 내용을 공통 지침(INSTRUCTIONS.md)으로 가져왔습니다. 저장하지 않은 글이 있어 그 글을 보여 줍니다. 되돌리기를 누르면 가져온 내용이 보입니다.")
                        } else if changed {
                            format!("{legacy_path_display} 내용을 공통 지침(INSTRUCTIONS.md)으로 가져왔습니다.")
                        } else {
                            format!("{legacy_path_display} 내용이 이미 공통 지침에 포함되어 있습니다.")
                        });
                        view.open_file("agentflow".to_string(), "INSTRUCTIONS.md".to_string(), cx);
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn active_composer(&self) -> Option<&ComposerBuffer> {
        match self.active_field? {
            AgentFieldKey::FileEditor => Some(&self.file_draft),
            AgentFieldKey::NewFilePath => Some(&self.new_file_path),
            AgentFieldKey::McpName => Some(&self.mcp_name),
            AgentFieldKey::McpTarget => Some(&self.mcp_target),
            AgentFieldKey::McpArgs => Some(&self.mcp_args),
            AgentFieldKey::LoadedSessionId => Some(&self.loaded_session_id),
        }
    }

    fn active_composer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        match self.active_field? {
            AgentFieldKey::FileEditor => self.loaded_file.is_some().then_some(&mut self.file_draft),
            AgentFieldKey::NewFilePath => Some(&mut self.new_file_path),
            AgentFieldKey::McpName => Some(&mut self.mcp_name),
            AgentFieldKey::McpTarget => Some(&mut self.mcp_target),
            AgentFieldKey::McpArgs => Some(&mut self.mcp_args),
            AgentFieldKey::LoadedSessionId => Some(&mut self.loaded_session_id),
        }
    }

    fn focus_field(&mut self, key: AgentFieldKey, window: &mut Window, cx: &mut Context<Self>) {
        self.active_field = Some(key);
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn editor_page_lines(&self) -> usize {
        let vp_h = f32::from(self.editor_scroll.bounds().size.height);
        if vp_h > EDITOR_LINE_HEIGHT_PX {
            ((vp_h - EDITOR_TOP_PAD_PX * 2.0) / EDITOR_LINE_HEIGHT_PX)
                .floor()
                .max(1.0) as usize
        } else {
            ((420.0 - EDITOR_TOP_PAD_PX * 2.0) / EDITOR_LINE_HEIGHT_PX).floor() as usize
        }
    }

    fn sync_editor_scroll_to_cursor(&mut self) {
        let text = self.file_draft.text();
        let cursor = floor_char_boundary(text, self.file_draft.selected_range().end);
        let (row, col_bytes) = line_col_for_offset(text, cursor);
        let line_count = text.split('\n').count().max(1);
        let content_h = line_count as f32 * EDITOR_LINE_HEIGHT_PX + EDITOR_TOP_PAD_PX * 2.0;
        let shaped_x = self
            .editor_lines
            .get(row)
            .map(|line| {
                let col = col_bytes.min(line.clean_len);
                f32::from(line.shaped.x_for_index(col))
            })
            .unwrap_or(0.0);
        let content_w = f32::from(self.editor_content_size.width);
        self.reveal_editor_cursor(row, shaped_x, content_w, content_h);
    }

    fn reveal_editor_cursor(&mut self, row: usize, shaped_x: f32, content_w: f32, content_h: f32) {
        let vp_size = self.editor_scroll.bounds().size;
        let line_count = self.file_draft.text().split('\n').count().max(1);
        let default_vp_h = (line_count as f32 * EDITOR_LINE_HEIGHT_PX + EDITOR_TOP_PAD_PX * 2.0)
            .clamp(240.0, 420.0);
        let vp_h = if f32::from(vp_size.height) > 0.0 {
            f32::from(vp_size.height)
        } else {
            default_vp_h
        };
        let total_h = content_h.max(vp_h);
        let max_scroll_y = (total_h - vp_h)
            .max(f32::from(self.editor_scroll.max_offset().height))
            .max(0.0);
        let offset = self.editor_scroll.offset();
        let mut scroll_top = (-f32::from(offset.y)).clamp(0.0, max_scroll_y);

        let caret_top = EDITOR_TOP_PAD_PX + row as f32 * EDITOR_LINE_HEIGHT_PX;
        let caret_bottom = caret_top + EDITOR_LINE_HEIGHT_PX;
        if caret_top < scroll_top + EDITOR_TOP_PAD_PX {
            scroll_top = if row == 0 {
                0.0
            } else {
                (caret_top - EDITOR_TOP_PAD_PX).max(0.0)
            };
        } else if caret_bottom > scroll_top + vp_h - EDITOR_TOP_PAD_PX {
            scroll_top = (caret_bottom + EDITOR_TOP_PAD_PX - vp_h).clamp(0.0, max_scroll_y);
        }

        let vp_w = f32::from(vp_size.width);
        let mut next_x = f32::from(offset.x);
        if vp_w > 0.0 {
            let total_w = content_w.max(vp_w);
            let max_scroll_x = (total_w - vp_w)
                .max(f32::from(self.editor_scroll.max_offset().width))
                .max(0.0);
            let mut scroll_left = (-f32::from(offset.x)).clamp(0.0, max_scroll_x);
            let caret_x = EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX + shaped_x;
            if caret_x < scroll_left + EDITOR_TEXT_PAD_X_PX {
                scroll_left = if shaped_x <= 0.0 {
                    0.0
                } else {
                    (caret_x - EDITOR_TEXT_PAD_X_PX).max(0.0)
                };
            } else if caret_x + 2.0 > scroll_left + vp_w - EDITOR_TEXT_PAD_X_PX {
                scroll_left = (caret_x + EDITOR_TEXT_PAD_X_PX - vp_w).clamp(0.0, max_scroll_x);
            }
            next_x = -scroll_left;
        }

        self.editor_scroll
            .set_offset(gpui::point(px(next_x), px(-scroll_top)));
    }

    pub(crate) fn focus_editor_at_point(
        &mut self,
        pos: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_file_is_legacy() {
            return;
        }
        self.focus_field(AgentFieldKey::FileEditor, window, cx);
        if let Some(point) = pos
            && let Some(offset) = self.editor_byte_offset_for_point(point)
        {
            self.file_draft.set_cursor_utf8(offset);
            self.editor_reveal_cursor = true;
            self.sync_editor_scroll_to_cursor();
            cx.notify();
        }
    }

    pub(crate) fn handle_editor_scroll_wheel(
        &mut self,
        event: &gpui::ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let max_offset = self.editor_scroll.max_offset();
        let has_y_overflow = max_offset.height > px(0.0);
        let has_x_overflow = max_offset.width > px(0.0);
        let delta = event.delta.pixel_delta(window.line_height());

        let mut clamped = self.editor_scroll.offset();
        clamped.x = clamped.x.clamp(-max_offset.width, px(0.0));
        clamped.y = clamped.y.clamp(-max_offset.height, px(0.0));
        self.editor_scroll.set_offset(clamped);

        let wants_y = delta.y != px(0.0);
        let wants_x = delta.x != px(0.0);
        let intercepted = (wants_y && has_y_overflow) || (wants_x && has_x_overflow);
        if intercepted {
            cx.stop_propagation();
        }
        intercepted
    }

    fn effective_editor_bounds(&self) -> Option<Bounds<Pixels>> {
        let mut bounds = self.editor_bounds?;
        bounds.origin += self.editor_scroll.offset() - self.editor_prepaint_scroll_offset;
        Some(bounds)
    }

    pub fn editor_byte_offset_for_point(&self, point: Point<Pixels>) -> Option<usize> {
        let bounds = self.effective_editor_bounds()?;
        let text = self.file_draft.text();
        if self.editor_lines.is_empty() {
            return Some(0);
        }
        let rel_y = ((point.y - bounds.top() - px(EDITOR_TOP_PAD_PX)) / px(EDITOR_LINE_HEIGHT_PX))
            .floor()
            .max(0.0) as usize;
        if rel_y >= self.editor_lines.len() {
            return Some(text.len());
        }
        let line = &self.editor_lines[rel_y];
        let rel_x = (point.x - bounds.left() - px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX))
            .max(px(0.0));
        let col = line.shaped.closest_index_for_x(rel_x).min(line.clean_len);
        Some(floor_char_boundary(text, line.byte_start + col))
    }

    fn on_paste(&mut self, _: &AgentConfigPaste, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let is_multiline = self.active_field == Some(AgentFieldKey::FileEditor);
        let clean = if is_multiline {
            text.replace("\r\n", "\n")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(None, &clean);
            if is_multiline {
                self.editor_reveal_cursor = true;
                self.sync_editor_scroll_to_cursor();
            }
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_copy(&mut self, _: &AgentConfigCopy, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(buf) = self.active_composer() else {
            return;
        };
        let sel = buf.selected_range();
        let text = if sel.is_empty() {
            buf.text().to_string()
        } else {
            buf.text()[sel].to_string()
        };
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_field else {
            return;
        };
        if is_primary_shortcut_modifier(&event.keystroke.modifiers) {
            match event.keystroke.key.as_str() {
                "s" | "S" if active == AgentFieldKey::FileEditor => {
                    self.save_current_file(cx);
                    cx.stop_propagation();
                    return;
                }
                "a" | "A" => {
                    if let Some(buf) = self.active_composer_mut() {
                        buf.select_all();
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                "v" | "V" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let clean = if active == AgentFieldKey::FileEditor {
                            text.replace("\r\n", "\n")
                        } else {
                            text.replace(['\r', '\n'], " ")
                        };
                        if let Some(buf) = self.active_composer_mut() {
                            buf.replace_text_in_range(None, &clean);
                            if active == AgentFieldKey::FileEditor {
                                self.editor_reveal_cursor = true;
                                self.sync_editor_scroll_to_cursor();
                            }
                            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                "c" | "C" => {
                    if let Some(buf) = self.active_composer() {
                        let sel = buf.selected_range();
                        let copied = if sel.is_empty() {
                            buf.text().to_string()
                        } else {
                            buf.text()[sel].to_string()
                        };
                        if !copied.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied));
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        let page_step = if active == AgentFieldKey::FileEditor {
            self.editor_page_lines() as isize
        } else {
            1
        };
        let handled = match event.keystroke.key.as_str() {
            "enter" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.insert_newline();
                    true
                } else {
                    false
                }
            }
            "up" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    let next = move_cursor_vertical(buf.text(), buf.selected_range().end, -1);
                    buf.set_cursor_utf8(next);
                    true
                } else {
                    false
                }
            }
            "down" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    let next = move_cursor_vertical(buf.text(), buf.selected_range().end, 1);
                    buf.set_cursor_utf8(next);
                    true
                } else {
                    false
                }
            }
            "pageup" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    let next =
                        move_cursor_vertical(buf.text(), buf.selected_range().end, -page_step);
                    buf.set_cursor_utf8(next);
                    true
                } else {
                    false
                }
            }
            "pagedown" if active == AgentFieldKey::FileEditor => {
                if let Some(buf) = self.active_composer_mut() {
                    let next =
                        move_cursor_vertical(buf.text(), buf.selected_range().end, page_step);
                    buf.set_cursor_utf8(next);
                    true
                } else {
                    false
                }
            }
            "backspace" => self
                .active_composer_mut()
                .is_some_and(ComposerBuffer::backspace),
            "delete" => self
                .active_composer_mut()
                .is_some_and(ComposerBuffer::delete),
            "left" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_left();
                    true
                } else {
                    false
                }
            }
            "right" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_right();
                    true
                } else {
                    false
                }
            }
            "home" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_home();
                    true
                } else {
                    false
                }
            }
            "end" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_end();
                    true
                } else {
                    false
                }
            }
            "escape" => {
                self.active_field = None;
                true
            }
            _ => false,
        };
        if handled {
            if active == AgentFieldKey::FileEditor
                && self.active_field == Some(AgentFieldKey::FileEditor)
            {
                self.editor_reveal_cursor = true;
                self.sync_editor_scroll_to_cursor();
            }
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn render_small_input(
        &self,
        spec: SmallInputSpec,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let SmallInputSpec {
            id,
            key,
            label,
            placeholder,
        } = spec;
        let is_active = self.active_field == Some(key);
        let is_focused = self.focus_handle.is_focused(window);
        let buf = match key {
            AgentFieldKey::FileEditor => &self.file_draft,
            AgentFieldKey::NewFilePath => &self.new_file_path,
            AgentFieldKey::McpName => &self.mcp_name,
            AgentFieldKey::McpTarget => &self.mcp_target,
            AgentFieldKey::McpArgs => &self.mcp_args,
            AgentFieldKey::LoadedSessionId => &self.loaded_session_id,
        };
        self.probe_children(
            "small-input",
            div()
                .flex_1()
                .min_w(px(dim::legacy::D180))
                .max_w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg3))
                        .child(label),
                )
                .child(
                    div()
                        .id(id)
                        .w_full()
                        .min_w_0()
                        .h(px(component_size::CONTROL_MD))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(if is_active {
                            palette.active_border()
                        } else {
                            rgba(palette.line2)
                        })
                        .overflow_hidden()
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.focus_field(key, window, cx);
                            }),
                        )
                        .child(AgentSingleLineInputHook {
                            view: cx.entity(),
                            key,
                            palette,
                            placeholder,
                            text: buf.text().to_string(),
                            selected: buf.selected_range(),
                            marked: buf.marked_range(),
                            is_active,
                            focused: is_focused && self.caret_visible,
                        }),
                ),
        )
    }

    fn render_policy_notice_banner(
        &self,
        probe_tag: &'static str,
        icon: IconName,
        tone: StatusTone,
        message: &'static str,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let (tone_fg, tone_bg, tone_border) = palette.badge_colors(tone);
        self.probe_children(
            probe_tag,
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::legacy::PX9))
                .rounded(px(radius::LG))
                .bg(tone_bg)
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(tone_border)
                .flex()
                .items_start()
                .gap(px(space::legacy::PX9))
                .child(
                    div()
                        .flex_shrink_0()
                        .pt(px(space::S0_5U))
                        .child(icon_svg(icon, 14.0, tone_fg)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D200))
                        .max_w_full()
                        .text_size(px(type_scale::legacy::T12))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg))
                        .child(message),
                ),
        )
    }

    fn render_files_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let dirty = self.has_unsaved_text();
        let exists = self.loaded_file.as_ref().is_some_and(|f| f.exists);
        let is_default = self.loaded_file.as_ref().is_some_and(|f| f.is_default);
        let new_file_roots = self.new_file_roots();
        let new_root = new_file_roots[self.new_file_root_idx % new_file_roots.len()].clone();
        let new_root_count = new_file_roots.len();

        let mut root = render_fixed_section_column();
        root = root.child(self.render_policy_notice_banner(
            "files-cli-sync-notice",
            IconName::Alert,
            StatusTone::Needs,
            CLI_SYNC_DEFAULT_PROFILE_NOTICE,
            palette,
        ));

        let on_open_style = self
            .on_open_response_style_settings
            .clone()
            .or_else(|| self.on_back_to_settings.clone());
        let style_summary = format_response_style_summary(&self.response_style, &self.registry);
        root = root.child(
            self.probe_children(
                "files-response-style-bar",
                well_surface(palette)
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX9))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D200))
                            .max_w_full()
                            .text_size(px(type_scale::legacy::T12))
                            .line_height(px(type_scale::legacy::LH_17_5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .child(style_summary),
                    )
                    .child(render_action_chip(
                        "agent-cfg-change-response-style",
                        "말투 변경",
                        on_open_style.is_some(),
                        palette,
                        move |_, window, cx| {
                            if let Some(cb) = &on_open_style {
                                cb(window, cx);
                            }
                        },
                    )),
            ),
        );

        if self.new_file_open {
            root = root.child(
                card_surface(palette)
                    .w_full()
                    .p(px(space::S3_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(
                        render_wrap_row_between_fit()
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("새 에이전트 구성 파일 만들기"),
                            )
                            .child(render_action_chip(
                                "agent-new-file-root",
                                &format!("루트: {new_root}"),
                                !self.busy,
                                palette,
                                cx.listener(move |this, _, _, cx| {
                                    this.new_file_root_idx =
                                        (this.new_file_root_idx + 1) % new_root_count;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap(px(space::S2_5U))
                            .child(self.render_small_input(
                                SmallInputSpec {
                                    id: "agent-new-file-path",
                                    key: AgentFieldKey::NewFilePath,
                                    label: "상대 경로 (예: rules/coding.md, CLAUDE.md, AGENTS.md)",
                                    placeholder: "rules/coding.md",
                                },
                                palette,
                                window,
                                cx,
                            ))
                            .child(render_action_chip(
                                "agent-new-file-cancel",
                                "취소",
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.new_file_open = false;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("agent-new-file-submit")
                                    .px(px(space::S3U))
                                    .py(px(space::legacy::PX7))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.create_new_file(cx);
                                            },
                                        ))
                                    })
                                    .child("생성"),
                            ),
                    ),
            );
        }

        let mut list_col = div()
            .w(px(dim::legacy::D250))
            .min_w(px(dim::legacy::D220))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                self.probe_children(
                    "files-list-hdr",
                    render_row_between_tight()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D80))
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg2))
                                .child("공통 지침"),
                        )
                        .child(render_action_chip(
                            "agent-open-new-file",
                            "+ 새 파일",
                            !self.busy,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.new_file_open = !this.new_file_open;
                                cx.notify();
                            }),
                        )),
                ),
            );

        if self.files.is_empty() {
            list_col = list_col.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S2_5U))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child("감지된 구성 파일이 없습니다."),
            );
        } else {
            let mut primary_indices = Vec::new();
            let mut other_indices = Vec::new();
            let mut legacy_indices = Vec::new();
            for (ix, file) in self.files.iter().enumerate() {
                if file.is_primary() {
                    primary_indices.push(ix);
                } else if file.is_legacy() {
                    legacy_indices.push(ix);
                } else {
                    other_indices.push(ix);
                }
            }
            for ix in primary_indices.into_iter().chain(other_indices) {
                list_col =
                    list_col.child(self.render_file_list_card(ix, &self.files[ix], palette, cx));
            }
            if !legacy_indices.is_empty() {
                let mut legacy_box = well_surface(palette)
                    .w_full()
                    .p(px(space::S2_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        self.probe_children(
                            "files-legacy-hdr",
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg3))
                                .child("기존 CLI 지침 가져오기"),
                        ),
                    );
                for ix in legacy_indices {
                    legacy_box = legacy_box.child(self.render_legacy_import_row(
                        ix,
                        &self.files[ix],
                        palette,
                        cx,
                    ));
                }
                list_col = list_col.child(legacy_box);
            }
        }

        if let Some(dir) = self.auto_memory_dir.as_deref() {
            list_col = list_col.child(
                div()
                    .w_full()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg4))
                    .child(format!("자동 메모리: {dir}")),
            );
        }

        let mut editor_col = card_surface(palette)
            .flex_1()
            .min_w(px(dim::legacy::D280))
            .p(px(space::S3_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U));

        if let Some((sel_root, sel_path)) = &self.selected_file {
            let header_label = format_file_header_label(
                sel_root,
                sel_path,
                self.selected_project_id.as_deref(),
                &self.files,
            );
            let sel_is_primary = is_primary_file_selection(sel_root, sel_path, &self.files);
            let sel_is_legacy = is_legacy_file_selection(sel_root, sel_path, &self.files);
            let loaded_is_empty = self
                .loaded_file
                .as_ref()
                .is_none_or(|f| f.content.trim().is_empty());
            let is_empty_primary = sel_is_primary && !exists && loaded_is_empty;
            let import_root = sel_root.clone();
            let import_path = sel_path.clone();
            let mut toolbar = self.probe_children(
                "files-toolbar",
                render_wrap_row_between()
                    .child(
                        self.probe_children(
                            "files-toolbar-left",
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D160))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(truncate_utf8_preview(&header_label, 42, "…")),
                                )
                                .when(sel_is_primary, |row| {
                                    row.child(wrapping_neutral_chip(
                                        palette,
                                        format_common_instructions_subtitle(&self.registry),
                                    ))
                                })
                                .when(sel_is_legacy, |row| {
                                    row.child(wrapping_neutral_chip(
                                        palette,
                                        "읽기 전용 · 기존 CLI 참고 파일",
                                    ))
                                })
                                .when(is_empty_primary, |row| {
                                    row.child(status_pill(
                                        palette,
                                        "○",
                                        "비어 있음",
                                        StatusTone::Idle,
                                    ))
                                })
                                .when(!is_empty_primary && is_default, |row| {
                                    row.child(status_pill(
                                        palette,
                                        "✓",
                                        "기본 내장",
                                        StatusTone::Done,
                                    ))
                                })
                                .when(
                                    !sel_is_legacy && !exists && !is_default && !is_empty_primary,
                                    |row| row.child(neutral_chip(palette, "새 파일")),
                                )
                                .when(!sel_is_legacy && dirty, |row| {
                                    row.child(status_pill(
                                        palette,
                                        "●",
                                        "수정됨",
                                        StatusTone::Needs,
                                    ))
                                }),
                        ),
                    )
                    .child(
                        self.probe_children(
                            "files-toolbar-actions",
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .when(sel_is_legacy && exists, |row| {
                                    row.child(render_action_chip(
                                        "agent-file-import-primary",
                                        "공통 지침으로 가져오기",
                                        !self.busy,
                                        palette,
                                        cx.listener(move |this, _, _, cx| {
                                            this.import_legacy_to_primary(
                                                import_root.clone(),
                                                import_path.clone(),
                                                cx,
                                            );
                                        }),
                                    ))
                                })
                                .when(!sel_is_legacy, |row| {
                                    row.child(render_action_chip(
                                        "agent-file-revert",
                                        "되돌리기",
                                        dirty && !self.busy,
                                        palette,
                                        cx.listener(|this, _, _, cx| {
                                            if let Some(loaded) = &this.loaded_file {
                                                this.file_draft = seeded_buf(&loaded.content);
                                                this.file_diff = None;
                                                cx.notify();
                                            }
                                            if let Some((root, path)) = this.selected_file.clone() {
                                                this.open_file(root, path, cx);
                                            }
                                        }),
                                    ))
                                    .child(render_action_chip(
                                        "agent-file-diff",
                                        "변경 비교",
                                        !self.busy,
                                        palette,
                                        cx.listener(|this, _, _, cx| {
                                            this.preview_current_file_diff(cx);
                                        }),
                                    ))
                                    .when(exists, |row| {
                                        row.child(
                                            div()
                                                .id("agent-file-delete")
                                                .px(px(space::legacy::PX9))
                                                .py(px(space::legacy::PX5))
                                                .rounded(px(radius::MD))
                                                .bg(danger_bg)
                                                .border(px(crate::theme::border::HAIRLINE))
                                                .border_color(danger_border)
                                                .text_size(px(type_scale::legacy::T11_5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(danger_fg)
                                                .whitespace_nowrap()
                                                .flex_shrink_0()
                                                .when(!self.busy, |d| {
                                                    d.cursor_pointer().on_click(cx.listener(
                                                        |this, _, _, cx| {
                                                            if this.confirm_delete_file {
                                                                this.delete_current_file(cx);
                                                            } else {
                                                                this.confirm_delete_file = true;
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                                })
                                                .child(if self.confirm_delete_file {
                                                    "삭제 확인"
                                                } else {
                                                    "삭제"
                                                }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("agent-file-save")
                                            .px(px(space::S3U))
                                            .py(px(space::S1_5U))
                                            .rounded(px(radius::MD))
                                            .bg(action_bg)
                                            .text_size(px(type_scale::legacy::T11_5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(action_fg)
                                            .whitespace_nowrap()
                                            .flex_shrink_0()
                                            .when(!self.busy, |d| {
                                                d.cursor_pointer().on_click(cx.listener(
                                                    |this, _, _, cx| {
                                                        this.save_current_file(cx);
                                                    },
                                                ))
                                            })
                                            .child("저장"),
                                    )
                                }),
                        ),
                    ),
            );
            if !sel_is_legacy && self.confirm_delete_file {
                toolbar = toolbar.child(render_action_chip(
                    "agent-file-delete-cancel",
                    "삭제 취소",
                    true,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.confirm_delete_file = false;
                        cx.notify();
                    }),
                ));
            }
            editor_col = editor_col.child(toolbar);

            if sel_is_primary && !exists && self.file_draft.text().trim().is_empty() {
                editor_col = editor_col.child(
                    self.probe_children(
                        "files-empty-instructions-hint",
                        well_surface(palette)
                            .w_full()
                            .flex_shrink_0()
                            .px(px(space::S2_5U))
                            .py(px(space::S2U))
                            .text_size(px(type_scale::legacy::T11_5))
                            .line_height(px(type_scale::legacy::LH_17))
                            .text_color(rgb(palette.fg2))
                            .child(format_empty_primary_instructions_hint(&self.registry)),
                    ),
                );
            }

            let editor_active =
                !sel_is_legacy && self.active_field == Some(AgentFieldKey::FileEditor);
            let editor_focused = self.focus_handle.is_focused(window);
            let line_count = self.file_draft.text().split('\n').count().max(1);
            let viewport_height = (line_count as f32 * EDITOR_LINE_HEIGHT_PX
                + EDITOR_TOP_PAD_PX * 2.0)
                .clamp(240.0, 420.0);

            if sel_is_legacy {
                let preview_text = self.file_draft.text().to_string();
                let empty_preview = preview_text.trim().is_empty();
                editor_col = editor_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(rgba(palette.line2))
                        .overflow_hidden()
                        .child(
                            div()
                                .id("agent-legacy-preview")
                                .block()
                                .w_full()
                                .min_w_0()
                                .h(px(viewport_height))
                                .overflow_scroll()
                                .track_scroll(&self.editor_scroll)
                                .on_scroll_wheel(cx.listener(|this, event, window, cx| {
                                    let _ = this.handle_editor_scroll_wheel(event, window, cx);
                                }))
                                .p(px(space::S3U))
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::legacy::T12))
                                .line_height(px(EDITOR_LINE_HEIGHT_PX))
                                .text_color(if empty_preview {
                                    rgb(palette.fg4)
                                } else {
                                    rgb(palette.fg2)
                                })
                                .child(if empty_preview {
                                    "아직 생성되지 않았거나 내용이 비어 있는 기존 CLI 파일입니다."
                                        .to_string()
                                } else {
                                    preview_text
                                }),
                        ),
                );
            } else {
                editor_col = editor_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(if editor_active {
                            palette.active_border()
                        } else {
                            rgba(palette.line2)
                        })
                        .overflow_hidden()
                        .child(
                            div()
                                .id("agent-markdown-editor")
                                .block()
                                .w_full()
                                .min_w_0()
                                .h(px(viewport_height))
                                .overflow_scroll()
                                .track_scroll(&self.editor_scroll)
                                .cursor_text()
                                .on_scroll_wheel(cx.listener(|this, event, window, cx| {
                                    let _ = this.handle_editor_scroll_wheel(event, window, cx);
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        |this, event: &gpui::MouseDownEvent, window, cx| {
                                            this.focus_editor_at_point(
                                                Some(event.position),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                                .child(AgentMultilineEditorHook {
                                    view: cx.entity(),
                                    palette,
                                    text: self.file_draft.text().to_string(),
                                    placeholder: if sel_is_primary && !exists {
                                        Some("추가 공통 지침을 입력하세요 (비워 두면 선택한 응답 말투만 적용)")
                                    } else {
                                        None
                                    },
                                    selected: self.file_draft.selected_range(),
                                    marked: self.file_draft.marked_range(),
                                    is_active: editor_active,
                                    focused: editor_focused && self.caret_visible,
                                    viewport_height_px: viewport_height,
                                    reveal_cursor: self.editor_reveal_cursor,
                                }),
                        ),
                );
            }

            if let Some(diff_resp) = &self.file_diff {
                let diff_text = if !diff_resp.diff.trim().is_empty() {
                    diff_resp.diff.clone()
                } else {
                    "변경 diff 미리보기가 비어 있거나 서버가 최소 응답을 반환했습니다.".to_string()
                };
                editor_col = editor_col.child(
                    well_surface(palette)
                        .w_full()
                        .min_w_0()
                        .p(px(space::S2_5U))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(diff_text),
                );
            }
        } else {
            editor_col = editor_col.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::legacy::PX18))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("왼쪽에서 구성 파일을 선택하면 Markdown 내용을 조회하고 편집할 수 있습니다."),
            );
        }

        self.probe_children(
            "files-tab",
            root.child(
                self.probe_children(
                    "files-split",
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(px(space::S3_5U))
                        .child(self.probe_children("files-list-col", list_col))
                        .child(editor_col),
                ),
            ),
        )
    }

    fn render_file_list_card(
        &self,
        ix: usize,
        file: &AgentConfigFileDescriptor,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let selected = self
            .selected_file
            .as_ref()
            .is_some_and(|(r, p)| r == &file.root && p == &file.path);
        let r = file.root.clone();
        let p = file.path.clone();
        let is_primary = file.is_primary();
        let is_selected_with_content = selected
            && self
                .loaded_file
                .as_ref()
                .is_some_and(|f| !f.content.trim().is_empty());
        let show_empty_primary = is_primary && !file.exists && !is_selected_with_content;
        let kept_text = self.has_kept_text(&file.root, &file.path);
        let title_text = if is_primary {
            "공통 지침".to_string()
        } else {
            truncate_utf8_preview(file.display_title(), 28, "…")
        };

        div()
            .w_full()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX9))
            .rounded(px(radius::MD))
            .bg(if selected {
                rgb(palette.s2)
            } else {
                rgb(palette.sunk)
            })
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(if selected {
                palette.active_border()
            } else {
                rgba(palette.line)
            })
            .flex()
            .flex_col()
            .gap(px(space::legacy::PX5))
            .child(
                div()
                    .id(("agent-file-row", ix))
                    .w_full()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_file(r.clone(), p.clone(), cx);
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        self.probe_children(
                            "files-row-hdr",
                            render_row_between_tight()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(dim::legacy::D100))
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if file.exists || is_primary {
                                            rgb(palette.fg)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .child(title_text),
                                )
                                .child(status_pill(
                                    palette,
                                    if kept_text {
                                        "●"
                                    } else if file.exists
                                        || (!show_empty_primary && file.is_default == Some(true))
                                    {
                                        "✓"
                                    } else if show_empty_primary {
                                        "○"
                                    } else {
                                        "+"
                                    },
                                    if kept_text {
                                        "수정됨"
                                    } else if file.exists {
                                        "있음"
                                    } else if show_empty_primary {
                                        "비어 있음"
                                    } else if file.is_default == Some(true) {
                                        "기본 내장"
                                    } else {
                                        "미생성"
                                    },
                                    if kept_text {
                                        StatusTone::Needs
                                    } else if file.exists
                                        || (!show_empty_primary && file.is_default == Some(true))
                                    {
                                        StatusTone::Done
                                    } else {
                                        StatusTone::Idle
                                    },
                                )),
                        ),
                    )
                    .when(is_primary, |col| {
                        col.child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg2))
                                .child(format_common_instructions_subtitle(&self.registry)),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child(if is_primary {
                                format!(
                                    "{} · {}",
                                    file.path,
                                    format_scope_label_ko(file.resolved_scope())
                                )
                            } else {
                                format!(
                                    "{} · {}",
                                    format_provider_label_ko(
                                        &self.registry,
                                        file.resolved_provider()
                                    ),
                                    format_scope_label_ko(file.resolved_scope())
                                )
                            }),
                    ),
            )
    }

    fn render_legacy_import_row(
        &self,
        ix: usize,
        file: &AgentConfigFileDescriptor,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let selected = self
            .selected_file
            .as_ref()
            .is_some_and(|(r, p)| r == &file.root && p == &file.path);
        let r_open = file.root.clone();
        let p_open = file.path.clone();
        let r_import = file.root.clone();
        let p_import = file.path.clone();
        let title_text = truncate_utf8_preview(file.display_title(), 26, "…");

        div()
            .w_full()
            .px(px(space::S2U))
            .py(px(space::legacy::PX7))
            .rounded(px(radius::MD))
            .bg(if selected {
                rgb(palette.s2)
            } else {
                rgb(palette.s1)
            })
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(if selected {
                palette.active_border()
            } else {
                rgba(palette.line)
            })
            .flex()
            .flex_col()
            .gap(px(space::legacy::PX5))
            .child(
                div()
                    .id(("agent-legacy-row", ix))
                    .w_full()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_file(r_open.clone(), p_open.clone(), cx);
                    }))
                    .child(
                        self.probe_children(
                            "files-row-hdr",
                            render_row_between_tight()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(dim::legacy::D90))
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if file.exists {
                                            rgb(palette.fg)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .child(title_text),
                                )
                                .child(status_pill(
                                    palette,
                                    if file.exists { "✓" } else { "○" },
                                    if file.exists { "있음" } else { "없음" },
                                    if file.exists {
                                        StatusTone::Done
                                    } else {
                                        StatusTone::Idle
                                    },
                                )),
                        ),
                    ),
            )
            .when(file.exists, |row| {
                row.child(
                    self.probe_children(
                        "files-legacy-actions",
                        div()
                            .w_full()
                            .flex()
                            .justify_end()
                            .child(render_action_chip(
                                ("agent-import-legacy", ix),
                                "공통 지침으로 가져오기",
                                !self.busy,
                                palette,
                                cx.listener(move |this, _, _, cx| {
                                    this.import_legacy_to_primary(
                                        r_import.clone(),
                                        p_import.clone(),
                                        cx,
                                    );
                                }),
                            )),
                    ),
                )
            })
    }

    fn render_mcp_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut root = render_fixed_section_column();
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        root = root.child(
            self.probe_children(
                "mcp-hdr",
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        render_fill_column_wide()
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("MCP 서버 구성 (.mcp.json / agent-config-mcp.json)"),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child("외부 MCP 서버 참고 구성을 추가·수정·제거합니다. 고치거나 지우면 그 줄의 '출처' 프로바이더만 바뀌어요."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(render_action_chip(
                                "agent-mcp-reset",
                                "전체 초기화",
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.reset_all_mcp(cx);
                                }),
                            ))
                            .child(
                                div()
                                    .id("agent-mcp-add-toggle")
                                    .px(px(space::S3U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.mcp_form_open = !this.mcp_form_open;
                                                this.mcp_editing = None;
                                                cx.notify();
                                            },
                                        ))
                                    })
                                    .child("+ MCP 서버 추가"),
                            ),
                    ),
            ),
        );

        root = root.child(self.render_policy_notice_banner(
            "mcp-isolation-banner",
            IconName::Shield,
            StatusTone::Sealed,
            MCP_SESSION_ISOLATION_NOTICE,
            palette,
        ));

        if self.mcp_form_open {
            root = root.child(
                card_surface(palette)
                    .w_full()
                    .p(px(space::S3_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(
                        render_wrap_row_between_fit()
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("MCP 서버 추가 / 수정"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(render_action_chip(
                                        "mcp-transport-toggle",
                                        if self.mcp_transport_http {
                                            "전송: http"
                                        } else {
                                            "전송: stdio"
                                        },
                                        !self.busy,
                                        palette,
                                        cx.listener(|this, _, _, cx| {
                                            this.mcp_transport_http = !this.mcp_transport_http;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(render_action_chip(
                                        "mcp-enabled-toggle",
                                        if self.mcp_enabled {
                                            "상태: 활성"
                                        } else {
                                            "상태: 비활성"
                                        },
                                        !self.busy,
                                        palette,
                                        cx.listener(|this, _, _, cx| {
                                            this.mcp_enabled = !this.mcp_enabled;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .when(self.mcp_editing.is_none(), |form| {
                        form.child(self.render_mcp_place(palette, cx))
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::S2_5U))
                            .child(self.render_small_input(
                                SmallInputSpec {
                                    id: "mcp-name-input",
                                    key: AgentFieldKey::McpName,
                                    label: "서버 이름",
                                    placeholder: "filesystem",
                                },
                                palette,
                                window,
                                cx,
                            ))
                            .child(self.render_small_input(
                                SmallInputSpec {
                                    id: "mcp-target-input",
                                    key: AgentFieldKey::McpTarget,
                                    label: if self.mcp_transport_http {
                                        "URL"
                                    } else {
                                        "실행 명령어"
                                    },
                                    placeholder: if self.mcp_transport_http {
                                        "https://mcp.example.com/sse"
                                    } else {
                                        "npx"
                                    },
                                },
                                palette,
                                window,
                                cx,
                            ))
                            .when(!self.mcp_transport_http, |row| {
                                row.child(self.render_small_input(
                                    SmallInputSpec {
                                        id: "mcp-args-input",
                                        key: AgentFieldKey::McpArgs,
                                        label: "인자 (공백 구분)",
                                        placeholder: "-y @modelcontextprotocol/server-filesystem /tmp",
                                    },
                                    palette,
                                    window,
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_end()
                            .gap(px(space::S2U))
                            .child(render_action_chip(
                                "mcp-form-cancel",
                                "취소",
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.mcp_form_open = false;
                                    this.mcp_editing = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("mcp-form-save")
                                    .px(px(space::S3U))
                                    .py(px(space::legacy::PX6_5))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.save_mcp_server(cx);
                                            },
                                        ))
                                    })
                                    .child("저장"),
                            ),
                    ),
            );
        }

        if self.mcp_servers.is_empty() {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S4U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 MCP 서버가 없습니다. 상단 '+ MCP 서버 추가'를 눌러 새 서버를 등록하세요."),
            );
        } else {
            for (ix, srv) in self.mcp_servers.iter().enumerate() {
                let summary = if srv.transport == "http" || !srv.url.is_empty() {
                    srv.url.clone()
                } else if srv.args.is_empty() {
                    srv.command.clone()
                } else {
                    format!("{} {}", srv.command, srv.args.join(" "))
                };
                let srv_edit = srv.clone();
                let srv_del = srv.clone();
                root = root.child(
                    self.probe_children(
                        "mcp-card",
                        card_surface(palette)
                            .w_full()
                            .min_w_0()
                            .p(px(space::S3_5U))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(space::S2_5U))
                                    .child(
                                        self.probe_children(
                                            "mcp-card-hdr",
                                            div()
                                                .flex_1()
                                                .min_w(px(dim::legacy::D200))
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(space::S1_5U))
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .text_size(px(type_scale::legacy::T13))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(palette.fg))
                                                        .child(truncate_utf8_preview(
                                                            &srv.name, 42, "…",
                                                        )),
                                                )
                                                .child(wrapping_neutral_chip(
                                                    palette,
                                                    srv.transport.clone(),
                                                ))
                                                .child(wrapping_neutral_chip(
                                                    palette,
                                                    srv.scope.clone(),
                                                ))
                                                .child(status_pill(
                                                    palette,
                                                    if srv.enabled { "✓" } else { "⏸" },
                                                    if srv.enabled {
                                                        "활성"
                                                    } else {
                                                        "비활성"
                                                    },
                                                    if srv.enabled {
                                                        StatusTone::Done
                                                    } else {
                                                        StatusTone::Idle
                                                    },
                                                )),
                                        ),
                                    )
                                    .child(
                                        self.probe_children(
                                            "mcp-card-actions",
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(space::S1_5U))
                                                .flex_shrink_0()
                                                .child(render_action_chip(
                                                    ("mcp-edit", ix),
                                                    "수정",
                                                    self.can_mutate_mcp_servers(),
                                                    palette,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.edit_mcp_server(&srv_edit, cx);
                                                    }),
                                                ))
                                                .child(
                                                    div()
                                                        .id(("mcp-del-btn", ix))
                                                        .px(px(space::legacy::PX9))
                                                        .py(px(space::legacy::PX5))
                                                        .rounded(px(radius::MD))
                                                        .bg(danger_bg)
                                                        .border(px(crate::theme::border::HAIRLINE))
                                                        .border_color(danger_border)
                                                        .text_size(px(type_scale::legacy::T11_5))
                                                        .text_color(danger_fg)
                                                        .whitespace_nowrap()
                                                        .flex_shrink_0()
                                                        .when(self.can_mutate_mcp_servers(), |d| {
                                                            d.cursor_pointer().on_click(
                                                                cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.delete_mcp_server(
                                                                            srv_del.clone(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                ),
                                                            )
                                                        })
                                                        .child("삭제"),
                                                ),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w(px(dim::legacy::D120))
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .child(summary),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w(px(dim::legacy::D120))
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .text_color(rgb(palette.fg4))
                                    .child(format!("출처: {} · {}", srv.provider, srv.file)),
                            ),
                    ),
                );
            }
        }
        self.probe_children("mcp-tab", root)
    }

    fn render_loaded_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut root = render_fixed_section_column();
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);

        let displayed_sessions: Vec<&AgentConfigSessionRef> =
            self.sessions.iter().take(6).collect();
        let pill_labels = format_session_pill_labels(&self.sessions);
        let mut session_pills = render_wrap_row_tight();
        for (ix, sess) in displayed_sessions.iter().enumerate() {
            let sid = sess.id.clone();
            let active = self.loaded_session_id.text().trim() == sid;
            let pill_label = pill_labels
                .get(ix)
                .cloned()
                .unwrap_or_else(|| format!("{} ({})", sess.title, sess.provider));
            session_pills = session_pills.child(
                div()
                    .id(("loaded-sess-pill", ix))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        palette.tint_bg(palette.ember)
                    } else {
                        rgb(palette.s2)
                    })
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(if active {
                        palette.tint_border(palette.ember)
                    } else {
                        rgba(palette.line2)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(if active {
                        rgb(palette.ember)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_session_config(sid.clone(), cx);
                    }))
                    .child(truncate_utf8_preview(&pill_label, 38, "…")),
            );
        }

        root = root.child(
            card_surface(palette)
                .w_full()
                .p(px(space::S3_5U))
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13_5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child("세션에 로드된 에이전트 구성 검사"),
                )
                .when(!self.sessions.is_empty(), |card| {
                    card.child(self.probe_children("loaded-pills", session_pills))
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(space::S2_5U))
                        .child(self.render_small_input(
                            SmallInputSpec {
                                id: "loaded-session-id-input",
                                key: AgentFieldKey::LoadedSessionId,
                                label: "세션 ID",
                                placeholder: "세션 ID를 입력하거나 위에서 선택하세요",
                            },
                            palette,
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .id("loaded-session-fetch-btn")
                                .px(px(space::legacy::PX13))
                                .py(px(space::legacy::PX7))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .when(!self.busy, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        let sid = this.loaded_session_id.text().to_string();
                                        this.load_session_config(sid, cx);
                                    }))
                                })
                                .child("적용된 설정 보기"),
                        ),
                ),
        );

        if let Some(loaded) = &self.loaded_session_config {
            let mcp_entries = parse_loaded_mcp_entries(&loaded.mcp_servers);
            let session_title = self
                .sessions
                .iter()
                .find(|s| s.id == loaded.session_id)
                .map(|s| s.title.trim())
                .filter(|t| !t.is_empty());
            let session_heading = match session_title {
                Some(title) => format!("세션: {title} ({})", loaded.session_id),
                None => format!("세션: {}", loaded.session_id),
            };
            let provider_chip = if loaded.provider.trim().is_empty() {
                "도구 미지정".to_string()
            } else {
                loaded.provider.clone()
            };
            let all_empty = mcp_entries.is_empty()
                && loaded.files.is_empty()
                && loaded.hooks.is_empty()
                && loaded.skills.is_empty();

            let mut card = card_surface(palette)
                .w_full()
                .min_w_0()
                .p(px(space::S3_5U))
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    self.probe_children(
                        "loaded-summary-hdr",
                        render_wrap_row()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(truncate_utf8_preview(&session_heading, 46, "…")),
                            )
                            .child(wrapping_neutral_chip(palette, provider_chip))
                            .child(wrapping_neutral_chip(
                                palette,
                                format!(
                                    "MCP {} · 파일 {} · 훅 {} · 스킬 {}",
                                    mcp_entries.len(),
                                    loaded.files.len(),
                                    loaded.hooks.len(),
                                    loaded.skills.len()
                                ),
                            )),
                    ),
                );

            if all_empty {
                card = card.child(
                    well_surface(palette)
                        .w_full()
                        .p(px(space::S3U))
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg3))
                        .child(
                            "이 세션에 연결된 MCP 서버, 구성 파일, 훅, 스킬 설정이 아직 없습니다.",
                        ),
                );
            } else {
                let mut mcp_box = well_surface(palette)
                    .w_full()
                    .p(px(space::S2_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("연결된 MCP 서버 ({})", mcp_entries.len())),
                    );
                if mcp_entries.is_empty() {
                    mcp_box = mcp_box.child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg3))
                            .child("연결된 MCP 서버가 없습니다."),
                    );
                } else {
                    for entry in &mcp_entries {
                        mcp_box = mcp_box.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .p(px(space::S2U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s1))
                                .border(px(crate::theme::border::HAIRLINE))
                                .border_color(rgba(palette.line))
                                .flex()
                                .flex_col()
                                .gap(px(space::S1U))
                                .child(
                                    self.probe_children(
                                        "loaded-mcp-hdr",
                                        render_wrap_row_tight()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .text_size(px(type_scale::legacy::T12))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(palette.fg))
                                                    .child(truncate_utf8_preview(
                                                        &entry.name,
                                                        42,
                                                        "…",
                                                    )),
                                            )
                                            .child(wrapping_neutral_chip(
                                                palette,
                                                entry.transport.clone(),
                                            ))
                                            .when_some(entry.enabled, |row, enabled| {
                                                row.child(status_pill(
                                                    palette,
                                                    if enabled { "✓" } else { "⏸" },
                                                    if enabled { "활성" } else { "비활성" },
                                                    if enabled {
                                                        StatusTone::Done
                                                    } else {
                                                        StatusTone::Idle
                                                    },
                                                ))
                                            }),
                                    ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg2))
                                        .child(entry.target.clone()),
                                ),
                        );
                    }
                }
                card = card.child(mcp_box);

                let file_items = parse_loaded_file_items(&self.registry, &loaded.files);
                let hook_items = parse_loaded_hook_items(&self.registry, &loaded.hooks);
                let skill_items = parse_loaded_skill_items(&self.registry, &loaded.skills);
                card = card
                    .child(self.render_loaded_detail_section(
                        "적용된 지침 · 파일",
                        "적용된 구성 파일이 없습니다.",
                        &file_items,
                        "loaded-files-hdr",
                        palette,
                    ))
                    .child(self.render_loaded_detail_section(
                        "적용된 훅",
                        "적용된 훅이 없습니다.",
                        &hook_items,
                        "loaded-hooks-hdr",
                        palette,
                    ))
                    .child(self.render_loaded_detail_section(
                        "적용된 스킬",
                        "적용된 스킬이 없습니다.",
                        &skill_items,
                        "loaded-skills-hdr",
                        palette,
                    ));
            }
            root = root.child(card);
        } else {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S4U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("세션을 선택하고 '적용된 설정 보기'를 누르면 사용 중인 실행 도구와 MCP 서버 목록을 확인합니다."),
            );
        }
        root
    }

    fn render_loaded_detail_section(
        &self,
        title: &str,
        empty_msg: &'static str,
        items: &[LoadedDetailItem],
        hdr_probe_tag: &'static str,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let mut section = well_surface(palette)
            .w_full()
            .min_w_0()
            .p(px(space::S2_5U))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(format!("{title} ({})", items.len())),
            );
        if items.is_empty() {
            return section.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child(empty_msg),
            );
        }
        for item in items {
            let mut badge_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));
            for badge in &item.badges {
                badge_row = badge_row.child(wrapping_neutral_chip(palette, badge.clone()));
            }
            if let Some((glyph, label, tone)) = item.status_pill {
                badge_row = badge_row.child(status_pill(palette, glyph, label, tone));
            }
            let item_card = div()
                .w_full()
                .p(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s1))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    self.probe_children(
                        hdr_probe_tag,
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(dim::legacy::D160))
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(truncate_utf8_preview(&item.title, 56, "…")),
                            )
                            .when(
                                !item.badges.is_empty() || item.status_pill.is_some(),
                                |row| {
                                    row.child(self.probe_children("loaded-extra-chips", badge_row))
                                },
                            ),
                    ),
                )
                .when_some(item.subtitle.clone(), |card, sub| {
                    card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child(sub),
                    )
                });
            section = section.child(item_card);
        }
        section
    }

    fn render_hooks_tab(&self, palette: &'static ThemePalette) -> gpui::Div {
        let mut root = render_fixed_section_column();
        root = root.child(
            div()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(format!("에이전트 라이프사이클 훅 ({})", self.hooks.len())),
        );
        if self.hooks.is_empty() {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S4U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 훅이 없습니다. 설정 파일의 hooks 항목이 구성되면 이곳에 표시됩니다."),
            );
        } else {
            for hook in &self.hooks {
                let enabled = hook.enabled.unwrap_or(true);
                root = root.child(
                    self.probe_children(
                        "hooks-card",
                        card_surface(palette)
                            .w_full()
                            .min_w_0()
                            .p(px(space::S3_5U))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                render_wrap_row_between()
                                    .child(
                                        self.probe_children(
                                            "hooks-card-hdr",
                                            div()
                                                .flex_1()
                                                .min_w(px(dim::legacy::D200))
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(space::S1_5U))
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .text_size(px(type_scale::UI))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(palette.fg))
                                                        .child(truncate_utf8_preview(
                                                            &hook.event,
                                                            42,
                                                            "…",
                                                        )),
                                                )
                                                .when_some(hook.matcher.clone(), |row, m| {
                                                    row.child(wrapping_neutral_chip(palette, m))
                                                })
                                                .child(wrapping_neutral_chip(
                                                    palette,
                                                    hook.provider.clone(),
                                                )),
                                        ),
                                    )
                                    .child(status_pill(
                                        palette,
                                        if enabled { "✓" } else { "⏸" },
                                        if enabled { "활성" } else { "비활성" },
                                        if enabled {
                                            StatusTone::Done
                                        } else {
                                            StatusTone::Idle
                                        },
                                    )),
                            )
                            .when_some(hook.command.clone(), |col, cmd| {
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w(px(dim::legacy::D120))
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg2))
                                        .child(cmd),
                                )
                            }),
                    ),
                );
            }
        }
        root
    }

    pub fn set_on_project_trust_saved(&mut self, handler: Arc<dyn Fn(String) + Send + Sync>) {
        self.on_project_trust_saved = Some(handler);
    }

    fn clear_project_skill_trust_state(&mut self) {
        self.project_trust = None;
        self.project_trust_project_id = None;
        self.project_trust_draft.clear();
        self.project_trust_saving = false;
        self.project_trust_conflict = None;
    }

    pub fn apply_project_skill_trust(
        &mut self,
        project_id: Option<String>,
        trust: Option<ProjectSkillTrustCatalog>,
    ) {
        if project_id.is_none() {
            self.clear_project_skill_trust_state();
            return;
        }
        self.project_trust_project_id = project_id;
        self.project_trust_draft = trust
            .as_ref()
            .map(initial_project_skill_draft)
            .unwrap_or_default();
        self.project_trust = trust;
        self.project_trust_saving = false;
    }

    pub fn toggle_project_skill_approval(&mut self, approval: ProjectSkillApproval) {
        if self.project_trust_saving {
            return;
        }
        let Some(trust) = self.project_trust.as_ref() else {
            return;
        };
        if project_trust_blocks_save(trust) {
            return;
        }
        let target_key = project_skill_approval_key(&approval);
        let target_slot = project_skill_slot_key(&approval);
        if let Some(pos) = self
            .project_trust_draft
            .iter()
            .position(|existing| project_skill_approval_key(existing) == target_key)
        {
            self.project_trust_draft.remove(pos);
        } else {
            self.project_trust_draft
                .retain(|existing| project_skill_slot_key(existing) != target_slot);
            if trust.limit > 0 && self.project_trust_draft.len() >= trust.limit {
                return;
            }
            self.project_trust_draft.push(approval);
        }
        self.project_trust_conflict = None;
    }

    pub fn cancel_project_skill_approvals(&mut self) {
        self.project_trust_draft = self
            .project_trust
            .as_ref()
            .map(initial_project_skill_draft)
            .unwrap_or_default();
        self.project_trust_conflict = None;
    }

    pub fn save_project_skill_approvals(&mut self, cx: &mut Context<Self>) {
        let Some(project_id) = self.selected_project_id.clone() else {
            return;
        };
        if self.project_trust_project_id.as_deref() != Some(project_id.as_str()) {
            return;
        }
        let Some(trust) = self.project_trust.as_ref() else {
            return;
        };
        if project_trust_blocks_save(trust) {
            self.project_trust_conflict = Some(
                "프로젝트 스킬 승인 상태를 확인할 수 없거나 한도를 초과해 저장할 수 없어요. 문제를 해결한 뒤 새로고침해 주세요."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let Some(version) = trust.version else {
            self.project_trust_conflict = Some(
                "최신 프로젝트 스킬 승인 버전을 확인하지 못했어요. 새로고침해 주세요.".to_string(),
            );
            cx.notify();
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let draft = self.project_trust_draft.clone();
        self.project_trust_saving = true;
        self.project_trust_conflict = None;
        self.error_message = None;
        let req_gen = self.request_generation;
        let saved_pid = project_id.clone();
        cx.notify();

        let Some(runtime) = self.runtime.clone() else {
            self.project_trust_saving = false;
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let outcome = runtime
                .spawn(async move {
                    client
                        .patch_project_approved_skills(&project_id, &draft, version)
                        .await
                })
                .await
                .map_err(|err| desk_protocol::DeskError::Transport(err.to_string()))
                .and_then(|res| res);
            let _ = this.update(cx, |view, cx| {
                if view.request_generation != req_gen
                    || view.selected_project_id.as_deref() != Some(saved_pid.as_str())
                {
                    return;
                }
                view.project_trust_saving = false;
                match outcome {
                    Ok(_) => {
                        view.status_banner =
                            Some("프로젝트 스킬 승인을 저장했어요.".to_string());
                        if let Some(cb) = view.on_project_trust_saved.as_ref() {
                            cb(saved_pid.clone());
                        }
                        view.reload_all(cx);
                    }
                    Err(err) if err.is_project_skill_approval_conflict() => {
                        view.project_trust_conflict = Some(
                            "다른 곳에서 프로젝트 스킬 승인이 바뀌었어요. 최신 목록을 다시 불러왔으니 확인 후 저장해 주세요.".to_string(),
                        );
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_skills_tab(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let skills = visible_skills(&self.skills);
        let mut root = render_fixed_section_column();
        if let Some(pid) = self.selected_project_id.as_deref()
            && self.project_trust_project_id.as_deref() == Some(pid)
            && let Some(trust) = self.project_trust.as_ref()
        {
            let blocked_save = project_trust_blocks_save(trust);
            let dirty = project_trust_is_dirty(trust, &self.project_trust_draft);
            let mut approval_card = card_surface(palette)
                .w_full()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .p(px(space::S3_5U))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    render_wrap_row_between()
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(format!(
                                    "프로젝트 스킬 승인 ({}/{})",
                                    self.project_trust_draft.len(),
                                    trust.limit
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(render_action_chip(
                                    "project-skills-cancel",
                                    "취소",
                                    dirty && !self.project_trust_saving,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.cancel_project_skill_approvals();
                                        cx.notify();
                                    }),
                                ))
                                .child(render_action_chip(
                                    "project-skills-save",
                                    if self.project_trust_saving {
                                        "저장 중…"
                                    } else {
                                        "승인 저장"
                                    },
                                    dirty && !self.project_trust_saving && !blocked_save,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.save_project_skill_approvals(cx);
                                    }),
                                )),
                        ),
                );
            if let Some(conflict) = self.project_trust_conflict.as_deref() {
                approval_card = approval_card.child(
                    div()
                        .id("project-skills-conflict-alert")
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(palette.tint_bg(palette.needs))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(palette.tint_border(palette.needs))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.needs))
                        .child(conflict.to_string()),
                );
            }
            if !trust.issues.is_empty() {
                let issue_summary: Vec<String> = trust
                    .issues
                    .iter()
                    .map(format_project_trust_issue_ko)
                    .collect();
                approval_card = approval_card.child(
                    div()
                        .id("project-skills-issues-alert")
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(palette.tint_bg(palette.needs))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(palette.tint_border(palette.needs))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.needs))
                        .child(issue_summary.join(" · ")),
                );
            }
            if trust.candidates.is_empty() {
                approval_card = approval_card.child(
                    div()
                        .id("project-skills-empty")
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("이 프로젝트에서 승인할 로컬 스킬이 없습니다."),
                );
            } else {
                for (ix, candidate) in trust.candidates.iter().enumerate() {
                    let candidate_key = project_skill_approval_key(&candidate.approval);
                    let is_approved = self
                        .project_trust_draft
                        .iter()
                        .any(|item| project_skill_approval_key(item) == candidate_key);
                    let needs_reapproval = project_skill_needs_reapproval(trust, candidate);
                    let can_toggle = !blocked_save
                        && !self.project_trust_saving
                        && (is_approved
                            || trust.limit == 0
                            || self.project_trust_draft.len() < trust.limit);
                    let approval_for_click = candidate.approval.clone();
                    let mut row = div()
                        .id(("project-skill-candidate", ix))
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U));
                    if can_toggle {
                        row = row
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_project_skill_approval(approval_for_click.clone());
                                cx.notify();
                            }));
                    } else {
                        row = row.opacity(opacity::DISABLED);
                    }
                    let (pill_glyph, pill_label, pill_tone) = if is_approved {
                        ("✓", "승인됨", StatusTone::Done)
                    } else if needs_reapproval {
                        ("▲", "내용 변경 · 재승인 필요", StatusTone::Needs)
                    } else {
                        ("○", "미승인", StatusTone::Idle)
                    };
                    approval_card = approval_card.child(
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::UI))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(palette.fg))
                                                .child(candidate.approval.slug.clone()),
                                        )
                                        .child(wrapping_neutral_chip(
                                            palette,
                                            candidate.approval.source.clone(),
                                        )),
                                )
                                .when(!candidate.description.trim().is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg3))
                                            .child(candidate.description.clone()),
                                    )
                                }),
                        )
                        .child(status_pill(palette, pill_glyph, pill_label, pill_tone)),
                    );
                }
            }
            root = root.child(approval_card);
        }
        root = root.child(
            div()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(format!("에이전트 스킬 ({})", skills.len())),
        );
        if skills.is_empty() {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S4U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 스킬이 없습니다. '메모리 · 파일' 탭에서 skills/ 경로로 새 스킬을 추가할 수 있습니다."),
            );
        } else {
            for skill in skills {
                let enabled = skill.enabled.unwrap_or(true);
                root = root.child(
                    self.probe_children(
                        "skills-card",
                        card_surface(palette)
                            .w_full()
                            .min_w_0()
                            .p(px(space::S3_5U))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                render_wrap_row_between()
                                    .child(
                                        self.probe_children(
                                            "skills-card-hdr",
                                            div()
                                                .flex_1()
                                                .min_w(px(dim::legacy::D200))
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(space::S1_5U))
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .text_size(px(type_scale::UI))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(palette.fg))
                                                        .child(truncate_utf8_preview(
                                                            &skill.name,
                                                            42,
                                                            "…",
                                                        )),
                                                )
                                                .child(wrapping_neutral_chip(
                                                    palette,
                                                    skill.provider.clone(),
                                                ))
                                                .when_some(skill.visibility.clone(), |row, vis| {
                                                    row.child(wrapping_neutral_chip(palette, vis))
                                                }),
                                        ),
                                    )
                                    .child(status_pill(
                                        palette,
                                        if enabled { "✓" } else { "○" },
                                        if enabled { "켜짐" } else { "꺼짐" },
                                        if enabled {
                                            StatusTone::Done
                                        } else {
                                            StatusTone::Idle
                                        },
                                    )),
                            )
                            .when_some(skill.path.clone(), |col, p| {
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w(px(dim::legacy::D120))
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .text_color(rgb(palette.fg4))
                                        .child(p),
                                )
                            }),
                    ),
                );
            }
        }

        root.child(
            self.probe_children(
                "skills-legend",
                well_surface(palette)
                    .w_full()
                    .p(px(space::S3U))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("스킬 공개 단계:"),
                    )
                    .child(wrapping_neutral_chip(palette, "끔 · 에이전트/메뉴 숨김"))
                    .child(wrapping_neutral_chip(palette, "이름만 · 설명 생략"))
                    .child(wrapping_neutral_chip(palette, "사용자 전용 · /명령만 허용"))
                    .child(wrapping_neutral_chip(palette, "켜짐 · 에이전트 전체 노출")),
            ),
        )
    }

    /// Renders the complete pane tree inside an arbitrary window/test width without requiring live HTTP.
    pub fn render_body_for_palette(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let on_back = self.on_back_to_settings.clone();
        let active_tab = self.active_tab;
        let scope_label = self
            .selected_project_id
            .as_deref()
            .and_then(|pid| self.projects.iter().find(|p| p.id == pid))
            .map(|p| format!("프로젝트: {}", truncate_utf8_preview(&p.name, 22, "…")))
            .unwrap_or_else(|| "범위: 전체 (글로벌)".to_string());

        let header = self.probe_children(
            "body-header",
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D240))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(icon_svg(
                                    IconName::Settings,
                                    16.0,
                                    Hsla::from(rgb(palette.fg2)),
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(dim::legacy::D120))
                                        .text_size(px(type_scale::legacy::T18))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg))
                                        .child("에이전트 구성"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("공통 지침(INSTRUCTIONS.md) · MCP 서버 · 적용된 설정 · 훅 · 스킬을 한곳에서 관리합니다."),
                        ),
                )
                .child(self.probe_children(
                    "body-header-actions",
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .when_some(on_back, |row, cb| {
                            row.child(render_action_chip(
                                "agent-cfg-back",
                                "← 설정",
                                true,
                                palette,
                                move |_, window, cx| cb(window, cx),
                            ))
                        })
                        .child(render_action_chip(
                            "agent-cfg-scope",
                            &scope_label,
                            !self.busy,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.close_file();
                                this.close_mcp_form();
                                this.clear_project_skill_trust_state();
                                if this.projects.is_empty() {
                                    this.selected_project_id = None;
                                } else {
                                    this.selected_project_id =
                                        match this.selected_project_id.as_deref() {
                                            None => Some(this.projects[0].id.clone()),
                                            Some(cur) => {
                                                let idx = this
                                                    .projects
                                                    .iter()
                                                    .position(|p| p.id == cur)
                                                    .unwrap_or(0);
                                                if idx + 1 < this.projects.len() {
                                                    Some(this.projects[idx + 1].id.clone())
                                                } else {
                                                    None
                                                }
                                            }
                                        };
                                }
                                this.reset_editor_scroll();
                                this.reload_all(cx);
                            }),
                        ))
                        .child(render_action_chip(
                            "agent-cfg-sync-cli",
                            "설치된 CLI에 수동 동기화",
                            !self.busy,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.pending_cli_sync_confirm = !this.pending_cli_sync_confirm;
                                this.error_message = None;
                                cx.notify();
                            }),
                        ))
                        .child(render_action_chip(
                            "agent-cfg-refresh",
                            "새로고침",
                            !self.loading,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.notify_mcp_changed();
                                this.reload_all(cx);
                            }),
                        )),
                )),
        );

        let mut tab_strip = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1U))
            .border_b_1()
            .border_color(rgba(palette.line));
        for (ix, tab) in AgentConfigTab::ALL.iter().enumerate() {
            let selected = active_tab == *tab;
            let tab_val = *tab;
            tab_strip = tab_strip.child(
                div()
                    .id(("agent-cfg-tab", ix))
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .border_b(px(border::THICK))
                    .border_color(if selected {
                        Hsla::from(rgb(palette.ember))
                    } else {
                        Hsla::transparent_black()
                    })
                    .text_size(px(type_scale::UI))
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if selected {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_tab = tab_val;
                        this.error_message = None;
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }

        let mut body_col = div()
            .w_full()
            .max_w(px(dim::legacy::D1120))
            .px(px(space::S6U))
            .py(px(space::legacy::PX22))
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(header)
            .child(self.probe_children("tab-strip", tab_strip));

        if self.pending_cli_sync_confirm {
            let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
            body_col = body_col.child(
                self.probe_children(
                    "cli-sync-confirm-banner",
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .px(px(space::S3_5U))
                        .py(px(space::S2_5U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s2))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(palette.active_border())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .child(self.probe_children(
                            "cli-sync-confirm-copy",
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D200))
                                .flex()
                                .flex_col()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg))
                                        .child("전역 INSTRUCTIONS.md만 설치된 CLI(~/.claude, ~/.codex, ~/.gemini)로 복사합니다. 기존 파일이 있으면 .bak 백업 후 교체합니다."),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .text_color(rgb(palette.fg2))
                                        .child(CLI_SYNC_DEFAULT_PROFILE_NOTICE),
                                ),
                        ))
                        .child(self.probe_children(
                            "cli-sync-confirm-actions",
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(render_action_chip(
                                    "agent-cli-sync-cancel",
                                    "취소",
                                    !self.busy,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.pending_cli_sync_confirm = false;
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    div()
                                        .id("agent-cli-sync-confirm")
                                        .px(px(space::S3U))
                                        .py(px(space::S1_5U))
                                        .rounded(px(radius::MD))
                                        .bg(action_bg)
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(action_fg)
                                        .whitespace_nowrap()
                                        .flex_shrink_0()
                                        .when(!self.busy, |d| {
                                            d.cursor_pointer().on_click(cx.listener(
                                                |this, _, _, cx| {
                                                    this.sync_to_installed_clis(cx);
                                                },
                                            ))
                                        })
                                        .child("확인 · 동기화 실행"),
                                ),
                        )),
                ),
            );
        }

        if let Some(err) = self.error_message.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            body_col = body_col.child(
                self.probe_children(
                    "err-banner",
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .px(px(space::S3_5U))
                        .py(px(space::S2_5U))
                        .rounded(px(radius::LG))
                        .bg(danger_bg)
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(danger_border)
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(danger_fg)
                        .child(div().w_full().child(err.to_string())),
                ),
            );
        }

        if let Some(msg) = self.status_banner.as_deref() {
            body_col = body_col.child(
                self.probe_children(
                    "status-banner",
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .px(px(space::S3_5U))
                        .py(px(space::legacy::PX9))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s2))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(palette.active_border())
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg))
                        .child(div().w_full().child(msg.to_string())),
                ),
            );
        }

        let tab_body = match active_tab {
            AgentConfigTab::Files => self.render_files_tab(palette, window, cx),
            AgentConfigTab::Mcp => self.render_mcp_tab(palette, window, cx),
            AgentConfigTab::Loaded => self.render_loaded_tab(palette, window, cx),
            AgentConfigTab::Hooks => self.render_hooks_tab(palette),
            AgentConfigTab::Skills => self.render_skills_tab(palette, cx),
        };
        body_col = body_col.child(tab_body);
        self.probe_children("body-root", body_col)
    }
}

impl EntityInputHandler for AgentConfigPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_composer_mut()?
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.active_composer()?.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.active_composer()?.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(buf) = self.active_composer_mut() {
            buf.unmark_text();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_field else {
            return;
        };
        let clean = if active == AgentFieldKey::FileEditor {
            text.replace("\r\n", "\n")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(range_utf16, &clean);
            self.error_message = None;
            if active == AgentFieldKey::FileEditor {
                self.editor_reveal_cursor = true;
                self.sync_editor_scroll_to_cursor();
            }
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_field else {
            return;
        };
        let clean = if active == AgentFieldKey::FileEditor {
            new_text.replace("\r\n", "\n")
        } else {
            new_text.replace(['\r', '\n'], " ")
        };
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_and_mark_text_in_range(range_utf16, &clean, new_selected_range);
            self.error_message = None;
            if active == AgentFieldKey::FileEditor {
                self.editor_reveal_cursor = true;
                self.sync_editor_scroll_to_cursor();
            }
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.active_field == Some(AgentFieldKey::FileEditor) {
            if let Some(bounds) = self.effective_editor_bounds() {
                let text = self.file_draft.text();
                let byte_range = self.file_draft.range_from_utf16(&range_utf16);
                let (row, clean_line, clean_col) =
                    live_editor_line_for_offset(text, byte_range.start);
                let palette = ThemePalette::for_mode(self.theme_mode);
                let cached = (self.editor_lines_text == text)
                    .then(|| self.editor_lines.get(row))
                    .flatten();
                let x_offset = if let Some(line) = cached {
                    line.shaped.x_for_index(clean_col.min(line.clean_len))
                } else {
                    let shaped = shape_editor_line_text(&clean_line, palette, window);
                    shaped.x_for_index(clean_col)
                };
                let x =
                    bounds.left() + px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX) + x_offset;
                let y =
                    bounds.top() + px(EDITOR_TOP_PAD_PX) + px(row as f32 * EDITOR_LINE_HEIGHT_PX);
                return Some(Bounds::new(
                    gpui::point(x, y),
                    size(px(space::S2_5U), px(space::legacy::PX18)),
                ));
            }
            let delta = self.editor_scroll.offset() - self.editor_prepaint_scroll_offset;
            let pos = self
                .editor_caret_pos
                .map(|p| p + delta)
                .unwrap_or(element_bounds.origin);
            return Some(Bounds::new(
                pos,
                size(px(space::S2_5U), px(space::legacy::PX18)),
            ));
        }
        let (bounds, caret_x) = self
            .active_field
            .and_then(|k| self.field_geometry.get(&k).copied())
            .unwrap_or((element_bounds, element_bounds.left() + px(space::S2_5U)));
        Some(Bounds::new(
            gpui::point(caret_x, bounds.top() + px(space::S2U)),
            size(px(space::S2_5U), px(space::legacy::PX18)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.active_field != Some(AgentFieldKey::FileEditor) {
            return None;
        }
        let byte_offset = self.editor_byte_offset_for_point(point)?;
        Some(
            self.file_draft
                .range_to_utf16(&(byte_offset..byte_offset))
                .start,
        )
    }
}

impl Render for AgentConfigPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let should_blink =
            is_focused && self.active_field.is_some() && !self.busy && window.is_window_active();
        self.caret_visible = CursorBlink::sync(self, |v| &mut v.cursor_blink, should_blink, cx);

        let body_col = self.render_body_for_palette(palette, window, cx);
        let scroll = render_centered_block_scroll_viewport(
            "agent-config-scroll",
            &self.scroll,
            0.0,
            0.0,
            0.0,
            body_col,
        );

        div()
            .id("agent-config-pane-root")
            .key_context("AgentConfigPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_copy))
            .on_key_down(cx.listener(Self::on_key_down))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(palette.bg))
            .child(scroll)
    }
}

fn project_skill_approval_key(approval: &ProjectSkillApproval) -> (&str, &str, &str, &str) {
    (
        approval.source.as_str(),
        approval.slug.as_str(),
        approval.sha256.as_str(),
        approval.scope.as_str(),
    )
}

fn project_skill_slot_key(approval: &ProjectSkillApproval) -> (&str, &str) {
    (approval.source.as_str(), approval.slug.as_str())
}

pub(crate) fn project_trust_blocks_save(trust: &ProjectSkillTrustCatalog) -> bool {
    crate::thread_pane::slash_commands::project_trust_has_fail_closed_issue(trust)
}

pub(crate) fn project_skill_needs_reapproval(
    trust: &ProjectSkillTrustCatalog,
    candidate: &desk_protocol::ProjectSkillCandidate,
) -> bool {
    let exact_key = project_skill_approval_key(&candidate.approval);
    let slot_key = project_skill_slot_key(&candidate.approval);
    let exact_saved = candidate.approved
        && trust
            .saved
            .iter()
            .any(|saved| project_skill_approval_key(saved) == exact_key);
    if exact_saved {
        return false;
    }
    trust
        .saved
        .iter()
        .any(|saved| project_skill_slot_key(saved) == slot_key)
}

pub(crate) fn initial_project_skill_draft(
    trust: &ProjectSkillTrustCatalog,
) -> Vec<ProjectSkillApproval> {
    if project_trust_blocks_save(trust) {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for candidate in &trust.candidates {
        let key = project_skill_approval_key(&candidate.approval);
        let exact_saved = candidate.approved
            && trust
                .saved
                .iter()
                .any(|saved| project_skill_approval_key(saved) == key);
        if exact_saved && seen.insert(key) {
            out.push(candidate.approval.clone());
        }
    }
    out
}

pub(crate) fn project_trust_is_dirty(
    trust: &ProjectSkillTrustCatalog,
    draft: &[ProjectSkillApproval],
) -> bool {
    let baseline = initial_project_skill_draft(trust);
    let baseline_keys: BTreeSet<_> = baseline.iter().map(project_skill_approval_key).collect();
    let draft_keys: BTreeSet<_> = draft.iter().map(project_skill_approval_key).collect();
    baseline_keys != draft_keys
}

fn format_project_trust_issue_ko(issue: &desk_protocol::ProjectSkillCatalogIssue) -> String {
    match issue.code.as_str() {
        "directory_limit" => match (issue.source.as_deref(), issue.limit) {
            (Some(src), Some(limit)) => {
                format!("{src} 폴더 스킬 수가 한도({limit}개)를 넘어 승인이 차단됐어요.")
            }
            (Some(src), None) => format!("{src} 폴더 스킬 수가 한도를 넘어 승인이 차단됐어요."),
            _ => "프로젝트 스킬 수가 한도를 넘어 승인이 차단됐어요.".to_string(),
        },
        "collision" => match issue.source.as_deref() {
            Some(src) => format!("{src} 폴더에 이름이 겹치는 스킬이 있어 제외됐어요."),
            None => "이름이 겹치는 프로젝트 스킬이 있어 제외됐어요.".to_string(),
        },
        "reserved" => match issue.source.as_deref() {
            Some(src) => format!("{src} 폴더에 예약 이름과 겹치는 스킬이 있어 제외됐어요."),
            None => "예약 이름과 겹치는 프로젝트 스킬이 있어 제외됐어요.".to_string(),
        },
        "unavailable" => match issue.source.as_deref() {
            Some(src) => format!("{src} 폴더의 프로젝트 스킬 승인 상태를 확인하지 못했어요."),
            None => "프로젝트 스킬 승인 상태를 확인하지 못했어요.".to_string(),
        },
        other => match issue.source.as_deref() {
            Some(src) => format!("{other} ({src})"),
            None => other.to_string(),
        },
    }
}

fn live_editor_line_for_offset(text: &str, target: usize) -> (usize, String, usize) {
    let clamped = floor_char_boundary(text, target);
    let (row, raw_col) = line_col_for_offset(text, clamped);
    let raw_line = text.split('\n').nth(row).unwrap_or("");
    let clean_line = raw_line.trim_end_matches('\r').replace('\r', " ");
    let clean_col = if clean_line.is_empty() {
        0
    } else {
        floor_char_boundary(&clean_line, raw_col.min(clean_line.len()))
    };
    (row, clean_line, clean_col)
}

fn shape_editor_line_text(
    clean_line: &str,
    palette: &ThemePalette,
    window: &mut Window,
) -> gpui::ShapedLine {
    let font = gpui::font(MONO_FONT_FAMILY);
    let color: Hsla = rgb(palette.fg).into();
    let display: SharedString = if clean_line.is_empty() {
        " ".into()
    } else {
        clean_line.to_string().into()
    };
    let runs = [TextRun {
        len: display.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    window
        .text_system()
        .shape_line(display, px(type_scale::legacy::T11_5), &runs, None)
}

fn wrapping_neutral_chip(
    palette: &'static ThemePalette,
    label: impl Into<SharedString>,
) -> gpui::Div {
    let raw: SharedString = label.into();
    neutral_chip(palette, truncate_utf8_preview(raw.as_ref(), 42, "…"))
}

fn render_action_chip(
    id: impl Into<ElementId>,
    label: &str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(space::S2_5U))
        .py(px(space::legacy::PX5))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.line2))
        .text_size(px(type_scale::legacy::T11_5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg2))
        .whitespace_nowrap()
        .flex_shrink_0()
        .when(enabled, |d| d.cursor_pointer().on_click(on_click))
        .when(!enabled, |d| d.opacity(opacity::MUTED))
        .child(label.to_string())
}

struct AgentSingleLineInputHook {
    view: Entity<AgentConfigPane>,
    key: AgentFieldKey,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
}

impl IntoElement for AgentSingleLineInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

struct SingleLinePrepaint {
    line: gpui::ShapedLine,
    scroll_x: Pixels,
}

impl gpui::Element for AgentSingleLineInputHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<SingleLinePrepaint>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(space::legacy::PX34).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let clean = self.text.replace('\n', " ");
        let display: SharedString = if clean.is_empty() {
            self.placeholder.into()
        } else {
            clean.clone().into()
        };
        let color = if clean.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !clean.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = floor_char_boundary(&display, marked.start);
            let m_end = floor_char_boundary(&display, marked.end);
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(border::THICK),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped =
            window
                .text_system()
                .shape_line(display, px(type_scale::legacy::T12), &runs, None);
        let cursor_utf8 = if clean.is_empty() {
            0
        } else {
            floor_char_boundary(&clean, self.selected.end)
        };
        let caret_rel_x = shaped.x_for_index(cursor_utf8);
        let inner_w = (bounds.size.width - px(space::S5U)).max(px(space::legacy::PX1));
        let scroll_x = if self.is_active && caret_rel_x > inner_w {
            caret_rel_x - inner_w
        } else {
            px(0.0)
        };
        let caret_x = bounds.left() + px(space::S2_5U) + caret_rel_x - scroll_x;
        let key = self.key;
        self.view.update(cx, |view, _| {
            view.field_geometry.insert(key, (bounds, caret_x));
        });
        Some(SingleLinePrepaint {
            line: shaped,
            scroll_x,
        })
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active {
            let focus_handle = self.view.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }
        if let Some(SingleLinePrepaint { line, scroll_x }) = prepaint.take() {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let origin = gpui::point(
                    bounds.left() + px(space::S2_5U) - scroll_x,
                    bounds.top() + px(space::S2U),
                );
                let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
                if self.is_active && self.focused {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(cx_pos, origin.y),
                            size(px(space::S0_5U), px(space::S4U)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

struct AgentMultilineEditorHook {
    view: Entity<AgentConfigPane>,
    palette: &'static ThemePalette,
    text: String,
    placeholder: Option<&'static str>,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
    viewport_height_px: f32,
    reveal_cursor: bool,
}

impl IntoElement for AgentMultilineEditorHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AgentMultilineEditorHook {
    type RequestLayoutState = Option<EditorLayoutState>;
    type PrepaintState = EditorPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let font = gpui::font(MONO_FONT_FAMILY);
        let color: Hsla = rgb(self.palette.fg).into();
        let cursor_utf8 = floor_char_boundary(&self.text, self.selected.end);
        let mut shaped_lines = Vec::new();
        let mut shaped_numbers = Vec::new();
        let mut line_metrics = Vec::new();
        let mut caret_rel_pos = None;
        let mut cursor_row = 0usize;
        let mut cursor_shaped_x = 0.0f32;
        let mut max_line_width = 0.0f32;
        let mut offset = 0usize;

        for (line_idx, raw_line) in self.text.split('\n').enumerate() {
            let line_start = offset;
            let line_end = line_start + raw_line.len();
            let clean_line = raw_line.trim_end_matches('\r').replace('\r', " ");
            let display: SharedString = if clean_line.is_empty() {
                " ".into()
            } else {
                clean_line.clone().into()
            };
            let local_marked = if clean_line.is_empty() {
                None
            } else {
                self.marked.as_ref().and_then(|m| {
                    let s = m.start.max(line_start);
                    let e = m.end.min(line_start + clean_line.len());
                    (e > s).then_some((s - line_start)..(e - line_start))
                })
            };
            let runs = if !clean_line.is_empty()
                && let Some(m) = local_marked
            {
                let ms = floor_char_boundary(&display, m.start);
                let me = floor_char_boundary(&display, m.end);
                let mut r = Vec::new();
                if ms > 0 {
                    r.push(TextRun {
                        len: ms,
                        font: font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
                if me > ms {
                    r.push(TextRun {
                        len: me - ms,
                        font: font.clone(),
                        color,
                        background_color: Some(rgba(self.palette.ime_bg).into()),
                        underline: Some(UnderlineStyle {
                            color: Some(rgb(self.palette.term_cursor).into()),
                            thickness: px(border::THICK),
                            wavy: false,
                        }),
                        strikethrough: None,
                    });
                }
                if display.len() > me {
                    r.push(TextRun {
                        len: display.len() - me,
                        font: font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    });
                }
                r
            } else {
                vec![TextRun {
                    len: display.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }]
            };
            let shaped = window.text_system().shape_line(
                display,
                px(type_scale::legacy::T11_5),
                &runs,
                None,
            );
            max_line_width = max_line_width.max(f32::from(shaped.width));
            let num_text: SharedString = format!("{:02}", line_idx + 1).into();
            let num_runs = [TextRun {
                len: num_text.len(),
                font: font.clone(),
                color: rgb(self.palette.fg4).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let num_shaped = window.text_system().shape_line(
                num_text,
                px(type_scale::legacy::T10_5),
                &num_runs,
                None,
            );
            if caret_rel_pos.is_none() && cursor_utf8 >= line_start && cursor_utf8 <= line_end {
                let raw_col = (cursor_utf8 - line_start).min(clean_line.len());
                let col = floor_char_boundary(&clean_line, raw_col);
                let shaped_x = shaped.x_for_index(col);
                let x = px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX) + shaped_x;
                let y = px(EDITOR_TOP_PAD_PX) + px(line_idx as f32 * EDITOR_LINE_HEIGHT_PX);
                cursor_row = line_idx;
                cursor_shaped_x = f32::from(shaped_x);
                caret_rel_pos = Some(gpui::point(x, y));
            }
            line_metrics.push(EditorLineMetrics {
                byte_start: line_start,
                clean_len: clean_line.len(),
                shaped: shaped.clone(),
            });
            shaped_lines.push(shaped);
            shaped_numbers.push(num_shaped);
            offset = line_end + 1;
        }

        let line_count = shaped_lines.len().max(1);
        let content_width = max_line_width + EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX * 2.0;
        let content_height = (line_count as f32 * EDITOR_LINE_HEIGHT_PX + EDITOR_TOP_PAD_PX * 2.0)
            .max(self.viewport_height_px);

        if self.reveal_cursor {
            self.view.update(cx, |v, _| {
                v.reveal_editor_cursor(cursor_row, cursor_shaped_x, content_width, content_height);
                v.editor_reveal_cursor = false;
            });
        }

        let mut style = gpui::Style {
            flex_shrink: 0.0,
            ..Default::default()
        };
        style.size.width = gpui::relative(1.0).into();
        style.min_size.width = px(content_width).into();
        style.size.height = px(content_height).into();

        let layout_id = window.request_layout(style, [], cx);

        let state = EditorLayoutState {
            lines: shaped_lines,
            line_numbers: shaped_numbers,
            line_metrics,
            content_width,
            content_height,
            caret_rel_pos,
        };
        (layout_id, Some(state))
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let Some(state) = request_layout.take() else {
            return EditorPrepaint {
                lines: Vec::new(),
                line_numbers: Vec::new(),
                caret_pos: None,
            };
        };
        let caret_pos = state.caret_rel_pos.map(|rel| bounds.origin + rel);
        let content_size = size(
            px(state.content_width).max(bounds.size.width),
            px(state.content_height).max(bounds.size.height),
        );
        self.view.update(cx, |v, _| {
            v.editor_bounds = Some(bounds);
            v.editor_prepaint_scroll_offset = v.editor_scroll.offset();
            v.editor_content_size = content_size;
            v.editor_caret_pos = caret_pos;
            v.editor_lines = state.line_metrics;
            v.editor_lines_text = self.text.clone();
        });

        EditorPrepaint {
            lines: state.lines,
            line_numbers: state.line_numbers,
            caret_pos,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active {
            let focus_handle = self.view.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }
        let viewport_bounds = self.view.read(cx).editor_scroll.bounds();
        let visible_top = if viewport_bounds.size.height > px(0.0) {
            viewport_bounds.top().max(bounds.top())
        } else {
            bounds.top()
        };
        let visible_bottom = if viewport_bounds.size.height > px(0.0) {
            viewport_bounds.bottom().min(bounds.bottom())
        } else {
            bounds.bottom()
        };
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(gpui::fill(
                Bounds::new(
                    bounds.origin,
                    size(px(EDITOR_GUTTER_WIDTH_PX), bounds.size.height),
                ),
                rgb(self.palette.s1),
            ));
            for (idx, (line, num)) in prepaint
                .lines
                .iter()
                .zip(prepaint.line_numbers.iter())
                .enumerate()
            {
                let y =
                    bounds.top() + px(EDITOR_TOP_PAD_PX) + px(idx as f32 * EDITOR_LINE_HEIGHT_PX);
                if y + px(EDITOR_LINE_HEIGHT_PX) < visible_top || y > visible_bottom {
                    continue;
                }
                let _ = num.paint(
                    gpui::point(bounds.left() + px(space::S2U), y + px(space::legacy::PX1)),
                    px(EDITOR_LINE_HEIGHT_PX),
                    window,
                    cx,
                );
                let _ = line.paint(
                    gpui::point(
                        bounds.left() + px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX),
                        y,
                    ),
                    px(EDITOR_LINE_HEIGHT_PX),
                    window,
                    cx,
                );
            }
            if self.text.is_empty()
                && let Some(placeholder) = self.placeholder
            {
                let font = gpui::font(MONO_FONT_FAMILY);
                let display: SharedString = placeholder.into();
                let runs = [TextRun {
                    len: display.len(),
                    font,
                    color: rgb(self.palette.fg4).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                let text_left = bounds.left() + px(EDITOR_GUTTER_WIDTH_PX + EDITOR_TEXT_PAD_X_PX);
                let visible_right = if viewport_bounds.size.width > px(0.0) {
                    viewport_bounds.right().min(bounds.right())
                } else {
                    bounds.right()
                };
                let wrap_width = (visible_right - text_left - px(EDITOR_TEXT_PAD_X_PX))
                    .max(px(dim::legacy::D120));
                let line_height = px(EDITOR_LINE_HEIGHT_PX);
                if let Ok(lines) = window.text_system().shape_text(
                    display,
                    px(type_scale::legacy::T11_5),
                    &runs,
                    Some(wrap_width),
                    None,
                ) {
                    let mut y = bounds.top() + px(EDITOR_TOP_PAD_PX);
                    for line in &lines {
                        let _ = line.paint(
                            gpui::point(text_left, y),
                            line_height,
                            gpui::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                        y += line.size(line_height).height;
                    }
                }
            }
            if self.is_active
                && self.focused
                && let Some(pos) = prepaint.caret_pos
            {
                window.paint_quad(gpui::fill(
                    Bounds::new(pos, size(px(space::S0_5U), px(space::S4U))),
                    rgb(self.palette.term_cursor),
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_cursor_movement_respects_utf8_boundaries() {
        let text = "첫줄입니다\n둘째줄";
        let pos = move_cursor_vertical(text, 6, 1);
        assert!(text.is_char_boundary(pos));
        let back = move_cursor_vertical(text, pos, -1);
        assert!(text.is_char_boundary(back));
    }

    #[test]
    fn duplicate_session_pills_disambiguate_with_short_id_suffix() {
        let sessions = vec![
            AgentConfigSessionRef {
                id: "sess-1111aaaa".to_string(),
                title: "하잉".to_string(),
                provider: "codex".to_string(),
            },
            AgentConfigSessionRef {
                id: "sess-2222bbbb".to_string(),
                title: "하잉".to_string(),
                provider: "codex".to_string(),
            },
            AgentConfigSessionRef {
                id: "sess-3333cccc".to_string(),
                title: "단독 세션".to_string(),
                provider: "claude".to_string(),
            },
        ];
        let labels = format_session_pill_labels(&sessions);
        assert_eq!(labels[0], "하잉 (codex · #11aaaa)");
        assert_eq!(labels[1], "하잉 (codex · #22bbbb)");
        assert_eq!(labels[2], "단독 세션 (claude)");
    }

    #[test]
    fn loaded_mcp_parser_handles_empty_array_and_object_shapes() {
        assert!(parse_loaded_mcp_entries(&json!([])).is_empty());
        assert!(parse_loaded_mcp_entries(&json!({})).is_empty());
        assert!(parse_loaded_mcp_entries(&Value::Null).is_empty());

        let from_arr = parse_loaded_mcp_entries(&json!([
            { "name": "fs", "transport": "stdio", "command": "npx", "args": ["-y", "pkg"], "enabled": true }
        ]));
        assert_eq!(from_arr.len(), 1);
        assert_eq!(from_arr[0].name, "fs");
        assert_eq!(from_arr[0].transport, "stdio");
        assert_eq!(from_arr[0].target, "npx -y pkg");
        assert_eq!(from_arr[0].enabled, Some(true));

        let from_obj = parse_loaded_mcp_entries(&json!({
            "docs": { "type": "http", "url": "https://mcp.localhost/sse", "enabled": false }
        }));
        assert_eq!(from_obj.len(), 1);
        assert_eq!(from_obj[0].name, "docs");
        assert_eq!(from_obj[0].transport, "http");
        assert_eq!(from_obj[0].target, "https://mcp.localhost/sse");
        assert_eq!(from_obj[0].enabled, Some(false));
    }

    #[test]
    fn live_editor_line_handles_crlf_and_bounds_safely() {
        let text = "한글abc\r\n둘째줄\r\n";
        let (row0, clean0, col0) = live_editor_line_for_offset(text, 9);
        assert_eq!(row0, 0);
        assert_eq!(clean0, "한글abc");
        assert_eq!(col0, 9);

        let (row0_cr, clean0_cr, col0_cr) = live_editor_line_for_offset(text, 10);
        assert_eq!(row0_cr, 0);
        assert_eq!(clean0_cr, "한글abc");
        assert_eq!(col0_cr, 9);

        let (row1, clean1, col1) = live_editor_line_for_offset(text, 11);
        assert_eq!(row1, 1);
        assert_eq!(clean1, "둘째줄");
        assert_eq!(col1, 0);

        let (row_end, clean_end, col_end) = live_editor_line_for_offset(text, 999);
        assert_eq!(row_end, 2);
        assert_eq!(clean_end, "");
        assert_eq!(col_end, 0);
    }

    #[test]
    fn preferred_default_file_picks_primary_instructions_even_before_creation() {
        let files = vec![
            AgentConfigFileDescriptor {
                root: "claude".to_string(),
                path: "CLAUDE.md".to_string(),
                exists: true,
                role: Some("legacy".to_string()),
                ..Default::default()
            },
            AgentConfigFileDescriptor {
                root: "agentflow".to_string(),
                path: "INSTRUCTIONS.md".to_string(),
                exists: false,
                role: Some("primary".to_string()),
                ..Default::default()
            },
        ];
        let picked = preferred_default_file(&files).unwrap();
        assert_eq!(picked.root, "agentflow");
        assert_eq!(picked.path, "INSTRUCTIONS.md");
    }

    #[test]
    fn merge_imported_instructions_handles_empty_append_and_duplicate() {
        assert_eq!(
            merge_imported_instructions("", "CLAUDE.md", "  \n "),
            Err(ImportInstructionsError::EmptySource)
        );
        assert_eq!(
            merge_imported_instructions("", "CLAUDE.md", "규칙 A"),
            Ok("규칙 A".to_string())
        );
        assert_eq!(
            merge_imported_instructions("기존 규칙\n\n규칙 A", "CLAUDE.md", "규칙 A"),
            Err(ImportInstructionsError::AlreadyIncluded)
        );
        let merged = merge_imported_instructions("기존 규칙", "CLAUDE.md", "새 규칙").unwrap();
        assert!(merged.contains("기존 규칙"));
        assert!(merged.contains("## CLAUDE.md에서 가져온 지침"));
        assert!(merged.contains("새 규칙"));
    }

    #[test]
    fn format_cli_sync_banner_summarizes_outcomes_and_errors() {
        let registry = ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                cli_sync_supported: true,
                config_root: Some("claude".to_string()),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                cli_sync_supported: true,
                config_root: Some("codex".to_string()),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                cli_sync_supported: true,
                ..Default::default()
            },
        ]);
        let ok_resp = AgentConfigSyncCliResponse {
            ok: true,
            outcomes: vec![
                desk_protocol::CliSyncTargetOutcome {
                    root: "claude".to_string(),
                    path: "CLAUDE.md".to_string(),
                    status: "synced".to_string(),
                    reason: None,
                    backup_path: Some("/Users/test/.claude/CLAUDE.md.bak-123".to_string()),
                },
                desk_protocol::CliSyncTargetOutcome {
                    root: "codex".to_string(),
                    path: "AGENTS.md".to_string(),
                    status: "skipped".to_string(),
                    reason: Some("미설치".to_string()),
                    backup_path: None,
                },
                desk_protocol::CliSyncTargetOutcome {
                    root: "agy".to_string(),
                    path: "GEMINI.md".to_string(),
                    status: "unchanged".to_string(),
                    reason: None,
                    backup_path: None,
                },
            ],
        };
        let banner = format_cli_sync_banner(&registry, &ok_resp).unwrap();
        assert!(
            banner.contains(
                "Claude(CLAUDE.md) 동기화됨 · 백업: /Users/test/.claude/CLAUDE.md.bak-123"
            )
        );
        assert!(banner.contains("Codex 건너뜀(미설치)"));
        assert!(banner.contains("Antigravity(GEMINI.md) 변경 없음"));

        let err_resp = AgentConfigSyncCliResponse {
            ok: false,
            outcomes: vec![desk_protocol::CliSyncTargetOutcome {
                root: "agy".to_string(),
                path: "GEMINI.md".to_string(),
                status: "error".to_string(),
                reason: Some("심볼릭 링크 차단".to_string()),
                backup_path: None,
            }],
        };
        let err_msg = format_cli_sync_banner(&registry, &err_resp).unwrap_err();
        assert!(err_msg.contains("Antigravity 오류(심볼릭 링크 차단)"));

        let partial_err_resp = AgentConfigSyncCliResponse {
            ok: false,
            outcomes: vec![
                desk_protocol::CliSyncTargetOutcome {
                    root: "claude".to_string(),
                    path: "CLAUDE.md".to_string(),
                    status: "synced".to_string(),
                    reason: None,
                    backup_path: None,
                },
                desk_protocol::CliSyncTargetOutcome {
                    root: "codex".to_string(),
                    path: "AGENTS.md".to_string(),
                    status: "error".to_string(),
                    reason: Some("권한 거부".to_string()),
                    backup_path: None,
                },
            ],
        };
        let partial_err_msg = format_cli_sync_banner(&registry, &partial_err_resp).unwrap_err();
        assert!(partial_err_msg.contains("Claude(CLAUDE.md) 동기화됨"));
        assert!(partial_err_msg.contains("Codex 오류(권한 거부)"));

        let cleaned_resp = AgentConfigSyncCliResponse {
            ok: true,
            outcomes: vec![desk_protocol::CliSyncTargetOutcome {
                root: "claude".to_string(),
                path: "CLAUDE.md".to_string(),
                status: "cleaned".to_string(),
                reason: None,
                backup_path: None,
            }],
        };
        let cleaned_banner = format_cli_sync_banner(&registry, &cleaned_resp).unwrap();
        assert!(
            cleaned_banner.contains("Claude(CLAUDE.md) 외부 CLI의 Nara 관리 블록을 정리했습니다")
        );
    }

    #[test]
    fn loaded_detail_parsers_extract_korean_badges_and_metadata() {
        let registry = ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                ..Default::default()
            },
        ]);
        let files = parse_loaded_file_items(
            &registry,
            &[json!({
                "root": "agentflow",
                "path": "INSTRUCTIONS.md",
                "role": "primary",
                "scope": "project",
                "provider": "all",
                "exists": true,
                "absolutePath": "/tmp/repo/.agent-flow/INSTRUCTIONS.md"
            })],
        );
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].title, "INSTRUCTIONS.md");
        assert!(files[0].badges.contains(&"공통 지침".to_string()));
        assert!(files[0].badges.contains(&"프로젝트".to_string()));
        assert!(
            files[0]
                .badges
                .contains(&"Claude · Codex · Antigravity".to_string())
        );

        let hooks = parse_loaded_hook_items(
            &registry,
            &[json!({
                "event": "PreToolUse",
                "matcher": "Bash",
                "provider": "claude",
                "scope": "project",
                "command": "sh tools/lint.sh",
                "enabled": true
            })],
        );
        assert_eq!(hooks[0].title, "PreToolUse");
        assert_eq!(hooks[0].subtitle.as_deref(), Some("sh tools/lint.sh"));
        assert!(hooks[0].badges.contains(&"Bash".to_string()));

        let skills = parse_loaded_skill_items(
            &registry,
            &[json!({
                "name": "write-for-work",
                "provider": "agentflow",
                "visibility": "켜짐",
                "path": "skills/write-for-work/SKILL.md",
                "enabled": true
            })],
        );
        assert_eq!(skills[0].title, "write-for-work");
        assert_eq!(
            skills[0].subtitle.as_deref(),
            Some("skills/write-for-work/SKILL.md")
        );
    }

    #[test]
    fn legacy_file_selection_identifies_external_cli_files_and_protects_primary() {
        let files = vec![
            AgentConfigFileDescriptor {
                root: "agentflow".to_string(),
                path: "INSTRUCTIONS.md".to_string(),
                exists: true,
                provider: Some("all".to_string()),
                scope: Some("global".to_string()),
                role: Some("primary".to_string()),
                ..Default::default()
            },
            AgentConfigFileDescriptor {
                root: "claude".to_string(),
                path: "CLAUDE.md".to_string(),
                exists: true,
                provider: Some("claude".to_string()),
                scope: Some("global".to_string()),
                role: Some("legacy".to_string()),
                ..Default::default()
            },
            AgentConfigFileDescriptor {
                root: "codex".to_string(),
                path: "AGENTS.md".to_string(),
                exists: true,
                provider: Some("codex".to_string()),
                scope: Some("global".to_string()),
                role: Some("legacy".to_string()),
                ..Default::default()
            },
        ];

        assert!(is_primary_file_selection(
            "agentflow",
            "INSTRUCTIONS.md",
            &files
        ));
        assert!(!is_legacy_file_selection(
            "agentflow",
            "INSTRUCTIONS.md",
            &files
        ));
        assert!(is_legacy_file_selection("claude", "CLAUDE.md", &files));
        assert!(is_legacy_file_selection("codex", "AGENTS.md", &files));
        assert!(is_legacy_file_selection("gemini", "GEMINI.md", &files));
        assert!(!is_legacy_file_selection(
            "project",
            "docs/custom.md",
            &files
        ));
    }

    #[test]
    fn internal_coding_and_review_principles_skill_remains_hidden() {
        let skills = vec![
            AgentSkillItem {
                name: "coding-and-review-principles".to_string(),
                provider: "agentflow".to_string(),
                scope: "user".to_string(),
                enabled: Some(true),
                visibility: Some("켜짐".to_string()),
                path: Some("skills/coding-and-review-principles/SKILL.md".to_string()),
            },
            AgentSkillItem {
                name: "write-for-work".to_string(),
                provider: "agentflow".to_string(),
                scope: "user".to_string(),
                enabled: Some(true),
                visibility: Some("켜짐".to_string()),
                path: Some("skills/write-for-work/SKILL.md".to_string()),
            },
        ];
        let shown = visible_skills(&skills);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].name, "write-for-work");

        let registry = ProviderRegistry::default();
        let loaded = parse_loaded_skill_items(
            &registry,
            &[
                json!({
                    "name": "coding-and-review-principles",
                    "provider": "agentflow",
                    "enabled": true
                }),
                json!({
                    "name": "write-for-work",
                    "provider": "agentflow",
                    "enabled": true
                }),
            ],
        );
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "write-for-work");

        let scope = "b".repeat(64);
        let unchanged = ProjectSkillApproval {
            slug: "stable-skill".to_string(),
            source: ".agent-flow/skills".to_string(),
            sha256: format!("sha256:{}", "1".repeat(64)),
            scope: scope.clone(),
        };
        let old_changed = ProjectSkillApproval {
            slug: "changed-skill".to_string(),
            source: ".agent-flow/skills".to_string(),
            sha256: format!("sha256:{}", "2".repeat(64)),
            scope: scope.clone(),
        };
        let new_changed = ProjectSkillApproval {
            slug: "changed-skill".to_string(),
            source: ".agent-flow/skills".to_string(),
            sha256: format!("sha256:{}", "3".repeat(64)),
            scope: scope.clone(),
        };
        let fresh_other = ProjectSkillApproval {
            slug: "other-skill".to_string(),
            source: ".agent-flow/skills".to_string(),
            sha256: format!("sha256:{}", "4".repeat(64)),
            scope,
        };
        let trust = ProjectSkillTrustCatalog {
            candidates: vec![
                desk_protocol::ProjectSkillCandidate {
                    approval: unchanged.clone(),
                    description: "unchanged".to_string(),
                    approved: true,
                },
                desk_protocol::ProjectSkillCandidate {
                    approval: new_changed.clone(),
                    description: "modified on disk".to_string(),
                    approved: false,
                },
                desk_protocol::ProjectSkillCandidate {
                    approval: fresh_other.clone(),
                    description: "new".to_string(),
                    approved: false,
                },
            ],
            saved: vec![unchanged.clone(), old_changed],
            limit: 24,
            version: Some(3),
            issues: Vec::new(),
        };
        assert!(project_skill_needs_reapproval(&trust, &trust.candidates[1]));
        assert!(!project_skill_needs_reapproval(
            &trust,
            &trust.candidates[0]
        ));
        let initial = initial_project_skill_draft(&trust);
        assert_eq!(initial, vec![unchanged.clone()]);
        assert!(!project_trust_is_dirty(&trust, &initial));
        let mut with_other = initial.clone();
        with_other.push(fresh_other.clone());
        assert!(project_trust_is_dirty(&trust, &with_other));
        assert!(!with_other.contains(&new_changed));
        let mut reapproved = initial;
        reapproved.push(new_changed);
        assert!(project_trust_is_dirty(&trust, &reapproved));

        let mut dir_limit_trust = trust;
        dir_limit_trust
            .issues
            .push(desk_protocol::ProjectSkillCatalogIssue {
                code: "directory_limit".to_string(),
                source: Some(".agent-flow/skills".to_string()),
                limit: Some(128),
            });
        assert!(project_trust_blocks_save(&dir_limit_trust));
        assert!(initial_project_skill_draft(&dir_limit_trust).is_empty());
    }
}
