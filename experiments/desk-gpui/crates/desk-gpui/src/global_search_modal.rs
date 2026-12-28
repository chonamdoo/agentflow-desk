pub(crate) mod recall;
mod restore;
use crate::theme::{component_size, dim};
use crate::ui_components::{render_fill_row, render_wrap_row_tight_clamped};
pub(crate) use restore::archived_entry;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use desk_protocol::{
    ProviderRegistry, ServerTranscriptSearchHit, ServerTranscriptSearchQuery,
    ServerTranscriptSearchResponse, highlight_snippet_parts,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Point, ScrollHandle, ScrollStrategy, SharedString, Stateful, Styled, StyledText, Task,
    TextRun, UTF16Selection, UnderlineStyle, UniformListScrollHandle, Window, actions, div,
    prelude::*, px, rgb, rgba, size, uniform_list,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::icons::{IconName, icon_svg};
use crate::lang_format;
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, border, is_primary_shortcut_modifier,
    kbd_chip, neutral_chip, primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::nara::{ConversationFilter, NaraDisplayLang};
use crate::ui_components::{
    format_provider_display_name, render_block_scroll_viewport, render_provider_label,
    truncate_utf8_chars, truncate_utf8_preview,
};

actions!(desk_global_search, [GlobalSearchPaste]);

const SEARCH_DEBOUNCE_MS: u64 = 220;
const SEARCH_PAGE_LIMIT: u32 = 50;
const MODAL_MAX_HEIGHT_PX: f32 = dim::legacy::D580;
const SNIPPET_MAX_CHARS: usize = 180;

/// Project metadata passed to [`GlobalSearchModal`] for filter chips and hit enrichment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchProjectOption {
    pub id: String,
    pub name: String,
}

/// Session metadata passed to [`GlobalSearchModal`] for provider filtering and hit labels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSessionMeta {
    pub id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub provider: String,
    pub role: String,
    pub status: String,
    pub archived: bool,
    pub pinned: bool,
    pub unread: bool,
}

pub type GlobalSearchClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub type GlobalSearchClickProbe = Rc<RefCell<HashMap<&'static str, GlobalSearchClickHandler>>>;

/// Callbacks triggered by [`GlobalSearchModal`] into the host application.
#[derive(Clone)]
pub struct GlobalSearchCallbacks {
    pub on_search: Arc<dyn Fn(u64, ServerTranscriptSearchQuery, bool) + Send + Sync>,
    pub on_jump: Arc<dyn Fn(String, String, String) + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

pub fn hit_kind_label(kind: &str, tool_kind: Option<&str>, lang: NaraDisplayLang) -> &'static str {
    if kind.eq_ignore_ascii_case("tool_call")
        && let Some(tk) = tool_kind
    {
        return match tk.trim().to_ascii_lowercase().as_str() {
            "command" => lang.text("명령", "Command"),
            "file_edit" | "file_read" => lang.text("파일", "File"),
            "search" => lang.text("검색", "Search"),
            "subagent" => lang.text("하위 작업", "Subtask"),
            "mcp" => "MCP",
            "web" => lang.text("웹", "Web"),
            _ => lang.text("도구", "Tool"),
        };
    }
    match kind.trim().to_ascii_lowercase().as_str() {
        "user_message" => lang.text("메시지", "Message"),
        "assistant_message" => lang.text("답변", "Reply"),
        "plan" => lang.text("계획", "Plan"),
        "approval" => lang.text("승인", "Approval"),
        "question" => lang.text("질문", "Question"),
        "tool_call" => lang.text("도구", "Tool"),
        "reasoning" => lang.text("추론", "Reasoning"),
        "error" => lang.text("오류", "Error"),
        _ => lang.text("기록", "Record"),
    }
}

#[cfg(test)]
pub fn hit_kind_label_ko(kind: &str, tool_kind: Option<&str>) -> &'static str {
    hit_kind_label(kind, tool_kind, NaraDisplayLang::Ko)
}

pub fn role_label(role: &str, lang: NaraDisplayLang) -> &'static str {
    match role.trim().to_ascii_lowercase().as_str() {
        "orchestrator" => lang.text("새 일반 대화", "General chat"),
        "pm" => "PM",
        _ => lang.text("에이전트", "Agent"),
    }
}

#[cfg(test)]
pub fn role_label_ko(role: &str) -> &'static str {
    role_label(role, NaraDisplayLang::Ko)
}

/// Maps a provider identifier to its canonical display name from the registry.
pub fn provider_display_name(registry: &ProviderRegistry, provider: &str) -> String {
    let trimmed = provider.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    format_provider_display_name(registry, trimmed)
}

/// Formats a search hit timestamp into a short readable date/time string.
pub fn format_hit_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(value) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return value
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();
    }
    if let Some((date, time)) = trimmed.split_once('T')
        && date.len() == 10
        && let Some(minute) = time.get(..5)
    {
        return format!("{date} {minute}");
    }
    trimmed.chars().take(10).collect()
}

/// Builds bounded UTF-8 text and GPUI highlight ranges for a search hit snippet.
pub fn build_highlighted_snippet(
    hit: &ServerTranscriptSearchHit,
    query: &str,
    palette: &ThemePalette,
) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let parts = if hit.snippet_parts.is_empty() {
        highlight_snippet_parts(&hit.snippet, query)
    } else {
        hit.snippet_parts.clone()
    };
    let highlight_style = HighlightStyle {
        background_color: Some(palette.selection_bg().into()),
        color: Some(rgb(palette.fg).into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };

    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut char_budget = SNIPPET_MAX_CHARS;

    for part in parts {
        if char_budget == 0 {
            text.push('…');
            break;
        }
        let clipped = truncate_utf8_chars(&part.text, char_budget);
        let used_chars = clipped.chars().count();
        let was_truncated = clipped.len() < part.text.len();
        let start = text.len();
        text.push_str(clipped);
        let end = text.len();
        if part.is_match && end > start {
            ranges.push((start..end, highlight_style));
        }
        char_budget = char_budget.saturating_sub(used_chars);
        if was_truncated {
            text.push('…');
            break;
        }
    }

    if text.is_empty() {
        text.push_str(&truncate_utf8_preview(&hit.snippet, SNIPPET_MAX_CHARS, "…"));
    }
    (text, ranges)
}

/// Checks whether a search query is long enough to submit (`>= 1` non-whitespace char).
pub fn can_submit_search_query(query: &str) -> bool {
    let trimmed = query.trim();
    let count = trimmed.chars().count();
    (1..=200).contains(&count)
}

/// Filters hits by active provider and location kind without mutating the underlying results.
#[cfg(test)]
pub fn filter_search_hits<'a>(
    hits: &'a [ServerTranscriptSearchHit],
    sessions: &HashMap<String, SearchSessionMeta>,
    provider_filter: Option<&str>,
    kind_filter: Option<&str>,
) -> Vec<&'a ServerTranscriptSearchHit> {
    filter_search_hits_with_archived(hits, sessions, provider_filter, kind_filter, true)
}

#[cfg(test)]
pub fn filter_search_hits_with_archived<'a>(
    hits: &'a [ServerTranscriptSearchHit],
    sessions: &HashMap<String, SearchSessionMeta>,
    provider_filter: Option<&str>,
    kind_filter: Option<&str>,
    include_archived: bool,
) -> Vec<&'a ServerTranscriptSearchHit> {
    filter_search_hits_with_lang(
        hits,
        sessions,
        provider_filter,
        kind_filter,
        include_archived,
        ConversationFilter::All,
        NaraDisplayLang::Ko,
    )
}

pub fn session_matches_status_filter(
    session: Option<&SearchSessionMeta>,
    status_filter: ConversationFilter,
) -> bool {
    if status_filter == ConversationFilter::All {
        return true;
    }
    let Some(session) = session else {
        return false;
    };
    let status = session.status.trim().to_ascii_lowercase();
    match status_filter {
        ConversationFilter::All => true,
        ConversationFilter::Running => matches!(
            status.as_str(),
            "active" | "working" | "running" | "busy" | "queued" | "starting"
        ),
        ConversationFilter::Waiting => {
            matches!(status.as_str(), "waiting" | "needs_you" | "approval")
        }
        ConversationFilter::Unread => session.unread,
    }
}

#[cfg(test)]
pub fn filter_search_hits_with_lang<'a>(
    hits: &'a [ServerTranscriptSearchHit],
    sessions: &HashMap<String, SearchSessionMeta>,
    provider_filter: Option<&str>,
    kind_filter: Option<&str>,
    include_archived: bool,
    status_filter: ConversationFilter,
    lang: NaraDisplayLang,
) -> Vec<&'a ServerTranscriptSearchHit> {
    filter_search_hits_with_options(
        hits,
        sessions,
        provider_filter,
        kind_filter,
        include_archived,
        status_filter,
        false,
        lang,
    )
}

pub fn filter_search_hits_with_options<'a>(
    hits: &'a [ServerTranscriptSearchHit],
    sessions: &HashMap<String, SearchSessionMeta>,
    provider_filter: Option<&str>,
    kind_filter: Option<&str>,
    include_archived: bool,
    status_filter: ConversationFilter,
    owner_only: bool,
    lang: NaraDisplayLang,
) -> Vec<&'a ServerTranscriptSearchHit> {
    hits.iter()
        .filter(|hit| {
            let session = sessions.get(&hit.session_id);
            if !include_archived && session.is_some_and(|s| s.archived) {
                return false;
            }
            if !(include_archived && session.is_none())
                && !session_matches_status_filter(session, status_filter)
            {
                return false;
            }
            if owner_only && !hit.kind.eq_ignore_ascii_case("user_message") {
                return false;
            }
            if let Some(provider) = provider_filter
                && !provider.is_empty()
            {
                let hit_provider = session.map(|s| s.provider.as_str()).unwrap_or("");
                if !hit_provider.eq_ignore_ascii_case(provider) {
                    return false;
                }
            }
            if let Some(kind_label) = kind_filter
                && !kind_label.is_empty()
                && hit_kind_label(&hit.kind, hit.tool_kind.as_deref(), lang) != kind_label
            {
                return false;
            }
            true
        })
        .collect()
}

#[cfg(test)]
pub fn collect_location_counts(
    hits: &[ServerTranscriptSearchHit],
    sessions: &HashMap<String, SearchSessionMeta>,
    provider_filter: Option<&str>,
) -> Vec<(&'static str, usize)> {
    collect_location_counts_with_archived(hits, sessions, provider_filter, true)
}

#[cfg(test)]
pub fn collect_location_counts_with_archived(
    hits: &[ServerTranscriptSearchHit],
    sessions: &HashMap<String, SearchSessionMeta>,
    provider_filter: Option<&str>,
    include_archived: bool,
) -> Vec<(&'static str, usize)> {
    collect_location_counts_with_lang(
        hits,
        sessions,
        provider_filter,
        include_archived,
        ConversationFilter::All,
        false,
        NaraDisplayLang::Ko,
    )
}

fn collect_location_counts_with_lang(
    hits: &[ServerTranscriptSearchHit],
    sessions: &HashMap<String, SearchSessionMeta>,
    provider_filter: Option<&str>,
    include_archived: bool,
    status_filter: ConversationFilter,
    owner_only: bool,
    lang: NaraDisplayLang,
) -> Vec<(&'static str, usize)> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for hit in filter_search_hits_with_options(
        hits,
        sessions,
        provider_filter,
        None,
        include_archived,
        status_filter,
        owner_only,
        lang,
    ) {
        let label = hit_kind_label(&hit.kind, hit.tool_kind.as_deref(), lang);
        *counts.entry(label).or_insert(0) += 1;
    }
    counts.into_iter().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchErrorKind {
    AuthRevoked,
    Offline,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchAuthState {
    Valid,
    Revoked { at_gen: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchResponseDecision {
    AdoptQueryOk,
    AdoptQueryError(SearchErrorKind),
    ApplyAuthRevokedOnly,
    RecordAuthOkOnly { recovered_from_revoked: bool },
    Ignore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchGenState {
    auth_epoch: u64,
    epoch_min_gen: u64,
    last_issued_gen: u64,
    active_query_gen: Option<u64>,
    active_cursor: Option<String>,
    highest_auth_ok_gen: u64,
    auth_state: SearchAuthState,
}

impl Default for SearchGenState {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchGenState {
    pub fn new() -> Self {
        Self {
            auth_epoch: 1,
            epoch_min_gen: 0,
            last_issued_gen: 0,
            active_query_gen: None,
            active_cursor: None,
            highest_auth_ok_gen: 0,
            auth_state: SearchAuthState::Valid,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn auth_epoch(&self) -> u64 {
        self.auth_epoch
    }

    #[cfg(test)]
    pub fn active_query_gen(&self) -> Option<u64> {
        self.active_query_gen
    }

    pub fn active_cursor(&self) -> Option<&str> {
        self.active_cursor.as_deref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn highest_auth_ok_gen(&self) -> u64 {
        self.highest_auth_ok_gen
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn auth_state(&self) -> SearchAuthState {
        self.auth_state
    }

    pub fn is_auth_revoked(&self) -> bool {
        matches!(self.auth_state, SearchAuthState::Revoked { .. })
    }

    #[cfg(test)]
    pub fn begin_query(&mut self) -> u64 {
        self.begin_query_with_cursor(None)
    }

    pub fn begin_query_with_cursor(&mut self, cursor: Option<String>) -> u64 {
        self.last_issued_gen = self.last_issued_gen.saturating_add(1);
        self.active_query_gen = Some(self.last_issued_gen);
        self.active_cursor = cursor;
        self.last_issued_gen
    }

    pub fn cancel_active_query(&mut self) {
        self.active_query_gen = None;
        self.active_cursor = None;
    }

    pub fn reset_connection(&mut self) {
        self.auth_epoch = self.auth_epoch.saturating_add(1);
        self.epoch_min_gen = self.last_issued_gen;
        self.active_query_gen = None;
        self.active_cursor = None;
        self.highest_auth_ok_gen = 0;
        self.auth_state = SearchAuthState::Valid;
    }

    pub fn is_in_current_epoch(&self, response_gen: u64) -> bool {
        response_gen > self.epoch_min_gen && response_gen <= self.last_issued_gen
    }

    pub fn on_response(
        &mut self,
        response_gen: u64,
        outcome: Result<(), SearchErrorKind>,
    ) -> SearchResponseDecision {
        if !self.is_in_current_epoch(response_gen) {
            return SearchResponseDecision::Ignore;
        }
        let is_active = self
            .active_query_gen
            .is_some_and(|active| should_apply_search_response(active, response_gen));
        match outcome {
            Ok(()) => {
                if response_gen > self.highest_auth_ok_gen {
                    self.highest_auth_ok_gen = response_gen;
                }
                let recovered_from_revoked = match self.auth_state {
                    SearchAuthState::Revoked { at_gen } if response_gen > at_gen => {
                        self.auth_state = SearchAuthState::Valid;
                        true
                    }
                    _ => false,
                };
                if is_active && self.auth_state == SearchAuthState::Valid {
                    self.active_query_gen = None;
                    self.active_cursor = None;
                    SearchResponseDecision::AdoptQueryOk
                } else {
                    SearchResponseDecision::RecordAuthOkOnly {
                        recovered_from_revoked,
                    }
                }
            }
            Err(SearchErrorKind::AuthRevoked) => {
                if response_gen <= self.highest_auth_ok_gen {
                    return SearchResponseDecision::Ignore;
                }
                if let SearchAuthState::Revoked { at_gen } = self.auth_state
                    && response_gen <= at_gen
                {
                    if is_active {
                        self.active_query_gen = None;
                        self.active_cursor = None;
                        return SearchResponseDecision::AdoptQueryError(
                            SearchErrorKind::AuthRevoked,
                        );
                    }
                    return SearchResponseDecision::Ignore;
                }
                self.auth_state = SearchAuthState::Revoked {
                    at_gen: response_gen,
                };
                if is_active {
                    self.active_query_gen = None;
                    self.active_cursor = None;
                    SearchResponseDecision::AdoptQueryError(SearchErrorKind::AuthRevoked)
                } else {
                    SearchResponseDecision::ApplyAuthRevokedOnly
                }
            }
            Err(kind) => {
                if is_active {
                    self.active_query_gen = None;
                    self.active_cursor = None;
                    if self.is_auth_revoked() {
                        SearchResponseDecision::Ignore
                    } else {
                        SearchResponseDecision::AdoptQueryError(kind)
                    }
                } else {
                    SearchResponseDecision::Ignore
                }
            }
        }
    }
}

pub fn resolve_pagination_next_cursor(
    requested_cursor: Option<&str>,
    response_next_cursor: Option<&str>,
    added_new_items: usize,
    append: bool,
) -> Option<String> {
    let next = response_next_cursor
        .map(str::trim)
        .filter(|c| !c.is_empty())?;
    if append {
        if added_new_items == 0 {
            return None;
        }
        if requested_cursor.map(str::trim) == Some(next) {
            return None;
        }
    }
    Some(next.to_string())
}

pub fn offline_search_error_message() -> &'static str {
    "Nara 서버에 연결되지 않았습니다. 연결 복구 후 다시 검색해 주세요."
}

pub fn auth_revoked_search_error_message() -> &'static str {
    "인증이 만료되었거나 기기 권한이 철회되었습니다. 다시 연결해 주세요."
}

pub fn classify_search_error_message(raw: &str) -> (SearchErrorKind, String) {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("remote attach session revoked")
        || lower.starts_with("http error 401:")
        || lower.starts_with("http error 403:")
        || lower.contains("http 401")
        || lower.contains("http 403")
        || raw.contains("권한이 철회")
        || raw.contains("인증이 만료")
    {
        return (
            SearchErrorKind::AuthRevoked,
            auth_revoked_search_error_message().to_string(),
        );
    }
    if lower.starts_with("transport error:")
        || raw.contains("Nara 서버에 연결되지 않았습니다")
        || raw.contains("연결 복구 후")
    {
        return (
            SearchErrorKind::Offline,
            offline_search_error_message().to_string(),
        );
    }
    if lower.starts_with("invalid configuration:") {
        return (
            SearchErrorKind::Other,
            "검색 조건을 확인해 주세요.".to_string(),
        );
    }
    (SearchErrorKind::Other, raw.to_string())
}

pub fn should_apply_search_response(active_gen: u64, response_gen: u64) -> bool {
    active_gen > 0 && active_gen == response_gen
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirectoryEntry {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) detail: String,
}

fn directory_label(value: &str) -> String {
    let Some((prefix_end, _)) = value.char_indices().nth(17) else {
        return value.to_owned();
    };
    let Some((suffix_start, _)) = value.char_indices().rev().nth(11) else {
        return value.to_owned();
    };
    if suffix_start <= prefix_end + '…'.len_utf8() {
        return value.to_owned();
    }
    format!("{}…{}", &value[..prefix_end], &value[suffix_start..])
}

fn matching_entries(entries: &[DirectoryEntry], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            needle.is_empty()
                || entry.title.to_lowercase().contains(&needle)
                || entry.detail.to_lowercase().contains(&needle)
        })
        .map(|(index, _)| index)
        .collect()
}

type DirectoryPick = Rc<dyn Fn(&str, &mut Window, &mut App)>;

struct Directory {
    title: &'static str,
    entries: Vec<DirectoryEntry>,
    matches: Vec<usize>,
    scroll: UniformListScrollHandle,
    previous_query: ComposerBuffer,
    pick: Option<DirectoryPick>,
    load: Option<Task<()>>,
    load_error: Option<&'static str>,
    restore: Option<restore::DirectoryRestore>,
}

impl Directory {
    fn entry(&self, index: usize) -> Option<&DirectoryEntry> {
        self.entries.get(*self.matches.get(index)?)
    }

    #[cfg(feature = "test-support")]
    fn lines(&self) -> Vec<String> {
        (0..self.matches.len())
            .filter_map(|ix| self.entry(ix))
            .map(|entry| {
                let detail = self.refusal(&entry.id).unwrap_or(&entry.detail);
                format!("{} | {detail}", entry.title)
            })
            .chain(self.restored().map(str::to_string))
            .collect()
    }

    fn refusal(&self, id: &str) -> Option<&'static str> {
        self.restore.as_ref()?.refusal(id)
    }

    fn restored(&self) -> Option<&str> {
        self.restore.as_ref()?.restored()
    }
}

/// Modal dialog for searching across all session transcripts with project, provider, and kind filters.
pub struct GlobalSearchModal {
    recall: recall::Recall,
    memory_change_pending: bool,
    pub focus_handle: FocusHandle,
    cursor_blink: CursorBlink,
    scroll_handle: ScrollHandle,
    query_buffer: ComposerBuffer,
    input_bounds: Option<Bounds<Pixels>>,
    caret_x: Option<Pixels>,
    theme_mode: ThemeMode,
    display_lang: NaraDisplayLang,
    registry: ProviderRegistry,
    projects: Vec<SearchProjectOption>,
    sessions: HashMap<String, SearchSessionMeta>,
    project_filter: Option<String>,
    provider_filter: Option<String>,
    kind_filter: Option<String>,
    status_filter: ConversationFilter,
    owner_only: bool,
    include_archived: bool,
    hits: Vec<ServerTranscriptSearchHit>,
    hit_row_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    executed_query: String,
    next_cursor: Option<String>,
    loading: bool,
    loading_more: bool,
    error: Option<String>,
    #[cfg(any(test, feature = "test-support"))]
    error_kind: Option<SearchErrorKind>,
    selected_index: usize,
    gen_state: SearchGenState,
    debounce_task: Option<Task<()>>,
    directory: Option<Directory>,
    restoring_sessions: HashSet<String>,
    callbacks: GlobalSearchCallbacks,
    pub click_probe: Option<GlobalSearchClickProbe>,
}

impl GlobalSearchModal {
    /// Creates a new [`GlobalSearchModal`] instance with focus and scroll handles.
    pub fn new(cx: &mut Context<Self>, callbacks: GlobalSearchCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            cursor_blink: CursorBlink::default(),
            scroll_handle: ScrollHandle::new(),
            query_buffer: ComposerBuffer::new(),
            input_bounds: None,
            caret_x: None,
            theme_mode: ThemeMode::Dark,
            display_lang: NaraDisplayLang::Ko,
            registry: ProviderRegistry::default(),
            projects: Vec::new(),
            sessions: HashMap::new(),
            project_filter: None,
            provider_filter: None,
            kind_filter: None,
            status_filter: ConversationFilter::All,
            owner_only: false,
            include_archived: false,
            hits: Vec::new(),
            hit_row_bounds: Rc::new(RefCell::new(Vec::new())),
            executed_query: String::new(),
            next_cursor: None,
            loading: false,
            loading_more: false,
            error: None,
            #[cfg(any(test, feature = "test-support"))]
            error_kind: None,
            selected_index: 0,
            gen_state: SearchGenState::new(),
            debounce_task: None,
            directory: None,
            restoring_sessions: HashSet::new(),
            callbacks,
            recall: Default::default(),
            memory_change_pending: false,
            click_probe: None,
        }
    }

    pub(crate) fn open_directory(
        &mut self,
        title: &'static str,
        entries: Vec<DirectoryEntry>,
        pick: Option<DirectoryPick>,
        cx: &mut Context<Self>,
    ) {
        self.leave_directory();
        self.clear_search_state();
        self.directory = Some(Directory {
            title,
            matches: (0..entries.len()).collect(),
            entries,
            scroll: UniformListScrollHandle::new(),
            previous_query: std::mem::replace(&mut self.query_buffer, ComposerBuffer::new()),
            pick,
            load: None,
            load_error: None,
            restore: None,
        });
        cx.notify();
    }

    pub(crate) fn load_directory(
        &mut self,
        load: impl Future<Output = Result<Vec<DirectoryEntry>, &'static str>> + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(directory) = &mut self.directory else {
            return;
        };
        directory.load = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            let _ = this.update(cx, |modal, cx| {
                let Some(directory) = &mut modal.directory else {
                    return;
                };
                directory.load = None;
                match result {
                    Ok(entries) => {
                        directory.entries = entries;
                        modal.refilter_directory();
                    }
                    Err(error) => directory.load_error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn directory_count(&self) -> Option<usize> {
        self.directory.as_ref().map(|d| d.matches.len())
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn directory_lines(&self) -> Vec<String> {
        self.directory.iter().flat_map(Directory::lines).collect()
    }

    #[cfg(feature = "test-support")]
    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    #[cfg(feature = "test-support")]
    pub fn scroll_offset_y(&self) -> f32 {
        f32::from(self.scroll_handle.offset().y)
    }

    #[cfg(feature = "test-support")]
    pub fn visible_hit_count(&self) -> usize {
        self.visible_hits().len()
    }

    #[cfg(feature = "test-support")]
    pub fn error_message(&self) -> Option<&str> {
        self.error.as_deref()
    }

    #[cfg(feature = "test-support")]
    pub fn error_kind(&self) -> Option<SearchErrorKind> {
        self.error_kind
    }

    #[cfg(feature = "test-support")]
    pub fn is_loading(&self) -> bool {
        self.loading || self.loading_more
    }

    #[cfg(feature = "test-support")]
    pub fn hit_at(&self, index: usize) -> Option<ServerTranscriptSearchHit> {
        self.visible_hits().get(index).copied().cloned()
    }

    #[cfg(feature = "test-support")]
    pub fn hit_session_title(&self, session_id: &str) -> Option<&str> {
        self.sessions.get(session_id).map(|s| s.title.as_str())
    }

    #[cfg(feature = "test-support")]
    pub fn executed_query_for_test(&self) -> &str {
        self.executed_query.as_str()
    }

    #[cfg(feature = "test-support")]
    pub fn auth_state_for_test(&self) -> SearchAuthState {
        self.gen_state.auth_state()
    }

    #[cfg(feature = "test-support")]
    pub fn auth_epoch_for_test(&self) -> u64 {
        self.gen_state.auth_epoch()
    }

    #[cfg(feature = "test-support")]
    pub fn highest_auth_ok_gen_for_test(&self) -> u64 {
        self.gen_state.highest_auth_ok_gen()
    }

    pub fn include_archived(&self) -> bool {
        self.include_archived
    }

    pub fn set_include_archived(&mut self, include_archived: bool, cx: &mut Context<Self>) {
        if self.include_archived != include_archived {
            self.include_archived = include_archived;
            self.prune_unavailable_kind_filter();
            self.trigger_search(None, false, cx);
            cx.notify();
        }
    }

    pub fn set_project_filter(&mut self, project_id: Option<String>, cx: &mut Context<Self>) {
        if self.project_filter != project_id {
            self.project_filter = project_id;
            self.trigger_search(None, false, cx);
            cx.notify();
        }
    }

    pub fn set_provider_filter(&mut self, provider: Option<String>, cx: &mut Context<Self>) {
        self.provider_filter = provider;
        self.prune_unavailable_kind_filter();
        self.selected_index = 0;
        self.scroll_handle.set_offset(Point::default());
        cx.notify();
    }

    pub fn set_kind_filter(&mut self, kind: Option<String>, cx: &mut Context<Self>) {
        self.kind_filter = kind;
        self.selected_index = 0;
        self.scroll_handle.set_offset(Point::default());
        cx.notify();
    }

    pub fn set_status_filter(&mut self, status: ConversationFilter, cx: &mut Context<Self>) {
        if self.status_filter != status {
            self.status_filter = status;
            self.prune_unavailable_kind_filter();
            self.selected_index = 0;
            self.scroll_handle.set_offset(Point::default());
            cx.notify();
        }
    }

    pub fn set_owner_only(&mut self, owner_only: bool, cx: &mut Context<Self>) {
        if self.owner_only != owner_only {
            self.owner_only = owner_only;
            self.prune_unavailable_kind_filter();
            self.selected_index = 0;
            self.scroll_handle.set_offset(Point::default());
            cx.notify();
        }
    }

    pub fn sync_unread_session_ids(
        &mut self,
        unread_ids: &std::collections::BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for (id, meta) in &mut self.sessions {
            let next_unread = unread_ids.contains(id);
            if meta.unread != next_unread {
                meta.unread = next_unread;
                changed = true;
            }
        }
        if changed {
            self.prune_unavailable_kind_filter();
            cx.notify();
        }
    }

    fn prune_unavailable_kind_filter(&mut self) {
        let Some(active_kind) = self.kind_filter.as_deref() else {
            return;
        };
        let available = collect_location_counts_with_lang(
            &self.hits,
            &self.sessions,
            self.provider_filter.as_deref(),
            self.include_archived,
            self.status_filter,
            self.owner_only,
            self.display_lang,
        );
        if !available.iter().any(|(label, _)| *label == active_kind) {
            self.kind_filter = None;
        }
    }

    fn leave_directory(&mut self) -> Option<Directory> {
        let mut directory = self.directory.take()?;
        std::mem::swap(&mut self.query_buffer, &mut directory.previous_query);
        self.selected_index = 0;
        Some(directory)
    }

    fn set_error_kind(&mut self, kind: Option<SearchErrorKind>) {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.error_kind = kind;
        }
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = kind;
    }

    fn clear_search_state(&mut self) {
        self.recall.cancel();
        self.debounce_task = None;
        self.gen_state.cancel_active_query();
        self.hits.clear();
        self.hit_row_bounds.borrow_mut().clear();
        self.executed_query.clear();
        self.next_cursor = None;
        self.loading = false;
        self.loading_more = false;
        if self.gen_state.is_auth_revoked() {
            self.set_error_kind(Some(SearchErrorKind::AuthRevoked));
            if self.error.is_none() {
                self.error = Some(auth_revoked_search_error_message().to_string());
            }
        } else {
            self.error = None;
            self.set_error_kind(None);
        }
        self.selected_index = 0;
        self.kind_filter = None;
        self.scroll_handle.set_offset(Point::default());
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn on_transport_disconnected(&mut self, cx: &mut Context<Self>) {
        if self.directory.is_some() {
            return;
        }
        if self.gen_state.is_auth_revoked() {
            self.clear_search_state();
            cx.notify();
            return;
        }
        self.clear_search_state();
        self.error_kind = Some(SearchErrorKind::Offline);
        self.error = Some(offline_search_error_message().to_string());
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn on_transport_reconnected(&mut self, is_modal_open: bool, cx: &mut Context<Self>) {
        if self.directory.is_some() {
            return;
        }
        if self.gen_state.is_auth_revoked() {
            return;
        }
        if self.error_kind == Some(SearchErrorKind::Offline) {
            self.error = None;
            self.error_kind = None;
        }
        if is_modal_open && can_submit_search_query(self.query_buffer.text()) {
            self.trigger_search(None, false, cx);
        } else {
            cx.notify();
        }
    }

    pub fn reset_connection(&mut self, cx: &mut Context<Self>) {
        self.recall = Default::default();
        self.leave_directory();
        self.restoring_sessions.clear();
        self.gen_state.reset_connection();
        self.clear_search_state();
        self.query_buffer.clear();
        self.projects.clear();
        self.sessions.clear();
        self.project_filter = None;
        self.provider_filter = None;
        self.status_filter = ConversationFilter::All;
        self.include_archived = false;
        self.owner_only = false;
        self.set_registry(Default::default());
        cx.notify();
    }

    pub fn close_search(&mut self) {
        self.recall = Default::default();
        self.leave_directory();
        self.clear_search_state();
    }

    fn choose_entry(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(directory) = self.leave_directory() else {
            return;
        };
        if let Some(pick) = directory.pick {
            (self.callbacks.on_close)();
            pick(id, window, cx);
        } else {
            self.project_filter = self
                .projects
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.id.clone());
            self.trigger_search(None, false, cx);
        }
        cx.notify();
    }

    fn cancel_directory(&mut self, cx: &mut Context<Self>) {
        if self.leave_directory().is_some_and(|d| d.pick.is_none()) {
            self.trigger_search(None, false, cx);
            cx.notify();
        } else {
            (self.callbacks.on_close)();
        }
    }

    fn refilter_directory(&mut self) {
        if let Some(directory) = self.directory.as_mut() {
            directory.matches = matching_entries(&directory.entries, self.query_buffer.text());
            directory.scroll = UniformListScrollHandle::new();
            self.selected_index = 0;
        }
    }

    pub(crate) fn project_pm_sessions(&self, project_id: &str) -> Vec<DirectoryEntry> {
        pm_session_entries(&self.sessions, project_id)
    }

    pub(crate) fn session_status(&self, session_id: &str) -> Option<&str> {
        self.sessions.get(session_id).map(|s| s.status.as_str())
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_display_lang(&mut self, lang: NaraDisplayLang, cx: &mut Context<Self>) {
        if self.display_lang != lang {
            self.display_lang = lang;
            self.kind_filter = None;
            cx.notify();
        }
    }

    pub fn set_snapshot_context(
        &mut self,
        projects: Vec<SearchProjectOption>,
        sessions: HashMap<String, SearchSessionMeta>,
        cx: &mut Context<Self>,
    ) {
        let removed_session = self.sessions.keys().any(|id| !sessions.contains_key(id));
        let archived_changed = self.sessions.iter().any(|(id, prev)| {
            sessions
                .get(id)
                .is_some_and(|next| next.archived != prev.archived)
        });
        let had_active_search = self.directory.is_none()
            && !self.gen_state.is_auth_revoked()
            && (self.loading
                || !self.executed_query.is_empty()
                || !self.hits.is_empty()
                || self.error.is_some());
        if self.directory.is_some() && self.projects != projects {
            self.close_search();
            (self.callbacks.on_close)();
        }
        self.projects = projects;
        self.sessions = sessions;
        let mut invalidated = false;
        if removed_session || archived_changed {
            self.clear_search_state();
            invalidated = true;
        }
        if let Some(pid) = self.project_filter.as_deref()
            && !self.projects.iter().any(|p| p.id == pid)
        {
            self.project_filter = None;
            self.clear_search_state();
            invalidated = true;
        }
        if invalidated && had_active_search && can_submit_search_query(self.query_buffer.text()) {
            self.trigger_search(None, false, cx);
            return;
        }
        cx.notify();
    }

    pub fn open_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gen_state.is_auth_revoked() {
            self.set_error_kind(Some(SearchErrorKind::AuthRevoked));
            if self.error.is_none() {
                self.error = Some(auth_revoked_search_error_message().to_string());
            }
        } else {
            self.error = None;
            self.set_error_kind(None);
        }
        self.selected_index = 0;
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        if self.directory.is_none() && !self.loading && !self.gen_state.is_auth_revoked() {
            self.trigger_search(None, false, cx);
        }
        cx.notify();
    }

    pub fn apply_search_result(
        &mut self,
        request_gen: u64,
        append: bool,
        result: Result<ServerTranscriptSearchResponse, String>,
        cx: &mut Context<Self>,
    ) {
        let requested_cursor = self.gen_state.active_cursor().map(str::to_string);
        match result {
            Ok(resp) => match self.gen_state.on_response(request_gen, Ok(())) {
                SearchResponseDecision::AdoptQueryOk => {
                    self.loading = false;
                    self.loading_more = false;
                    self.error = None;
                    self.set_error_kind(None);
                    self.executed_query = resp.query;
                    let added_new_items = if append {
                        let mut added = 0usize;
                        for hit in resp.hits {
                            if !self.hits.iter().any(|existing| {
                                existing.session_id == hit.session_id
                                    && existing.item_id == hit.item_id
                            }) {
                                self.hits.push(hit);
                                added += 1;
                            }
                        }
                        added
                    } else {
                        let count = resp.hits.len();
                        self.hits = resp.hits;
                        self.selected_index = 0;
                        self.kind_filter = None;
                        count
                    };
                    self.next_cursor = resolve_pagination_next_cursor(
                        requested_cursor.as_deref(),
                        resp.next_cursor.as_deref(),
                        added_new_items,
                        append,
                    );
                    cx.notify();
                }
                SearchResponseDecision::RecordAuthOkOnly {
                    recovered_from_revoked: true,
                } => {
                    self.error = None;
                    self.set_error_kind(None);
                    cx.notify();
                }
                SearchResponseDecision::RecordAuthOkOnly {
                    recovered_from_revoked: false,
                }
                | SearchResponseDecision::Ignore
                | SearchResponseDecision::AdoptQueryError(_)
                | SearchResponseDecision::ApplyAuthRevokedOnly => {}
            },
            Err(raw_err) => {
                let (kind, message) = classify_search_error_message(&raw_err);
                match self.gen_state.on_response(request_gen, Err(kind)) {
                    SearchResponseDecision::AdoptQueryError(applied_kind) => {
                        self.loading = false;
                        self.loading_more = false;
                        self.hits.clear();
                        self.hit_row_bounds.borrow_mut().clear();
                        self.executed_query.clear();
                        self.next_cursor = None;
                        self.selected_index = 0;
                        self.kind_filter = None;
                        self.scroll_handle.set_offset(Point::default());
                        self.set_error_kind(Some(applied_kind));
                        self.error = Some(message);
                        cx.notify();
                    }
                    SearchResponseDecision::ApplyAuthRevokedOnly => {
                        self.loading = false;
                        self.loading_more = false;
                        self.hits.clear();
                        self.hit_row_bounds.borrow_mut().clear();
                        self.executed_query.clear();
                        self.next_cursor = None;
                        self.selected_index = 0;
                        self.kind_filter = None;
                        self.scroll_handle.set_offset(Point::default());
                        self.set_error_kind(Some(SearchErrorKind::AuthRevoked));
                        self.error = Some(message);
                        cx.notify();
                    }
                    SearchResponseDecision::Ignore
                    | SearchResponseDecision::AdoptQueryOk
                    | SearchResponseDecision::RecordAuthOkOnly { .. } => {}
                }
            }
        }
    }

    fn schedule_debounced_search(&mut self, cx: &mut Context<Self>) {
        self.recall.cancel();
        if self.directory.is_some() {
            self.refilter_directory();
            cx.notify();
            return;
        }
        self.clear_search_state();
        if self.gen_state.is_auth_revoked() || !can_submit_search_query(self.query_buffer.text()) {
            cx.notify();
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SEARCH_DEBOUNCE_MS))
                .await;
            let _ = this.update(cx, |modal, cx| {
                modal.trigger_search(None, false, cx);
            });
        });
        self.debounce_task = Some(task);
    }

    fn trigger_search(&mut self, cursor: Option<String>, append: bool, cx: &mut Context<Self>) {
        if self.directory.is_some() || self.gen_state.is_auth_revoked() {
            return;
        }
        self.debounce_task = None;
        let q = self.query_buffer.text().trim().to_string();
        if !can_submit_search_query(&q) {
            return;
        }
        let (effective_cursor, effective_append) = if append
            && !self.executed_query.trim().is_empty()
            && q == self.executed_query.trim()
        {
            (cursor, true)
        } else {
            (None, false)
        };
        let request_gen = self
            .gen_state
            .begin_query_with_cursor(effective_cursor.clone());
        if effective_append {
            self.loading_more = true;
        } else {
            self.loading = true;
            self.loading_more = false;
            self.next_cursor = None;
            self.hits.clear();
            self.hit_row_bounds.borrow_mut().clear();
            self.executed_query.clear();
            self.selected_index = 0;
            self.scroll_handle.set_offset(Point::default());
        }
        self.error = None;
        self.set_error_kind(None);
        let query = ServerTranscriptSearchQuery {
            q,
            project_id: self.project_filter.clone(),
            session_id: None,
            include_archived: Some(self.include_archived),
            limit: Some(SEARCH_PAGE_LIMIT),
            cursor: effective_cursor,
        };
        (self.callbacks.on_search)(request_gen, query, effective_append);
        cx.notify();
    }

    fn visible_hits(&self) -> Vec<&ServerTranscriptSearchHit> {
        filter_search_hits_with_options(
            &self.hits,
            &self.sessions,
            self.provider_filter.as_deref(),
            self.kind_filter.as_deref(),
            self.include_archived,
            self.status_filter,
            self.owner_only,
            self.display_lang,
        )
    }

    fn jump_to_hit(&self, hit: &ServerTranscriptSearchHit) {
        (self.callbacks.on_jump)(
            hit.session_id.clone(),
            hit.thread_id.clone(),
            hit.anchor_item_id.clone(),
        );
    }

    fn reveal_selected_hit(&self) {
        let bounds_list = self.hit_row_bounds.borrow();
        let Some(row) = bounds_list.get(self.selected_index).copied() else {
            return;
        };
        let viewport = self.scroll_handle.bounds();
        let zero = Pixels::default();
        if viewport.size.height <= zero {
            return;
        }
        let delta = if row.top() < viewport.top() {
            viewport.top() - row.top()
        } else if row.bottom() > viewport.bottom() {
            viewport.bottom() - row.bottom()
        } else {
            return;
        };
        let max_y = self.scroll_handle.max_offset().height.max(zero);
        let next_y = (self.scroll_handle.offset().y + delta).clamp(-max_y, zero);
        self.scroll_handle.set_offset(gpui::point(zero, next_y));
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.directory.as_ref().map_or_else(
            || self.visible_hits().len(),
            |directory| directory.matches.len(),
        );
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let next = self
            .selected_index
            .saturating_add_signed(delta)
            .min(len - 1);
        if next != self.selected_index {
            self.selected_index = next;
            if let Some(directory) = &self.directory {
                directory
                    .scroll
                    .scroll_to_item(next, ScrollStrategy::Center);
            } else {
                self.reveal_selected_hit();
            }
            cx.notify();
        }
    }

    fn handle_paste(
        &mut self,
        _: &GlobalSearchPaste,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            let clean = text.replace(['\r', '\n'], " ");
            self.query_buffer.replace_text_in_range(None, &clean);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            self.schedule_debounced_search(cx);
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if self.query_buffer.is_composing() {
            return;
        }
        if key == "escape" {
            self.cancel_directory(cx);
            cx.stop_propagation();
            return;
        }
        if self.directory.is_none() {
            if self.handle_recall_key(event, cx) {
                cx.stop_propagation();
                return;
            }
            if self.recall.open() {
                return;
            }
        }
        if let Some(directory) = &self.directory {
            match key {
                "home" => self.move_selection(isize::MIN, cx),
                "end" => self.move_selection(isize::MAX, cx),
                "enter" => {
                    if let Some(entry) = directory.entry(self.selected_index) {
                        let id = entry.id.clone();
                        self.choose_entry(&id, _window, cx);
                    }
                }
                _ => return self.handle_query_key(event, cx),
            }
            cx.stop_propagation();
            return;
        }
        self.handle_query_key(event, cx);
    }

    fn handle_query_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let primary = is_primary_shortcut_modifier(&event.keystroke.modifiers);
        if primary && key == "a" {
            self.query_buffer.select_all();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if primary && key == "c" {
            if let Some(selected) = self.query_buffer.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            cx.stop_propagation();
            return;
        }
        if primary && key == "x" {
            if let Some(selected) = self.query_buffer.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                self.query_buffer.replace_text_in_range(None, "");
                self.schedule_debounced_search(cx);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        match key {
            "up" => {
                self.move_selection(-1, cx);
                cx.stop_propagation();
            }
            "down" => {
                self.move_selection(1, cx);
                cx.stop_propagation();
            }
            "enter" => {
                let current_trimmed = self.query_buffer.text().trim();
                let visible = self.visible_hits();
                if self.error.is_none()
                    && !visible.is_empty()
                    && current_trimmed == self.executed_query.trim()
                {
                    let idx = self.selected_index.min(visible.len().saturating_sub(1));
                    let hit = visible[idx].clone();
                    self.jump_to_hit(&hit);
                } else {
                    self.debounce_task = None;
                    self.trigger_search(None, false, cx);
                }
                cx.stop_propagation();
            }
            "backspace" => {
                if self.query_buffer.backspace() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    self.schedule_debounced_search(cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "delete" => {
                if self.query_buffer.delete() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    self.schedule_debounced_search(cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "left" => {
                self.query_buffer.move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.query_buffer.move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.query_buffer.move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.query_buffer.move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn render_directory(
        &self,
        directory: &Directory,
        input: SearchQueryInputHook,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let count = directory.matches.len();
        let header = render_fill_row()
            .child(div().flex_1().min_w_0().overflow_hidden().child(input))
            .when(!self.query_buffer.text().is_empty(), |row| {
                row.child(
                    render_filter_pill(
                        "directory-clear",
                        lang.text("지우기", "Clear"),
                        false,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.query_buffer.clear();
                        this.refilter_directory();
                        cx.notify();
                    })),
                )
            })
            .child(
                render_filter_pill(
                    "directory-close",
                    lang.text("닫기", "Close"),
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| this.cancel_directory(cx))),
            );
        let heading = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S4U))
            .py(px(space::S2U))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg2))
            .child(
                if directory.load.is_some() || directory.load_error.is_some() {
                    directory.title.to_string()
                } else {
                    lang_format!(lang, "{} · {}개", "{} · {}", directory.title, count)
                },
            );
        let restored = directory
            .restored()
            .map(|text| restore::render_restored_note(text.to_string(), palette));
        let heading = div()
            .w_full()
            .flex_shrink_0()
            .child(heading)
            .children(restored);
        let body = div().flex_1().min_h_0().w_full().overflow_hidden();
        let body = if count == 0 {
            let message = if directory.load.is_some() {
                lang.text(
                    "보관한 대화를 불러오는 중입니다.",
                    "Loading archived chats.",
                )
            } else if let Some(error) = directory.load_error {
                error
            } else if directory.entries.is_empty() && directory.restore.is_some() {
                lang.text("보관한 대화가 없어요.", "No archived chats.")
            } else if directory.entries.is_empty() {
                lang.text("표시할 항목이 없습니다.", "No items to show.")
            } else {
                lang.text(
                    "일치하는 항목이 없어요. 다른 이름이나 이름의 일부를 입력하세요.",
                    "No matching items. Try another name or part of a name.",
                )
            };
            body.flex()
                .items_center()
                .justify_center()
                .text_color(rgb(palette.fg2))
                .child(message)
        } else {
            body.child(
                uniform_list(
                    "directory-results",
                    count,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some((directory, entry)) = this
                                .directory
                                .as_ref()
                                .and_then(|d| d.entry(ix).map(|entry| (d, entry)))
                            else {
                                continue;
                            };
                            let refusal = directory.refusal(&entry.id);
                            let actions = directory
                                .restore
                                .as_ref()
                                .map(|_| this.render_restore_actions(ix, &entry.id, palette, cx));
                            let id = entry.id.clone();
                            let selected = ix == this.selected_index;
                            rows.push(
                                div()
                                    .id(("directory-row", ix))
                                    .w_full()
                                    .flex_shrink_0()
                                    .px(px(space::S4U))
                                    .py(px(space::S2U))
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S3U))
                                    .bg(if selected {
                                        rgb(palette.s2)
                                    } else {
                                        rgb(palette.s1)
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line)
                                    })
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.choose_entry(&id, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(space::S1U))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(type_scale::BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.fg))
                                                    .child(directory_label(&entry.title)),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(type_scale::XS2))
                                                    .text_color(rgb(if refusal.is_some() {
                                                        palette.failed
                                                    } else {
                                                        palette.fg2
                                                    }))
                                                    .child(refusal.map_or_else(
                                                        || entry.detail.clone(),
                                                        str::to_string,
                                                    )),
                                            ),
                                    )
                                    .children(actions),
                            );
                        }
                        rows
                    }),
                )
                .track_scroll(directory.scroll.clone())
                .size_full(),
            )
        };
        let footer = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S4U))
            .py(px(space::S2U))
            .border_t_1()
            .border_color(rgba(palette.line))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg2))
            .when_some(directory.entry(self.selected_index), |footer, entry| {
                footer.child(div().truncate().text_color(rgb(palette.fg)).child(format!(
                    "{} / {count}   {}",
                    self.selected_index + 1,
                    entry.title
                )))
            })
            .child(lang.text(
                "↑ ↓ 이동    Home 처음    End 마지막    Enter 선택    Esc 돌아가기",
                "↑ ↓ Move    Home First    End Last    Enter Select    Esc Back",
            ));
        build_global_search_card_shell(palette, header, heading, body, footer)
    }

    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
    }

    fn available_providers(&self) -> Vec<String> {
        let mut set: Vec<String> = Vec::new();
        for s in self.sessions.values() {
            let p = self.registry.normalize_or_raw(&s.provider);
            if !p.is_empty() && !set.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                set.push(p);
            }
        }
        if set.is_empty() {
            for p in self.registry.ids() {
                set.push(p.to_string());
            }
        }
        set.sort();
        set
    }
}

impl Focusable for GlobalSearchModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for GlobalSearchModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.query_buffer
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.query_buffer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.query_buffer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.query_buffer.marked_text_range_utf16().is_some() {
            self.query_buffer.unmark_text();
            self.schedule_debounced_search(cx);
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
        let clean = text.replace(['\r', '\n'], " ");
        self.query_buffer.replace_text_in_range(range_utf16, &clean);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.schedule_debounced_search(cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean = new_text.replace(['\r', '\n'], " ");
        self.query_buffer
            .replace_and_mark_text_in_range(range_utf16, &clean, new_selected_range);
        self.refilter_directory();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.input_bounds.unwrap_or(element_bounds);
        let x = self.caret_x.unwrap_or_else(|| base.left() + px(space::S1U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S1_5U)),
            size(px(space::S3U), px(space::S5U)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct SearchQueryInputHook {
    modal: Option<Entity<GlobalSearchModal>>,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    blink_visible: bool,
}

impl IntoElement for SearchQueryInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for SearchQueryInputHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<(gpui::ShapedLine, Pixels)>;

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
        style.size.height = px(component_size::COMPACT_FIELD_HEIGHT).into();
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
        let shown = self.text.replace('\n', " ");
        let display: SharedString = if shown.is_empty() {
            self.placeholder.into()
        } else {
            shown.into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(type_scale::FONT_SANS);
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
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
                .shape_line(display, px(type_scale::legacy::T13_5), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let raw_caret_x = shaped.x_for_index(cursor_utf8);
        let max_visible_w = (bounds.size.width - px(space::S2U)).max(px(space::legacy::PX1));
        let scroll_x = if raw_caret_x > max_visible_w {
            raw_caret_x - max_visible_w
        } else {
            px(0.0)
        };
        let caret_x = bounds.left() + px(space::S0_5U) + raw_caret_x - scroll_x;
        if let Some(modal) = &self.modal {
            modal.update(cx, |m, _| {
                m.input_bounds = Some(bounds);
                m.caret_x = Some(caret_x);
            });
        }
        Some((shaped, scroll_x))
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
        if let Some(modal) = &self.modal {
            let focus_handle = modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, modal.clone()),
                cx,
            );
        }
        if let Some((line, scroll_x)) = prepaint.take() {
            let origin = gpui::point(
                bounds.left() + px(space::S0_5U) - scroll_x,
                bounds.top() + px(space::S1_5U),
            );
            if !self.text.is_empty() && !self.selected.is_empty() {
                let s_start = self.selected.start.min(line.len());
                let s_end = self.selected.end.min(line.len());
                if s_end > s_start {
                    let x0 = (origin.x + line.x_for_index(s_start)).max(bounds.left());
                    let x1 = (origin.x + line.x_for_index(s_end)).min(bounds.right());
                    if x1 > x0 {
                        window.paint_quad(gpui::fill(
                            Bounds::new(
                                gpui::point(x0, origin.y),
                                size(x1 - x0, px(space::legacy::PX19)),
                            ),
                            rgba(self.palette.text_selection_bg),
                        ));
                    }
                }
            }
            let _ = line.paint(origin, px(type_scale::legacy::LH_20), window, cx);
            if self.focused && self.blink_visible {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(line.len())
                };
                let cx_pos = (origin.x + line.x_for_index(cursor_utf8))
                    .clamp(bounds.left(), bounds.right() - px(space::S0_5U));
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        gpui::point(cx_pos, origin.y + px(border::HAIRLINE)),
                        size(px(border::THICK), px(space::S4U + space::S0_5U)),
                    ),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

fn render_filter_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let (fg, bg, border) = if active {
        let (action_bg, action_fg) = primary_action_style(palette, true);
        (action_fg, action_bg, rgba(palette.line2))
    } else {
        (rgb(palette.fg2), rgb(palette.s2), rgba(palette.line))
    };
    div()
        .id(id)
        .px(px(space::legacy::PX9))
        .py(px(space::legacy::PX3_5))
        .rounded(px(radius::PILL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .when(!active, |d| d.hover(|s| s.bg(rgb(palette.s3))))
        .child(label.into())
}

/// Snapshot input shared between live [`GlobalSearchModal`] rendering and layout probes.
pub struct GlobalSearchRenderSnapshot<'a> {
    pub registry: &'a ProviderRegistry,
    pub query: &'a str,
    pub executed_query: &'a str,
    pub projects: &'a [SearchProjectOption],
    pub providers: &'a [String],
    pub sessions: &'a HashMap<String, SearchSessionMeta>,
    pub project_filter: Option<&'a str>,
    pub provider_filter: Option<&'a str>,
    pub kind_filter: Option<&'a str>,
    pub status_filter: ConversationFilter,
    pub owner_only: bool,
    pub include_archived: bool,
    pub hits: &'a [ServerTranscriptSearchHit],
    pub selected_index: usize,
    pub loading: bool,
    pub loading_more: bool,
    pub next_cursor: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// Builds the [`GlobalSearchModal`] card shell and input container for measurement tests.
pub fn build_global_search_card_shell(
    palette: &'static ThemePalette,
    header_input_row: impl IntoElement,
    filter_bar: impl IntoElement,
    body_viewport: impl IntoElement,
    footer_bar: impl IntoElement,
) -> Div {
    div()
        .w_full()
        .max_w(px(crate::theme::thread_layout::READING_MAX_WIDTH_PX))
        .h_full()
        .max_h(px(MODAL_MAX_HEIGHT_PX))
        .min_h(px(dim::legacy::D260))
        .rounded(px(radius::XL))
        .bg(rgb(palette.bg))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_3())
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3_5U))
                .py(px(space::S2_5U))
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .gap(px(space::S2_5U))
                .child(icon_svg(
                    IconName::Search,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg3)),
                ))
                .child(header_input_row),
        )
        .child(filter_bar)
        .child(body_viewport)
        .child(footer_bar)
}

fn make_toggle_archived_click_handler(
    modal: Entity<GlobalSearchModal>,
) -> GlobalSearchClickHandler {
    Rc::new(move |_, app| {
        modal.update(app, |this, cx| {
            let next = !this.include_archived();
            this.set_include_archived(next, cx);
        });
    })
}

fn make_load_more_click_handler(
    modal: Entity<GlobalSearchModal>,
    cursor: String,
) -> GlobalSearchClickHandler {
    Rc::new(move |_, app| {
        let cursor_owned = cursor.clone();
        modal.update(app, |this, cx| {
            if !this.loading && !this.loading_more {
                this.trigger_search(Some(cursor_owned), true, cx);
            }
        });
    })
}

/// Renders the [`GlobalSearchModal`] card tree for both live modal rendering and CoreText/Taffy layout verification.
pub fn render_global_search_surface(
    snap: &GlobalSearchRenderSnapshot<'_>,
    scroll_handle: &ScrollHandle,
    interactive: Option<(Entity<GlobalSearchModal>, AnyElement)>,
    palette: &'static ThemePalette,
) -> Div {
    render_global_search_surface_with_lang(
        snap,
        scroll_handle,
        interactive,
        palette,
        NaraDisplayLang::Ko,
    )
}

pub fn render_global_search_surface_with_lang(
    snap: &GlobalSearchRenderSnapshot<'_>,
    scroll_handle: &ScrollHandle,
    interactive: Option<(Entity<GlobalSearchModal>, AnyElement)>,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Div {
    let modal_entity = interactive.as_ref().map(|(e, _)| e.clone());
    let input_el = match interactive {
        Some((_, el)) => el,
        None => div()
            .w_full()
            .h(px(component_size::COMPACT_FIELD_HEIGHT))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(type_scale::legacy::T13_5))
            .text_color(rgb(palette.fg))
            .child(if snap.query.is_empty() {
                lang.text(
                    "전체 대화·도구·명령·파일 검색…",
                    "Search chats, tools, commands, files…",
                )
                .to_string()
            } else {
                snap.query.to_string()
            })
            .into_any_element(),
    };

    let clear_btn = (!snap.query.is_empty()).then(|| {
        let mut btn = div()
            .id("global-search-clear-btn")
            .px(px(space::legacy::PX7))
            .py(px(space::legacy::PX3))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .hover(|s| s.bg(rgb(palette.s3)))
            .border_1()
            .border_color(rgba(palette.line))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg3))
            .cursor_pointer()
            .child(lang.text("지우기", "Clear"));
        if let Some(m) = modal_entity.clone() {
            btn = btn.on_click(move |_, _, app| {
                m.update(app, |this, cx| {
                    this.query_buffer.clear();
                    this.schedule_debounced_search(cx);
                    cx.notify();
                });
            });
        }
        btn
    });

    let mut close_btn = div()
        .id("global-search-close-btn")
        .size(px(space::legacy::PX26))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon_svg(
            IconName::Close,
            13.0,
            Hsla::from(rgb(palette.fg2)),
        ));
    if let Some(m) = modal_entity.clone() {
        close_btn = close_btn.on_click(move |_, _, app| {
            m.update(app, |this, _| {
                (this.callbacks.on_close)();
            });
        });
    }

    let header_input_row = render_fill_row()
        .child(div().flex_1().min_w_0().overflow_hidden().child(input_el))
        .when_some(clear_btn, |d, btn| d.child(btn))
        .child(close_btn);

    let mut filter_rows = div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3_5U))
        .py(px(space::S2U))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U));

    let mut proj_all_pill = render_filter_pill(
        "global-search-proj-all",
        lang.text("전체", "All"),
        snap.project_filter.is_none(),
        palette,
    );
    if let Some(m) = modal_entity.clone() {
        proj_all_pill = proj_all_pill.on_click(move |_, _, app| {
            m.update(app, |this, cx| {
                this.set_project_filter(None, cx);
            });
        });
    }
    let mut project_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::legacy::PX5))
        .child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(lang.text("프로젝트", "Project")),
        )
        .child(proj_all_pill);
    if let Some(modal) = modal_entity.clone() {
        let label = snap
            .projects
            .iter()
            .find(|project| Some(project.id.as_str()) == snap.project_filter)
            .map_or_else(
                || match lang {
                    NaraDisplayLang::Ko => format!("프로젝트 찾기 · {}개", snap.projects.len()),
                    NaraDisplayLang::En => format!("Find project · {}", snap.projects.len()),
                },
                |project| project.name.clone(),
            );
        project_row = project_row.child(
            render_filter_pill(
                "global-search-choose-project",
                label,
                snap.project_filter.is_some(),
                palette,
            )
            .min_w_0()
            .max_w_full()
            .truncate()
            .on_click(move |_, _, app| {
                modal.update(app, |this, cx| {
                    let entries = this
                        .projects
                        .iter()
                        .map(|project| DirectoryEntry {
                            id: project.id.clone(),
                            title: project.name.clone(),
                            detail: project.id.clone(),
                        })
                        .collect();
                    this.open_directory(
                        lang.text("검색할 프로젝트", "Project to search"),
                        entries,
                        None,
                        cx,
                    );
                });
            }),
        );
    }
    for (ix, proj) in snap
        .projects
        .iter()
        .enumerate()
        .filter(|_| snap.projects.len() <= 3)
    {
        let pid = proj.id.clone();
        let mut pill = render_filter_pill(
            ("global-search-proj", ix),
            proj.name.clone(),
            snap.project_filter == Some(pid.as_str()),
            palette,
        );
        if let Some(m) = modal_entity.clone() {
            pill = pill.on_click(move |_, _, app| {
                let pid = pid.clone();
                m.update(app, |this, cx| {
                    this.set_project_filter(Some(pid), cx);
                });
            });
        }
        project_row = project_row.child(pill);
    }

    let mut prov_all_pill = render_filter_pill(
        "global-search-prov-all",
        lang.text("전체", "All"),
        snap.provider_filter.is_none(),
        palette,
    );
    if let Some(m) = modal_entity.clone() {
        prov_all_pill = prov_all_pill.on_click(move |_, _, app| {
            m.update(app, |this, cx| {
                this.set_provider_filter(None, cx);
            });
        });
    }
    let mut provider_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::legacy::PX5))
        .child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(lang.text("프로바이더", "Provider")),
        )
        .child(prov_all_pill);
    for (ix, prov) in snap.providers.iter().enumerate() {
        let prov_owned = prov.clone();
        let mut pill = render_filter_pill(
            ("global-search-prov", ix),
            provider_display_name(snap.registry, prov),
            snap.provider_filter
                .is_some_and(|p| p.eq_ignore_ascii_case(&prov_owned)),
            palette,
        );
        if let Some(m) = modal_entity.clone() {
            pill = pill.on_click(move |_, _, app| {
                let prov_owned = prov_owned.clone();
                m.update(app, |this, cx| {
                    this.set_provider_filter(Some(prov_owned), cx);
                });
            });
        }
        provider_row = provider_row.child(pill);
    }

    let mut archived_pill = render_filter_pill(
        "global-search-include-archived",
        lang.text("보관됨 포함", "Include archived"),
        snap.include_archived,
        palette,
    );
    if let Some(m) = modal_entity.clone() {
        let toggle = make_toggle_archived_click_handler(m);
        archived_pill = archived_pill.on_click(move |_, window, app| {
            toggle(window, app);
        });
    }
    provider_row = provider_row.child(
        div()
            .ml(px(space::S1U))
            .pl(px(space::S2U))
            .border_l_1()
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .whitespace_nowrap()
                    .child(lang.text("범위", "Scope")),
            )
            .child(archived_pill),
    );

    let mut status_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::legacy::PX5))
        .child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(lang.text("상태", "Status")),
        );
    for (ix, status_option) in ConversationFilter::ALL.iter().copied().enumerate() {
        let mut pill = render_filter_pill(
            ("global-search-status", ix),
            status_option.label(lang),
            snap.status_filter == status_option,
            palette,
        );
        if let Some(m) = modal_entity.clone() {
            pill = pill.on_click(move |_, _, app| {
                m.update(app, |this, cx| {
                    this.set_status_filter(status_option, cx);
                });
            });
        }
        status_row = status_row.child(pill);
    }

    let mut owner_only_pill = render_filter_pill(
        "global-search-owner-only",
        lang.text("내 지시만", "My messages only"),
        snap.owner_only,
        palette,
    );
    if let Some(m) = modal_entity.clone() {
        let next_owner_only = !snap.owner_only;
        owner_only_pill = owner_only_pill.on_click(move |_, _, app| {
            m.update(app, |this, cx| {
                this.set_owner_only(next_owner_only, cx);
            });
        });
    }
    status_row = status_row.child(
        div()
            .ml(px(space::S1U))
            .pl(px(space::S2U))
            .border_l_1()
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(owner_only_pill),
    );

    filter_rows = filter_rows
        .child(project_row)
        .child(provider_row)
        .child(status_row);

    let location_counts = collect_location_counts_with_lang(
        snap.hits,
        snap.sessions,
        snap.provider_filter,
        snap.include_archived,
        snap.status_filter,
        snap.owner_only,
        lang,
    );
    if !location_counts.is_empty() {
        let total_loc: usize = location_counts.iter().map(|(_, c)| *c).sum();
        let mut kind_all = render_filter_pill(
            "global-search-kind-all",
            match lang {
                NaraDisplayLang::Ko => format!("전체 · {total_loc}"),
                NaraDisplayLang::En => format!("All · {total_loc}"),
            },
            snap.kind_filter.is_none(),
            palette,
        );
        if let Some(m) = modal_entity.clone() {
            kind_all = kind_all.on_click(move |_, _, app| {
                m.update(app, |this, cx| {
                    this.set_kind_filter(None, cx);
                });
            });
        }
        let mut kind_row = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::legacy::PX5))
            .child(kind_all);
        for (ix, (label, count)) in location_counts.iter().enumerate() {
            let target_label = (*label).to_string();
            let mut pill = render_filter_pill(
                ("global-search-kind", ix),
                format!("{label} · {count}"),
                snap.kind_filter == Some(*label),
                palette,
            );
            if let Some(m) = modal_entity.clone() {
                pill = pill.on_click(move |_, _, app| {
                    let target_label = target_label.clone();
                    m.update(app, |this, cx| {
                        this.set_kind_filter(Some(target_label), cx);
                    });
                });
            }
            kind_row = kind_row.child(pill);
        }
        filter_rows = filter_rows.child(kind_row);
    }

    let visible = filter_search_hits_with_options(
        snap.hits,
        snap.sessions,
        snap.provider_filter,
        snap.kind_filter,
        snap.include_archived,
        snap.status_filter,
        snap.owner_only,
        lang,
    );
    let clamped_selected = snap.selected_index.min(visible.len().saturating_sub(1));
    let mut results_col = div()
        .w_full()
        .min_w_0()
        .px(px(space::S3_5U))
        .py(px(space::S3U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    if let Some(err) = snap.error {
        results_col = results_col.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(palette.danger_bg())
                .border_1()
                .border_color(palette.danger_border())
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.failed))
                .child(match lang {
                    NaraDisplayLang::Ko => format!("검색 오류: {err}"),
                    NaraDisplayLang::En => format!("Search error: {err}"),
                }),
        );
    } else if !can_submit_search_query(snap.query) {
        let mut chips = div()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .flex_wrap()
            .gap(px(space::S1_5U));
        for label in [
            lang.text("메시지", "Message"),
            lang.text("답변", "Reply"),
            lang.text("명령", "Command"),
            lang.text("파일", "File"),
            lang.text("도구", "Tool"),
            lang.text("계획", "Plan"),
            lang.text("승인", "Approval"),
            lang.text("질문", "Question"),
        ] {
            chips = chips.child(neutral_chip(palette, label));
        }
        results_col = results_col.child(
            div()
                .w_full()
                .py(px(space::legacy::PX36))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::S3U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("전체 대화 기록 검색", "Search all conversations")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text(
                            "모든 프로젝트와 세션의 메시지, 명령, 파일 변경, 승인 기록을 찾습니다.",
                            "Find messages, commands, file edits, and approvals across all projects and sessions.",
                        )),
                )
                .child(chips),
        );
    } else if snap.loading && visible.is_empty() {
        results_col = results_col.child(
            div()
                .w_full()
                .py(px(space::legacy::PX36))
                .flex()
                .justify_center()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child(lang.text("검색 중…", "Searching…")),
        );
    } else if visible.is_empty() {
        results_col = results_col.child(
            div()
                .w_full()
                .py(px(space::legacy::PX36))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(lang.text(
                            "일치하는 대화 기록이 없습니다",
                            "No matching conversation records",
                        )),
                )
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text(
                            "검색어나 프로젝트·프로바이더 필터를 바꿔 다시 확인해 보세요.",
                            "Try changing the query or project/provider filters.",
                        )),
                ),
        );
    } else {
        let visible_len = visible.len();
        if let Some(m) = modal_entity.clone() {
            results_col = results_col.on_children_prepainted(move |children, _, app| {
                let bounds_slot = Rc::clone(&m.read(app).hit_row_bounds);
                *bounds_slot.borrow_mut() = children.into_iter().take(visible_len).collect();
            });
        }
        for (ix, hit) in visible.iter().enumerate() {
            let hit_owned = (*hit).clone();
            let mut card = render_hit_card(ix, hit, snap, ix == clamped_selected, palette, lang);
            if let Some(m) = modal_entity.clone() {
                card = card.on_click(move |_, _, app| {
                    let hit_owned = hit_owned.clone();
                    m.update(app, |this, _| {
                        this.jump_to_hit(&hit_owned);
                    });
                });
            }
            results_col = results_col.child(card);
        }
    }

    if snap.error.is_none()
        && can_submit_search_query(snap.query)
        && !(snap.loading && visible.is_empty())
        && let Some(cursor) = snap.next_cursor
    {
        let cursor_owned = cursor.to_string();
        let loading_more = snap.loading_more;
        let mut more_btn = div()
            .id("global-search-load-more")
            .px(px(space::S3_5U))
            .py(px(space::legacy::PX7))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .hover(|s| s.bg(rgb(palette.s3)))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg))
            .cursor_pointer()
            .child(if loading_more {
                lang.text("불러오는 중…", "Loading…")
            } else {
                lang.text("더 불러오기", "Load more")
            });
        if let Some(m) = modal_entity {
            let handler = make_load_more_click_handler(m, cursor_owned);
            more_btn = more_btn.on_click(move |_, window, app| {
                handler(window, app);
            });
        }
        results_col = results_col.child(
            div()
                .w_full()
                .pt(px(space::S1U))
                .flex()
                .justify_center()
                .child(more_btn),
        );
    }

    let viewport =
        render_block_scroll_viewport("global-search-results-scroll", scroll_handle, results_col);
    let footer = div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3_5U))
        .py(px(space::S2U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(space::S2U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(if visible.is_empty() {
                    lang.text("전역 검색", "Global search").to_string()
                } else {
                    match lang {
                        NaraDisplayLang::Ko => format!("결과 {}건", visible.len()),
                        NaraDisplayLang::En => format!("{} results", visible.len()),
                    }
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(kbd_chip(palette, lang.text("↑↓ 이동", "↑↓ Navigate")))
                .child(kbd_chip(palette, lang.text("Enter 열기", "Enter Open")))
                .child(kbd_chip(palette, lang.text("Esc 닫기", "Esc Close"))),
        );

    build_global_search_card_shell(palette, header_input_row, filter_rows, viewport, footer)
}

fn render_hit_card(
    ix: usize,
    hit: &ServerTranscriptSearchHit,
    snap: &GlobalSearchRenderSnapshot<'_>,
    selected: bool,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Stateful<Div> {
    let session = snap.sessions.get(&hit.session_id);
    let projects = snap.projects;
    let registry = snap.registry;
    let query = snap.executed_query;
    let session_title = session
        .map(|s| s.title.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| lang.text("대화 세션", "Conversation"));
    let project_name = session
        .and_then(|s| s.project_id.as_deref())
        .and_then(|pid| projects.iter().find(|p| p.id == pid))
        .map(|p| p.name.as_str());
    let role_label = session
        .map(|s| role_label(&s.role, lang))
        .unwrap_or_else(|| lang.text("에이전트", "Agent"));
    let provider_id = session.map(|s| s.provider.trim()).filter(|s| !s.is_empty());
    let kind_label = hit_kind_label(&hit.kind, hit.tool_kind.as_deref(), lang);
    let (snippet_text, highlights) = build_highlighted_snippet(hit, query, palette);
    let ts_label = format_hit_timestamp(&hit.created_at);

    let mut header = render_wrap_row_tight_clamped().child(
        div()
            .min_w(px(dim::legacy::D140))
            .max_w_full()
            .flex_1()
            .text_size(px(type_scale::UI))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child(truncate_utf8_preview(session_title, 48, "…")),
    );

    if let Some(pname) = project_name {
        header = header.child(
            div()
                .px(px(space::S1_5U))
                .py(px(space::legacy::PX1_5))
                .rounded(px(radius::XS))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(pname.to_string()),
        );
    }
    if let Some(prov_id) = provider_id {
        header = header.child(render_provider_label(registry, prov_id, palette));
    }
    header = header.child(
        div()
            .px(px(space::S1_5U))
            .py(px(space::legacy::PX1_5))
            .rounded(px(radius::PILL))
            .bg(rgb(palette.s2))
            .text_size(px(type_scale::XS3))
            .text_color(rgb(palette.fg3))
            .whitespace_nowrap()
            .child(role_label),
    );
    if session.is_some_and(|s| s.pinned) {
        header = header.child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S0_5U))
                .px(px(space::S1_5U))
                .py(px(space::legacy::PX1_5))
                .rounded(px(radius::PILL))
                .bg(rgba(palette.sel))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg))
                .whitespace_nowrap()
                .child(icon_svg(IconName::Pin, space::S3U, Hsla::from(rgb(palette.fg))))
                .child(lang.text("고정됨", "Pinned")),
        );
    }
    if session.is_some_and(|s| s.archived) {
        header = header.child(status_pill(
            palette,
            "•",
            lang.text("보관됨", "Archived"),
            StatusTone::Idle,
        ));
    }
    header = header.child(
        div()
            .ml_auto()
            .font_family(MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS3))
            .text_color(rgb(palette.fg4))
            .whitespace_nowrap()
            .child(ts_label),
    );

    let snippet_row = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_start()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_shrink_0()
                .px(px(space::S1_5U))
                .py(px(space::S0_5U))
                .rounded(px(radius::XS))
                .bg(palette.tint_bg(palette.running))
                .border_1()
                .border_color(palette.tint_border(palette.running))
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.running))
                .whitespace_nowrap()
                .child(kind_label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T11_5))
                .line_height(px(type_scale::legacy::LH_17))
                .text_color(rgb(palette.fg2))
                .child(StyledText::new(snippet_text).with_highlights(highlights)),
        );

    div()
        .id(("global-search-hit", ix))
        .w_full()
        .min_w_0()
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .rounded(px(radius::LG))
        .bg(if selected {
            rgb(palette.s2)
        } else {
            rgb(palette.s1)
        })
        .hover(|s| s.bg(rgb(palette.s2)))
        .border_1()
        .border_color(if selected {
            palette.active_border()
        } else {
            rgba(palette.line)
        })
        .cursor_pointer()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(header)
        .child(snippet_row)
}

impl Render for GlobalSearchModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let blink_visible = CursorBlink::sync(self, |v| &mut v.cursor_blink, is_focused, cx);
        let query_text = self.query_buffer.text().to_string();
        let selected = self.query_buffer.selected_range();
        let marked = self.query_buffer.marked_range();
        let providers = self.available_providers();

        let input_hook = SearchQueryInputHook {
            modal: Some(cx.entity().clone()),
            palette,
            placeholder: self.directory.as_ref().map_or(
                self.display_lang.text(
                    "전체 대화·도구·명령·파일 검색…",
                    "Search chats, tools, commands, files…",
                ),
                |d| d.title,
            ),
            text: query_text.clone(),
            selected,
            marked,
            focused: is_focused,
            blink_visible,
        };

        let snap = GlobalSearchRenderSnapshot {
            registry: &self.registry,
            query: &query_text,
            executed_query: &self.executed_query,
            projects: &self.projects,
            providers: &providers,
            sessions: &self.sessions,
            project_filter: self.project_filter.as_deref(),
            provider_filter: self.provider_filter.as_deref(),
            kind_filter: self.kind_filter.as_deref(),
            status_filter: self.status_filter,
            owner_only: self.owner_only,
            include_archived: self.include_archived,
            hits: &self.hits,
            selected_index: self.selected_index,
            loading: self.loading,
            loading_more: self.loading_more,
            next_cursor: self.next_cursor.as_deref(),
            error: self.error.as_deref(),
        };

        if let Some(probe) = &self.click_probe {
            let mut map = probe.borrow_mut();
            if self.directory.is_none() {
                map.insert(
                    "global-search-include-archived",
                    make_toggle_archived_click_handler(cx.entity().clone()),
                );
            } else {
                map.remove("global-search-include-archived");
            }
            if self.directory.is_none()
                && let Some(cursor) = self.next_cursor.clone()
            {
                map.insert(
                    "global-search-load-more",
                    make_load_more_click_handler(cx.entity().clone(), cursor),
                );
            } else {
                map.remove("global-search-load-more");
            }
            self.probe_restore_actions(&mut map, cx);
        }

        let card = if let Some(directory) = &self.directory {
            self.render_directory(directory, input_hook, palette, cx)
        } else if self.recall.open() {
            self.render_recall(palette, cx)
        } else {
            render_global_search_surface_with_lang(
                &snap,
                &self.scroll_handle,
                Some((cx.entity().clone(), input_hook.into_any_element())),
                palette,
                self.display_lang,
            )
            .when_some(self.recall_actions(palette, cx), |d, actions| {
                d.child(actions)
            })
        };
        card.id("global-search-modal")
            .key_context("GlobalSearchModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::handle_paste))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.focus_handle.focus(window);
                    CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                    cx.notify();
                }),
            )
    }
}

fn pm_session_entries(
    sessions: &HashMap<String, SearchSessionMeta>,
    project_id: &str,
) -> Vec<DirectoryEntry> {
    let mut entries: Vec<_> = sessions
        .values()
        .filter(|s| !s.archived && s.role == "pm" && s.project_id.as_deref() == Some(project_id))
        .map(|s| DirectoryEntry {
            id: s.id.clone(),
            title: s.title.clone(),
            detail: format!(
                "{} · {}",
                s.provider,
                crate::task_pane::session_status_label(&s.status)
            ),
        })
        .collect();
    entries.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
    entries
}

#[cfg(test)]
mod tests {
    use desk_protocol::SnippetPart;

    use super::*;

    #[test]
    fn picker_keeps_the_distinguishing_suffix_even_before_search() {
        let prefix = "신규 결제 프로젝트의 새 작업 환경을 모두 포함하는 개발 환경 이름";
        let first = directory_label(&format!("{prefix} 테스트용"));
        let last = directory_label(&format!("{prefix} 운영용"));
        assert!(first.ends_with("테스트용"));
        assert!(last.ends_with("운영용"));
        assert_eq!(directory_label("한글"), "한글");
    }

    #[test]
    fn directory_matches_the_last_project_by_korean_suffix_and_distinguishes_duplicate_names() {
        let mut entries: Vec<_> = (1..=100)
            .map(|i| DirectoryEntry {
                id: format!("p-{i}"),
                title: format!("공통 프로젝트 {i}"),
                detail: format!("workspace/{i}"),
            })
            .collect();
        entries[99].title = format!("{} 결제 승인", "아주 긴 프로젝트 이름 ".repeat(20));
        entries[2].title = entries[99].title.clone();
        assert_eq!(matching_entries(&entries, "결제 승인 "), [2, 99]);
        assert_eq!(matching_entries(&entries, "WORKSPACE/100"), [99]);
        assert_eq!(matching_entries(&entries, "  ").last(), Some(&99));
        assert!(matching_entries(&entries, "없는 프로젝트").is_empty());
        entries.remove(99);
        assert_eq!(matching_entries(&entries, "승인"), [2]);
    }

    fn sample_hits() -> Vec<ServerTranscriptSearchHit> {
        vec![
            ServerTranscriptSearchHit {
                session_id: "s-1".to_string(),
                thread_id: "t-1".to_string(),
                item_id: "i-1".to_string(),
                anchor_item_id: "a-1".to_string(),
                kind: "tool_call".to_string(),
                tool_kind: Some("command".to_string()),
                snippet: "cargo test --workspace 실행 완료".to_string(),
                snippet_parts: vec![
                    SnippetPart {
                        text: "cargo ".to_string(),
                        is_match: false,
                    },
                    SnippetPart {
                        text: "test".to_string(),
                        is_match: true,
                    },
                    SnippetPart {
                        text: " --workspace 실행 완료".to_string(),
                        is_match: false,
                    },
                ],
                created_at: "2026-11-30T08:15:00Z".to_string(),
            },
            ServerTranscriptSearchHit {
                session_id: "s-2".to_string(),
                thread_id: "t-2".to_string(),
                item_id: "i-2".to_string(),
                anchor_item_id: "a-2".to_string(),
                kind: "assistant_message".to_string(),
                tool_kind: None,
                snippet: "예산 초과 알림을 확인했습니다.".to_string(),
                snippet_parts: Vec::new(),
                created_at: "2026-11-29T19:00:00Z".to_string(),
            },
        ]
    }

    fn sample_sessions() -> HashMap<String, SearchSessionMeta> {
        let mut map = HashMap::new();
        map.insert(
            "s-1".to_string(),
            SearchSessionMeta {
                id: "s-1".to_string(),
                title: "워크스페이스 테스트 검증".to_string(),
                project_id: Some("p-1".to_string()),
                provider: "claude".to_string(),
                role: "agent".to_string(),
                status: "idle".to_string(),
                archived: false,
                pinned: false,
                unread: false,
            },
        );
        map.insert(
            "s-2".to_string(),
            SearchSessionMeta {
                id: "s-2".to_string(),
                title: "비용 예산 검토".to_string(),
                project_id: Some("p-2".to_string()),
                provider: "codex".to_string(),
                role: "pm".to_string(),
                status: "completed".to_string(),
                archived: true,
                pinned: false,
                unread: false,
            },
        );
        map
    }

    #[test]
    fn the_project_manager_list_names_a_status_in_korean() {
        let mut sessions = sample_sessions();
        for (status, word) in [("failed", "오류"), ("a-new-status", "대기")] {
            for session in sessions.values_mut() {
                session.archived = false;
                session.status = status.to_string();
            }
            let entries = pm_session_entries(&sessions, "p-2");
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].detail, format!("codex · {word}"));
        }
    }

    #[test]
    fn filters_hits_by_provider_and_location_kind_accurately() {
        let hits = sample_hits();
        let sessions = sample_sessions();

        let all = filter_search_hits(&hits, &sessions, None, None);
        assert_eq!(all.len(), 2);

        let claude_only = filter_search_hits(&hits, &sessions, Some("claude"), None);
        assert_eq!(claude_only.len(), 1);
        assert_eq!(claude_only[0].session_id, "s-1");

        let reply_only = filter_search_hits(&hits, &sessions, None, Some("답변"));
        assert_eq!(reply_only.len(), 1);
        assert_eq!(reply_only[0].session_id, "s-2");

        let counts = collect_location_counts(&hits, &sessions, None);
        assert_eq!(counts, vec![("답변", 1), ("명령", 1)]);
    }

    #[test]
    fn highlighted_snippet_preserves_utf8_boundaries_and_match_ranges() {
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let hits = sample_hits();
        let (text, ranges) = build_highlighted_snippet(&hits[0], "test", palette);
        assert_eq!(text, "cargo test --workspace 실행 완료");
        assert_eq!(ranges.len(), 1);
        assert_eq!(&text[ranges[0].0.clone()], "test");

        let (text2, ranges2) = build_highlighted_snippet(&hits[1], "예산", palette);
        assert_eq!(ranges2.len(), 1);
        assert_eq!(&text2[ranges2[0].0.clone()], "예산");
    }

    #[test]
    fn request_generation_and_query_bounds_behave_deterministically() {
        assert!(!can_submit_search_query("   "));
        assert!(can_submit_search_query("a"));
        assert!(!can_submit_search_query(&"x".repeat(201)));
        assert!(!should_apply_search_response(0, 0));
        assert!(!should_apply_search_response(4, 3));
        assert!(should_apply_search_response(4, 4));
    }

    #[test]
    fn r3_counterexample_req2_ok_blocks_delayed_req1_401_while_req3_is_loading() {
        let mut state = SearchGenState::new();
        let req1 = state.begin_query();
        let req2 = state.begin_query();
        let req3 = state.begin_query();
        assert_eq!((req1, req2, req3), (1, 2, 3));
        assert_eq!(state.active_query_gen(), Some(3));

        assert_eq!(
            state.on_response(req2, Ok(())),
            SearchResponseDecision::RecordAuthOkOnly {
                recovered_from_revoked: false
            }
        );
        assert_eq!(state.highest_auth_ok_gen(), 2);
        assert_eq!(state.active_query_gen(), Some(3));
        assert_eq!(state.auth_state(), SearchAuthState::Valid);

        assert_eq!(
            state.on_response(req1, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::Ignore
        );
        assert_eq!(state.active_query_gen(), Some(3));
        assert_eq!(state.auth_state(), SearchAuthState::Valid);

        assert_eq!(
            state.on_response(req3, Ok(())),
            SearchResponseDecision::AdoptQueryOk
        );
        assert_eq!(state.active_query_gen(), None);
        assert_eq!(state.highest_auth_ok_gen(), 3);
        assert_eq!(state.auth_state(), SearchAuthState::Valid);
    }

    #[test]
    fn active_401_and_newer_401_after_earlier_ok_still_revoke_auth() {
        let mut state = SearchGenState::new();
        let req1 = state.begin_query();
        let req2 = state.begin_query();
        let req3 = state.begin_query();

        assert_eq!(
            state.on_response(req2, Ok(())),
            SearchResponseDecision::RecordAuthOkOnly {
                recovered_from_revoked: false
            }
        );
        assert_eq!(
            state.on_response(req3, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::AdoptQueryError(SearchErrorKind::AuthRevoked)
        );
        assert_eq!(state.active_query_gen(), None);
        assert_eq!(state.auth_state(), SearchAuthState::Revoked { at_gen: 3 });

        assert_eq!(
            state.on_response(req1, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::Ignore
        );
    }

    #[test]
    fn active_ok_blocks_delayed_401_and_reset_connection_isolates_auth_epochs() {
        let mut state = SearchGenState::new();
        let req1 = state.begin_query();
        let req2 = state.begin_query();
        assert_eq!(
            state.on_response(req2, Ok(())),
            SearchResponseDecision::AdoptQueryOk
        );
        assert_eq!(
            state.on_response(req1, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::Ignore
        );
        assert_eq!(state.auth_state(), SearchAuthState::Valid);

        let req3 = state.begin_query();
        state.cancel_active_query();
        state.cancel_active_query();
        assert_eq!(
            state.on_response(req3, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::ApplyAuthRevokedOnly
        );
        assert_eq!(state.auth_state(), SearchAuthState::Revoked { at_gen: 3 });

        let prev_epoch = state.auth_epoch();
        state.reset_connection();
        assert_eq!(state.auth_epoch(), prev_epoch + 1);
        assert_eq!(state.auth_state(), SearchAuthState::Valid);
        assert_eq!(state.highest_auth_ok_gen(), 0);

        let req4 = state.begin_query();
        assert_eq!(
            state.on_response(req3, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::Ignore
        );
        assert_eq!(
            state.on_response(req2, Ok(())),
            SearchResponseDecision::Ignore
        );
        assert_eq!(state.highest_auth_ok_gen(), 0);
        assert_eq!(
            state.on_response(req4, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::AdoptQueryError(SearchErrorKind::AuthRevoked)
        );
        assert_eq!(state.auth_state(), SearchAuthState::Revoked { at_gen: 4 });
    }

    #[test]
    fn out_of_order_older_401_adopts_active_newer_ok_and_blocks_offline_overwrite() {
        let mut state = SearchGenState::new();
        let req1 = state.begin_query();
        let req2 = state.begin_query_with_cursor(Some("cursor-50".to_string()));

        assert_eq!(
            state.on_response(req1, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::ApplyAuthRevokedOnly
        );
        assert_eq!(state.auth_state(), SearchAuthState::Revoked { at_gen: 1 });
        assert_eq!(state.active_query_gen(), Some(2));
        assert_eq!(state.active_cursor(), Some("cursor-50"));

        assert_eq!(
            state.on_response(req2, Ok(())),
            SearchResponseDecision::AdoptQueryOk
        );
        assert_eq!(state.auth_state(), SearchAuthState::Valid);
        assert_eq!(state.highest_auth_ok_gen(), 2);
        assert_eq!(state.active_query_gen(), None);
        assert_eq!(state.active_cursor(), None);

        let req3 = state.begin_query();
        let req4 = state.begin_query();
        assert_eq!(
            state.on_response(req3, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::ApplyAuthRevokedOnly
        );
        assert_eq!(state.auth_state(), SearchAuthState::Revoked { at_gen: 3 });
        assert_eq!(
            state.on_response(req4, Err(SearchErrorKind::Offline)),
            SearchResponseDecision::Ignore
        );
        assert_eq!(state.auth_state(), SearchAuthState::Revoked { at_gen: 3 });
        assert_eq!(state.active_query_gen(), None);

        let mut cancelled = SearchGenState::new();
        let c1 = cancelled.begin_query();
        let c2 = cancelled.begin_query();
        cancelled.cancel_active_query();
        assert_eq!(
            cancelled.on_response(c1, Err(SearchErrorKind::AuthRevoked)),
            SearchResponseDecision::ApplyAuthRevokedOnly
        );
        assert_eq!(
            cancelled.on_response(c2, Ok(())),
            SearchResponseDecision::RecordAuthOkOnly {
                recovered_from_revoked: true
            }
        );
        assert_eq!(cancelled.auth_state(), SearchAuthState::Valid);
        assert_eq!(cancelled.highest_auth_ok_gen(), 2);
    }

    #[test]
    fn pagination_terminates_by_current_item_ids_and_cursor() {
        assert_eq!(
            resolve_pagination_next_cursor(None, Some("50"), 50, false),
            Some("50".to_string())
        );
        assert_eq!(
            resolve_pagination_next_cursor(Some("50"), Some("100"), 5, true),
            Some("100".to_string())
        );
        assert_eq!(
            resolve_pagination_next_cursor(Some("50"), Some("50"), 5, true),
            None
        );
        assert_eq!(
            resolve_pagination_next_cursor(Some("50"), Some("100"), 0, true),
            None
        );
        assert_eq!(
            resolve_pagination_next_cursor(Some("50"), None, 5, true),
            None
        );
        assert_eq!(
            resolve_pagination_next_cursor(Some("50"), Some("   "), 5, true),
            None
        );
    }

    #[test]
    fn classifies_desk_error_strings_into_auth_offline_and_other() {
        assert_eq!(
            classify_search_error_message("http error 401: unauthorized").0,
            SearchErrorKind::AuthRevoked
        );
        assert_eq!(
            classify_search_error_message("http error 403: forbidden").0,
            SearchErrorKind::AuthRevoked
        );
        assert_eq!(
            classify_search_error_message("remote attach session revoked").0,
            SearchErrorKind::AuthRevoked
        );
        assert_eq!(
            classify_search_error_message("transport error: connection refused").0,
            SearchErrorKind::Offline
        );
        assert_eq!(
            classify_search_error_message("Nara 서버에 연결되지 않았습니다.").0,
            SearchErrorKind::Offline
        );
        assert_eq!(
            classify_search_error_message("http error 500: internal").0,
            SearchErrorKind::Other
        );
    }

    #[test]
    fn load_more_button_renders_only_when_next_cursor_present() {
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let empty_registry = ProviderRegistry::default();
        let hits = sample_hits();
        let sessions = sample_sessions();
        let projects = vec![SearchProjectOption {
            id: "p-1".to_string(),
            name: "Alpha".to_string(),
        }];
        for cursor in [Some("50"), None] {
            let snap = GlobalSearchRenderSnapshot {
                registry: &empty_registry,
                query: "test",
                executed_query: "test",
                projects: &projects,
                providers: &["claude".to_string()],
                sessions: &sessions,
                project_filter: None,
                provider_filter: None,
                kind_filter: None,
                status_filter: ConversationFilter::All,
                owner_only: false,
                include_archived: false,
                hits: &hits,
                selected_index: 0,
                loading: false,
                loading_more: false,
                next_cursor: cursor,
                error: None,
            };
            let scroll = ScrollHandle::new();
            let _card = render_global_search_surface(&snap, &scroll, None, palette);
        }
    }

    #[test]
    fn archived_filter_excludes_archived_hits_by_default_and_includes_when_enabled() {
        let hits = sample_hits();
        let sessions = sample_sessions();
        let active_only = filter_search_hits_with_archived(&hits, &sessions, None, None, false);
        assert_eq!(active_only.len(), 1);
        assert_eq!(active_only[0].session_id, "s-1");
        let active_counts = collect_location_counts_with_archived(&hits, &sessions, None, false);
        assert_eq!(active_counts, vec![("명령", 1)]);

        let with_archived = filter_search_hits_with_archived(&hits, &sessions, None, None, true);
        assert_eq!(with_archived.len(), 2);
        let all_counts = collect_location_counts_with_archived(&hits, &sessions, None, true);
        assert_eq!(all_counts, vec![("답변", 1), ("명령", 1)]);
    }

    #[test]
    fn status_filter_matches_running_waiting_and_unread_sessions() {
        let mut sessions = sample_sessions();
        sessions.get_mut("s-1").unwrap().status = "running".to_string();
        sessions.get_mut("s-1").unwrap().unread = false;
        sessions.get_mut("s-2").unwrap().status = "waiting".to_string();
        sessions.get_mut("s-2").unwrap().unread = true;
        sessions.get_mut("s-2").unwrap().archived = false;
        sessions.get_mut("s-2").unwrap().pinned = true;
        let hits = sample_hits();

        let running = filter_search_hits_with_lang(
            &hits,
            &sessions,
            None,
            None,
            false,
            ConversationFilter::Running,
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            running
                .iter()
                .map(|h| h.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["s-1"]
        );

        let waiting = filter_search_hits_with_lang(
            &hits,
            &sessions,
            None,
            None,
            false,
            ConversationFilter::Waiting,
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            waiting
                .iter()
                .map(|h| h.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["s-2"]
        );

        let unread = filter_search_hits_with_lang(
            &hits,
            &sessions,
            None,
            None,
            false,
            ConversationFilter::Unread,
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            unread
                .iter()
                .map(|h| h.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["s-2"]
        );
    }

    #[test]
    fn include_archived_keeps_hits_missing_from_snapshot_cache_and_owner_only_filters_user_messages() {
        let mut hits = sample_hits();
        hits.push(ServerTranscriptSearchHit {
            session_id: "s-old-archived".to_string(),
            thread_id: "t-old".to_string(),
            item_id: "i-old".to_string(),
            anchor_item_id: "i-old".to_string(),
            kind: "user_message".to_string(),
            tool_kind: None,
            snippet: "old archived owner instruction".to_string(),
            snippet_parts: Vec::new(),
            created_at: "2026-10-01T00:00:00Z".to_string(),
        });
        let sessions = sample_sessions();
        let kept = filter_search_hits_with_options(
            &hits,
            &sessions,
            None,
            None,
            true,
            ConversationFilter::Unread,
            false,
            NaraDisplayLang::Ko,
        );
        assert!(kept.iter().any(|h| h.session_id == "s-old-archived"));

        let owner_only = filter_search_hits_with_options(
            &hits,
            &sessions,
            None,
            None,
            true,
            ConversationFilter::All,
            true,
            NaraDisplayLang::Ko,
        );
        assert_eq!(owner_only.len(), 1);
        assert_eq!(owner_only[0].session_id, "s-old-archived");
    }
}
