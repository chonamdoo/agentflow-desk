pub(crate) mod code_analysis;
pub(crate) mod diff_review;
pub(crate) mod restore;

use crate::theme::{code_view, component_size, dim};
use crate::ui_components::{
    render_block_scroll_viewport, render_fill_column_clip, render_mono_caption,
    render_sunk_toggle_group,
};
use desk_ui_kit::lang_format;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use desk_protocol::types::{
    SessionFileContentResponse, SessionFileEntry, SessionFileListResponse, SessionGitStatusFile,
    SessionGitStatusResponse,
};
use desk_protocol::{
    DiffChange, DiffLineKind as ProtoLineKind, DiffResult, DiffTurn, VirtualDiffRow, flatten_diff,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Point, Rgba, ScrollHandle, ScrollStrategy, SharedString, Styled,
    TextRun, UTF16Selection, UnderlineStyle, UniformListScrollHandle, Window, actions, div,
    prelude::*, px, rgb, rgba, size, uniform_list,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::features::qa::browser_backend::BrowserUpdate;
use crate::features::qa::browser_panel::{BrowserRequestHandler, QaBrowserPanel};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, ThemeMode, ThemePalette, border, danger_pill_colors, diff_layout,
    panel_border, primary_action_style, radius, space, type_scale,
};
use crate::thread_pane::{MessageBlock, parse_message_blocks, render_inline_markdown};
use crate::ui_components::nara::{
    NaraDisplayLang, NaraOutputTile, PartState, nara_dock_with_header, nara_out_with_slots,
    nara_view_with_slots,
};
use crate::workbench_git_pane::{WorkbenchGitCallbacks, WorkbenchGitPane};

actions!(desk_diff, [DiffFilterPaste]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Files,
    Changes,
    Browser,
    Workbench,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorBody {
    Workspace,
    Empty,
    Browser,
    Workbench,
}

impl InspectorTab {
    fn body(self, no_workspace: bool) -> InspectorBody {
        match self {
            Self::Browser => InspectorBody::Browser,
            Self::Workbench => InspectorBody::Workbench,
            _ if no_workspace => InspectorBody::Empty,
            _ => InspectorBody::Workspace,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffScopeChoice {
    Session,
    Uncommitted,
    Turn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffViewMode {
    #[default]
    Unified,
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitCellKind {
    Empty,
    Context,
    Deletion,
    Addition,
    NoNewlineMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitSideCell {
    pub line_number: Option<u64>,
    pub content: String,
    pub kind: SplitCellKind,
    pub file_index: usize,
    pub unified_row_index: Option<usize>,
}

impl SplitSideCell {
    fn empty() -> Self {
        Self {
            line_number: None,
            content: String::new(),
            kind: SplitCellKind::Empty,
            file_index: 0,
            unified_row_index: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitDiffRow {
    FileHeader {
        file_index: usize,
        path: String,
        previous_path: Option<String>,
        change: DiffChange,
        additions: u64,
        deletions: u64,
        binary: bool,
    },
    BinaryNotice {
        file_index: usize,
        path: String,
    },
    HunkHeader {
        file_index: usize,
        hunk_index: usize,
        header: String,
    },
    Pair {
        left: SplitSideCell,
        right: SplitSideCell,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitStatusStripSummary {
    pub has_branch: bool,
    pub ahead: u64,
    pub behind: u64,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub diff_file_count: usize,
    pub total_additions: u64,
    pub total_deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOpenTarget {
    Project(String),
    Session(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFileEntry {
    pub path: String,
    pub previous_path: Option<String>,
    pub session_path: Option<String>,
    pub project_path: Option<String>,
    pub change: DiffChange,
    pub additions: u64,
    pub deletions: u64,
    pub binary: bool,
    pub first_row_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFileSummary {
    pub path: String,
    pub session_path: Option<String>,
    pub project_path: Option<String>,
    pub change: DiffChange,
    pub additions: u64,
    pub deletions: u64,
    pub stats_measured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
    pub dirty: bool,
    pub change: Option<DiffChange>,
    pub size_bytes: Option<u64>,
    pub openable: bool,
}

struct TreeCache {
    rev: u64,
    query: String,
    only_changed: bool,
    expanded: HashSet<String>,
    rows: Arc<Vec<TreeRow>>,
}

impl TreeCache {
    fn matches(
        &self,
        rev: u64,
        query: &str,
        only_changed: bool,
        expanded: &HashSet<String>,
    ) -> bool {
        self.rev == rev
            && self.only_changed == only_changed
            && self.query == query
            && self.expanded == *expanded
    }
}

fn cached_tree_rows_with(
    cache: &mut Option<TreeCache>,
    rev: u64,
    entries: &[SessionFileEntry],
    changed: &[ChangedFileSummary],
    expanded_dirs: &HashSet<String>,
    query: &str,
    only_changed: bool,
) -> Arc<Vec<TreeRow>> {
    if let Some(hit) = cache.as_ref()
        && hit.matches(rev, query, only_changed, expanded_dirs)
    {
        return Arc::clone(&hit.rows);
    }
    let rows = Arc::new(build_tree_rows(
        entries,
        changed,
        expanded_dirs,
        query,
        only_changed,
    ));
    *cache = Some(TreeCache {
        rev,
        query: query.to_string(),
        only_changed,
        expanded: expanded_dirs.clone(),
        rows: Arc::clone(&rows),
    });
    rows
}

struct ViewerLinesCache {
    rev: u64,
    lines: Arc<Vec<SharedString>>,
}

fn cached_viewer_lines_with(
    cache: &mut Option<ViewerLinesCache>,
    rev: u64,
    content: &str,
) -> Arc<Vec<SharedString>> {
    if let Some(hit) = cache.as_ref()
        && hit.rev == rev
    {
        return Arc::clone(&hit.lines);
    }
    let lines = Arc::new(
        content
            .lines()
            .map(|line| SharedString::from(line.to_string()))
            .collect(),
    );
    *cache = Some(ViewerLinesCache {
        rev,
        lines: Arc::clone(&lines),
    });
    lines
}

pub type DiffReloadHandler = Arc<dyn Fn(DiffScopeChoice, Option<String>) + Send + Sync>;
pub type DiffRefreshAllHandler = Arc<dyn Fn(DiffScopeChoice, Option<String>) + Send + Sync>;
pub type DiffReadFileHandler = Arc<dyn Fn(String, String) + Send + Sync>;
pub type DiffSendReviewHandler = Arc<dyn Fn(String, u64, String, String) + Send + Sync>;
pub type DiffRestoreFilesHandler =
    Arc<dyn Fn(String, u64, desk_protocol::RestoreFilesRequest) + Send + Sync>;

pub struct DiffPaneCallbacks {
    pub on_reload: DiffReloadHandler,
    pub on_refresh_all: DiffRefreshAllHandler,
    pub on_read_file: DiffReadFileHandler,
    pub on_browser_request: BrowserRequestHandler,
}

pub struct DiffPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub display_lang: NaraDisplayLang,
    pub session_id: Option<String>,
    pub displayed_session_id: Option<String>,
    pub active_tab: InspectorTab,
    pub repo_label: Option<String>,
    pub session_branch: Option<String>,
    pub worktree_path: Option<String>,
    pub scope: DiffScopeChoice,
    pub diff_view_mode: DiffViewMode,
    pub file_picker_open: bool,
    pub selected_turn_id: Option<String>,
    pub loaded_scope: Option<DiffScopeChoice>,
    pub loaded_turn_id: Option<String>,
    file_patch_identities: Vec<diff_review::FilePatchIdentity>,
    pub turns: Vec<DiffTurn>,
    pub files: Vec<DiffFileEntry>,
    pub rows: Vec<VirtualDiffRow>,
    split_rows: Vec<SplitDiffRow>,
    split_first_row_by_file: Vec<usize>,
    pub line_count: usize,
    pub loading: bool,
    pub error_message: Option<String>,
    pub selected_file_index: usize,
    pub file_list: Option<SessionFileListResponse>,
    pub files_loading: bool,
    pub files_error: Option<String>,
    pub git_status: Option<SessionGitStatusResponse>,
    pub git_status_error: Option<String>,
    pub selected_file_path: Option<String>,
    selected_file_origin: Option<FileOpenTarget>,
    pub loaded_file: Option<SessionFileContentResponse>,
    pub file_loading: bool,
    pub file_error: Option<String>,
    pub file_viewer_state: crate::ui_components::file_viewer::FileViewerState,
    pub file_viewer_scroll: ScrollHandle,
    file_viewer_find_input: Entity<crate::ui_components::file_viewer::FileViewerFindInput>,
    last_viewer_find_scroll: Option<(u64, String, usize)>,
    tracked_viewer_image: Option<Arc<gpui::RenderImage>>,
    retired_viewer_images: Vec<Arc<gpui::RenderImage>>,
    pub md_preview: bool,
    pub only_changed: bool,
    pub follow_changes: bool,
    pub expanded_dirs: HashSet<String>,
    tree_cache: Option<TreeCache>,
    tree_rev: u64,
    viewer_lines_cache: Option<ViewerLinesCache>,
    viewer_lines_rev: u64,
    seen_root_dirs: HashSet<String>,
    known_changed_paths: HashSet<String>,
    highlighted_changed_paths: HashSet<String>,
    highlighted_tree_paths: HashSet<String>,
    changed_baseline_initialized: bool,
    capabilities: Option<desk_protocol::Capabilities>,
    analysis: code_analysis::Analysis,
    filter_composer: ComposerBuffer,
    changes_filter_composer: ComposerBuffer,
    review_composer: ComposerBuffer,
    filter_focused: bool,
    draft_focused: bool,
    review_input_focused: bool,
    cursor_blink: CursorBlink,
    filter_bounds: Option<Bounds<Pixels>>,
    filter_caret_x: Option<Pixels>,
    pub(crate) review: diff_review::DiffReviewState,
    pub(crate) restore: restore::RestoreUiState,
    session_connected: bool,
    session_archived: bool,
    session_read_only: bool,
    session_turn_running: bool,
    connection_generation: u64,
    on_send_review: Option<DiffSendReviewHandler>,
    on_restore_files: Option<DiffRestoreFilesHandler>,
    on_file_viewer_action: Option<Arc<dyn Fn(crate::backend::BackendMsg) + Send + Sync>>,
    files_scroll: UniformListScrollHandle,
    lines_scroll: UniformListScrollHandle,
    tree_scroll: UniformListScrollHandle,
    viewer_lines_scroll: UniformListScrollHandle,
    viewer_md_scroll: ScrollHandle,
    summary_scroll: ScrollHandle,
    callbacks: DiffPaneCallbacks,
    current_scope_slot: Arc<Mutex<(DiffScopeChoice, Option<String>)>>,
    pub browser: Entity<QaBrowserPanel>,
    pub workbench_git: Entity<WorkbenchGitPane>,
    workbench_git_dirty: bool,
    live_enabled: bool,
    live_runtime: Option<Arc<tokio::runtime::Runtime>>,
    live_stop: Option<tokio::sync::oneshot::Sender<()>>,
    live_serial: u64,
    live_status: String,
    workbench_client: Option<desk_protocol::DeskClient>,
    inspector_visible: bool,
    browser_project: Option<String>,
    af_run_id: Option<String>,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
    #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
    last_applied_diff_scope: Option<desk_protocol::DiffScope>,
    #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
    diff_apply_count: u64,
}

fn inspector_file_view_state(
    file_viewer_load_state: &crate::ui_components::file_viewer::FileViewerLoadState,
    file_loading: bool,
    has_loaded_file: bool,
    has_file_error: bool,
) -> PartState {
    match file_viewer_load_state {
        crate::ui_components::file_viewer::FileViewerLoadState::Idle => {
            if has_file_error {
                PartState::Failed
            } else if file_loading && !has_loaded_file {
                PartState::Loading
            } else if !has_loaded_file {
                PartState::Empty
            } else {
                PartState::Idle
            }
        }
        crate::ui_components::file_viewer::FileViewerLoadState::Failed(_) => PartState::Failed,
        _ => PartState::Idle,
    }
}

fn should_clear_project_file_on_project_change(origin: Option<&FileOpenTarget>) -> bool {
    matches!(origin, Some(FileOpenTarget::Project(_)))
}

fn take_replaced_viewer_image(
    tracked: &mut Option<Arc<gpui::RenderImage>>,
    current: Option<&Arc<gpui::RenderImage>>,
) -> Option<Arc<gpui::RenderImage>> {
    let changed = match (tracked.as_ref(), current) {
        (Some(prev), Some(next)) => !Arc::ptr_eq(prev, next),
        (Some(_), None) | (None, Some(_)) => true,
        (None, None) => false,
    };
    if !changed {
        return None;
    }
    let retired = tracked.take();
    if let Some(next) = current {
        *tracked = Some(Arc::clone(next));
    }
    retired
}

fn build_git_mutated_callback(
    scope_slot: Arc<Mutex<(DiffScopeChoice, Option<String>)>>,
    on_refresh_all: DiffRefreshAllHandler,
) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        let (scope, turn_id) = scope_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        on_refresh_all(scope, turn_id);
    })
}

fn sync_scope_slot(
    scope_slot: &Arc<Mutex<(DiffScopeChoice, Option<String>)>>,
    scope: DiffScopeChoice,
    turn_id: Option<String>,
) {
    let mut slot = scope_slot
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = (scope, turn_id);
}

impl DiffPane {
    pub fn set_display_lang(&mut self, lang: NaraDisplayLang, cx: &mut Context<Self>) {
        self.display_lang = lang;
        self.browser
            .update(cx, |panel, cx| panel.set_display_lang(lang, cx));
        self.workbench_git.update(cx, |pane, cx| {
            pane.display_lang = lang;
            cx.notify();
        });
        cx.notify();
    }

    pub fn new(
        cx: &mut Context<Self>,
        initial_scope: DiffScopeChoice,
        runtime: Arc<tokio::runtime::Runtime>,
        callbacks: DiffPaneCallbacks,
    ) -> Self {
        let browser = cx.new(|cx| QaBrowserPanel::new(callbacks.on_browser_request.clone(), cx));
        let current_scope_slot = Arc::new(Mutex::new((initial_scope, None)));
        let on_git_mutated = build_git_mutated_callback(
            Arc::clone(&current_scope_slot),
            callbacks.on_refresh_all.clone(),
        );
        let workbench_git = cx.new(|cx| {
            WorkbenchGitPane::new(
                cx,
                runtime,
                WorkbenchGitCallbacks {
                    on_git_mutated: Some(on_git_mutated),
                },
            )
        });
        let file_viewer_find_input = cx.new(|cx| {
            crate::ui_components::file_viewer::FileViewerFindInput::new(
                ThemePalette::for_mode(ThemeMode::Dark),
                cx,
            )
        });
        let pane = Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            display_lang: NaraDisplayLang::Ko,
            session_id: None,
            displayed_session_id: None,
            active_tab: InspectorTab::Files,
            repo_label: None,
            session_branch: None,
            worktree_path: None,
            scope: initial_scope,
            diff_view_mode: DiffViewMode::Unified,
            file_picker_open: false,
            selected_turn_id: None,
            loaded_scope: None,
            loaded_turn_id: None,
            file_patch_identities: Vec::new(),
            turns: Vec::new(),
            files: Vec::new(),
            rows: Vec::new(),
            split_rows: Vec::new(),
            split_first_row_by_file: Vec::new(),
            line_count: 0,
            loading: false,
            error_message: None,
            selected_file_index: 0,
            file_list: None,
            files_loading: false,
            files_error: None,
            git_status: None,
            git_status_error: None,
            selected_file_path: None,
            selected_file_origin: None,
            loaded_file: None,
            file_loading: false,
            file_error: None,
            file_viewer_state: crate::ui_components::file_viewer::FileViewerState::new(true),
            file_viewer_scroll: ScrollHandle::new(),
            file_viewer_find_input,
            last_viewer_find_scroll: None,
            tracked_viewer_image: None,
            retired_viewer_images: Vec::new(),
            md_preview: true,
            only_changed: false,
            follow_changes: true,
            expanded_dirs: HashSet::new(),
            tree_cache: None,
            tree_rev: 0,
            viewer_lines_cache: None,
            viewer_lines_rev: 0,
            seen_root_dirs: HashSet::new(),
            known_changed_paths: HashSet::new(),
            highlighted_changed_paths: HashSet::new(),
            highlighted_tree_paths: HashSet::new(),
            changed_baseline_initialized: false,
            capabilities: None,
            analysis: code_analysis::Analysis::default(),
            filter_composer: ComposerBuffer::new(),
            changes_filter_composer: ComposerBuffer::new(),
            review_composer: ComposerBuffer::new(),
            filter_focused: false,
            draft_focused: false,
            review_input_focused: false,
            cursor_blink: CursorBlink::default(),
            filter_bounds: None,
            filter_caret_x: None,
            review: diff_review::DiffReviewState::default(),
            restore: restore::RestoreUiState::default(),
            session_connected: false,
            session_archived: false,
            session_read_only: false,
            session_turn_running: false,
            connection_generation: 0,
            on_send_review: None,
            on_restore_files: None,
            on_file_viewer_action: None,
            files_scroll: UniformListScrollHandle::new(),
            lines_scroll: UniformListScrollHandle::new(),
            tree_scroll: UniformListScrollHandle::new(),
            viewer_lines_scroll: UniformListScrollHandle::new(),
            viewer_md_scroll: ScrollHandle::new(),
            summary_scroll: ScrollHandle::new(),
            callbacks,
            current_scope_slot,
            browser,
            workbench_git,
            workbench_git_dirty: false,
            live_enabled: std::env::var_os("AFDESK_BOXING_URL").is_some(),
            live_runtime: None,
            live_stop: None,
            live_serial: 0,
            live_status: String::new(),
            workbench_client: None,
            inspector_visible: false,
            browser_project: None,
            af_run_id: None,
            layout_probe: None,
            #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
            last_applied_diff_scope: None,
            #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
            diff_apply_count: 0,
        };
        let self_entity = cx.entity();
        cx.observe(&self_entity, |this, _, cx| {
            if this.workbench_git_dirty {
                this.sync_workbench_git(cx);
            }
            this.sync_svg_preview_image();
            this.release_retired_viewer_images(cx);
        })
        .detach();
        pane
    }

    pub fn begin_session_load(&mut self, sid: &str) {
        let changed = self.session_id.as_deref() != Some(sid);
        self.session_id = Some(sid.to_string());
        if changed {
            self.clear_analysis();
            self.cancel_live();
            let (_, restored_draft) = self
                .review
                .set_session_context(Some(sid), self.browser_project.as_deref());
            self.sync_review_composer_from_draft(restored_draft);
            self.restore.reset();
            self.review_input_focused = false;
            self.displayed_session_id = None;
            self.files.clear();
            self.rows.clear();
            self.split_rows.clear();
            self.split_first_row_by_file.clear();
            self.turns.clear();
            self.line_count = 0;
            self.selected_file_index = 0;
            self.selected_turn_id = None;
            self.loaded_scope = None;
            self.loaded_turn_id = None;
            self.file_patch_identities.clear();
            sync_scope_slot(&self.current_scope_slot, self.scope, None);
            #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
            {
                self.last_applied_diff_scope = None;
            }
            self.file_picker_open = false;
            self.changes_filter_composer = ComposerBuffer::new();
            self.file_list = None;
            self.files_error = None;
            self.git_status = None;
            self.git_status_error = None;
            self.selected_file_path = None;
            self.selected_file_origin = None;
            self.loaded_file = None;
            self.file_loading = false;
            self.file_error = None;
            self.file_viewer_state.close();
            self.sync_tracked_viewer_image();
            self.md_preview = true;
            self.expanded_dirs.clear();
            self.invalidate_tree_cache();
            self.invalidate_viewer_lines_cache();
            self.seen_root_dirs.clear();
            self.known_changed_paths.clear();
            self.highlighted_changed_paths.clear();
            self.highlighted_tree_paths.clear();
            self.changed_baseline_initialized = false;
            self.af_run_id = None;
            self.workbench_git_dirty = true;
        }
        self.loading = true;
        self.files_loading = true;
        self.error_message = None;
        self.files_error = None;
    }

    pub fn set_browser_backend_context(
        &mut self,
        client_slot: Arc<std::sync::Mutex<Option<desk_protocol::DeskClient>>>,
        runtime: Arc<tokio::runtime::Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.live_runtime = Some(runtime.clone());
        self.browser.update(cx, |browser, _| {
            browser.set_backend_context(client_slot, runtime);
        });
    }

    pub fn set_capabilities(
        &mut self,
        capabilities: Option<desk_protocol::Capabilities>,
        cx: &mut Context<Self>,
    ) {
        self.capabilities = capabilities.clone();
        self.analysis.available = desk_protocol::is_capability_available(
            self.capabilities.as_ref(),
            desk_protocol::CapabilityId::LspManager,
        );
        if !self.analysis.available {
            self.reset_analysis();
        }
        self.browser.update(cx, |browser, cx| {
            browser.set_capabilities(capabilities, cx);
        });
        let af_gc_available = desk_protocol::is_capability_available(
            self.capabilities.as_ref(),
            desk_protocol::CapabilityId::AfGcRun,
        );
        let af_gc_reason = (!af_gc_available).then(|| {
            self.capabilities
                .as_ref()
                .and_then(|caps| caps.items.get("af.gc_run"))
                .and_then(|entry| match entry {
                    desk_protocol::CapabilityState::Unavailable { reason } => {
                        Some(format!("af.gc_run unavailable ({})", reason.as_str()))
                    }
                    desk_protocol::CapabilityState::Available => None,
                })
                .unwrap_or_else(|| {
                    self.display_lang
                        .text(
                            "이 서버에서 af gc 기능을 사용할 수 없습니다.",
                            "af gc is unavailable on this server.",
                        )
                        .to_string()
                })
        });
        let af_run_id = self.af_run_id.clone();
        let af_caps = self.capabilities.clone();
        self.workbench_git.update(cx, |wb, cx| {
            wb.set_af_gc_capability(af_caps, af_gc_reason, af_run_id, cx);
        });
    }

    pub fn set_af_run_id(&mut self, run_id: Option<String>, cx: &mut Context<Self>) {
        let cleaned = run_id
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        if self.af_run_id != cleaned {
            self.af_run_id = cleaned;
            self.sync_workbench_git(cx);
        }
    }

    fn is_capability_available(&self, id: desk_protocol::CapabilityId) -> bool {
        desk_protocol::is_capability_available(self.capabilities.as_ref(), id)
    }

    pub fn clear_session(&mut self) {
        self.clear_analysis();
        self.cancel_live();
        self.review.clear_active_view();
        self.restore.reset();
        self.review_composer = ComposerBuffer::new();
        self.review_input_focused = false;
        self.session_archived = false;
        self.session_read_only = false;
        self.session_turn_running = false;
        self.session_id = None;
        self.displayed_session_id = None;
        self.af_run_id = None;
        self.repo_label = None;
        self.session_branch = None;
        self.worktree_path = None;
        self.files.clear();
        self.rows.clear();
        self.split_rows.clear();
        self.split_first_row_by_file.clear();
        self.turns.clear();
        self.line_count = 0;
        self.selected_file_index = 0;
        self.selected_turn_id = None;
        self.loaded_scope = None;
        self.loaded_turn_id = None;
        self.file_patch_identities.clear();
        sync_scope_slot(&self.current_scope_slot, self.scope, None);
        #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
        {
            self.last_applied_diff_scope = None;
        }
        self.file_picker_open = false;
        self.changes_filter_composer = ComposerBuffer::new();
        self.loading = false;
        self.error_message = None;
        self.file_list = None;
        self.files_loading = false;
        self.files_error = None;
        self.git_status = None;
        self.git_status_error = None;
        self.selected_file_path = None;
        self.selected_file_origin = None;
        self.loaded_file = None;
        self.file_loading = false;
        self.file_error = None;
        self.file_viewer_state.close();
        self.sync_tracked_viewer_image();
        self.md_preview = true;
        self.expanded_dirs.clear();
        self.invalidate_tree_cache();
        self.invalidate_viewer_lines_cache();
        self.seen_root_dirs.clear();
        self.known_changed_paths.clear();
        self.highlighted_changed_paths.clear();
        self.highlighted_tree_paths.clear();
        self.changed_baseline_initialized = false;
        self.workbench_git_dirty = true;
    }

    pub fn is_no_workspace_state(&self) -> bool {
        has_no_workspace_state(
            self.session_id.is_some(),
            self.file_list.is_some(),
            !self.files.is_empty(),
            self.loading,
            self.files_loading,
        )
    }

    pub fn set_workspace_context(
        &mut self,
        repo_label: Option<String>,
        session_branch: Option<String>,
        worktree_path: Option<String>,
    ) {
        self.repo_label = repo_label;
        self.session_branch = session_branch;
        if self.worktree_path != worktree_path {
            self.clear_analysis();
        }
        self.worktree_path = worktree_path;
    }

    pub fn apply_file_list(&mut self, list: SessionFileListResponse) {
        if self
            .file_list
            .as_ref()
            .is_some_and(|old| old.root != list.root)
        {
            self.clear_analysis();
        }
        for entry in &list.entries {
            if entry.kind == "dir"
                && !entry.path.is_empty()
                && !entry.path.contains('/')
                && self.seen_root_dirs.insert(entry.path.clone())
            {
                self.expanded_dirs.insert(entry.path.clone());
            }
        }
        self.file_list = Some(list);
        self.files_loading = false;
        self.files_error = None;
        self.invalidate_tree_cache();
    }

    pub fn apply_git_status(&mut self, status: SessionGitStatusResponse) {
        self.git_status = Some(status);
        self.git_status_error = None;
        self.workbench_git_dirty = true;
        self.invalidate_tree_cache();
        self.reconcile_follow_changes();
    }

    pub fn is_project_file_selected(&self) -> bool {
        matches!(self.selected_file_origin, Some(FileOpenTarget::Project(_)))
    }

    pub fn apply_session_file_content(&mut self, path: &str, content: SessionFileContentResponse) {
        if self.is_project_file_selected() {
            return;
        }
        self.apply_file_content(path, content);
    }

    pub fn apply_session_file_error(&mut self, path: &str, error: String) {
        if self.is_project_file_selected() {
            return;
        }
        self.apply_file_error(path, error);
    }

    pub fn apply_file_content(&mut self, path: &str, content: SessionFileContentResponse) {
        if self.selected_file_path.as_deref() != Some(path) {
            return;
        }
        if self.loaded_file.as_ref() != Some(&content) {
            self.reset_analysis();
            self.invalidate_viewer_lines_cache();
        }
        self.loaded_file = Some(content);
        self.file_loading = false;
        self.file_error = None;
    }

    pub fn apply_file_error(&mut self, path: &str, error: String) {
        if self.selected_file_path.as_deref() != Some(path) {
            return;
        }
        self.reset_analysis();
        self.file_loading = false;
        self.file_error = Some(error);
    }

    pub fn apply_result(&mut self, sid: String, result: DiffResult) {
        #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
        {
            self.last_applied_diff_scope = Some(result.scope.clone());
            self.diff_apply_count = self.diff_apply_count.wrapping_add(1);
        }
        let file_count = result.files.len();
        let rows = flatten_diff(&result);
        let mut first_row_by_file = vec![0usize; file_count];
        let mut diff_lines = 0usize;
        for (row_ix, row) in rows.iter().enumerate() {
            match row {
                VirtualDiffRow::FileHeader { file_index, .. } => {
                    if let Some(slot) = first_row_by_file.get_mut(*file_index) {
                        *slot = row_ix;
                    }
                }
                VirtualDiffRow::Line { .. } => {
                    diff_lines += 1;
                }
                _ => {}
            }
        }
        let (split_rows, split_first_row_by_file) = build_split_rows(&rows, file_count);

        self.files = result
            .files
            .into_iter()
            .enumerate()
            .map(|(ix, f)| DiffFileEntry {
                path: f.path,
                previous_path: f.previous_path,
                session_path: f.session_path,
                project_path: f.project_path,
                change: f.change,
                additions: f.additions,
                deletions: f.deletions,
                binary: f.binary,
                first_row_index: first_row_by_file.get(ix).copied().unwrap_or(0),
            })
            .collect();
        self.invalidate_tree_cache();
        self.turns = result.turns;
        self.rows = rows;
        self.split_rows = split_rows;
        self.split_first_row_by_file = split_first_row_by_file;
        self.line_count = diff_lines;
        self.displayed_session_id = Some(sid.clone());
        let (loaded_scope, loaded_turn_id) = match &result.scope {
            desk_protocol::DiffScope::Session => (Some(DiffScopeChoice::Session), None),
            desk_protocol::DiffScope::Uncommitted => (Some(DiffScopeChoice::Uncommitted), None),
            desk_protocol::DiffScope::Turn { turn_id } => {
                (Some(DiffScopeChoice::Turn), Some(turn_id.clone()))
            }
            desk_protocol::DiffScope::Compare { .. } => (None, None),
        };
        self.loaded_scope = loaded_scope;
        self.loaded_turn_id = loaded_turn_id;
        self.selected_file_index = 0;
        self.loading = false;
        self.error_message = None;
        self.restore.cancel_confirm();
        let (_, restored_draft) = self
            .review
            .set_session_context(Some(&sid), self.browser_project.as_deref());
        if !self.review_input_focused {
            self.sync_review_composer_from_draft(restored_draft);
        }
        let file_paths: Vec<String> = self.files.iter().map(|f| f.path.clone()).collect();
        self.file_patch_identities = diff_review::file_patch_identities(&self.rows, &file_paths);
        let scope_key = diff_review::diff_scope_key(self.scope, self.selected_turn_id.as_deref());
        self.review
            .reanchor_for_rows(&scope_key, &self.rows, &file_paths);
        self.reconcile_follow_changes();
    }

    #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
    pub(crate) fn last_applied_diff_scope(&self) -> Option<&desk_protocol::DiffScope> {
        self.last_applied_diff_scope.as_ref()
    }

    #[cfg(all(feature = "test-support", feature = "gallery-observe"))]
    pub(crate) fn diff_apply_count(&self) -> u64 {
        self.diff_apply_count
    }

    pub fn changed_files(&self) -> Vec<ChangedFileSummary> {
        let git_files = self
            .git_status
            .as_ref()
            .map(|g| g.files.as_slice())
            .unwrap_or(&[]);
        merge_changed_files(&self.files, git_files)
    }

    fn invalidate_tree_cache(&mut self) {
        self.tree_rev = self.tree_rev.wrapping_add(1);
        self.tree_cache = None;
    }

    fn invalidate_viewer_lines_cache(&mut self) {
        self.viewer_lines_rev = self.viewer_lines_rev.wrapping_add(1);
        self.viewer_lines_cache = None;
    }

    pub fn clear_loaded_file_cache(&mut self) {
        self.loaded_file = None;
        self.sync_tracked_viewer_image();
        self.reset_analysis();
        self.invalidate_viewer_lines_cache();
    }

    fn clear_open_file_fields(&mut self) {
        self.selected_file_path = None;
        self.selected_file_origin = None;
        self.loaded_file = None;
        self.invalidate_viewer_lines_cache();
        self.file_loading = false;
        self.file_error = None;
        self.viewer_md_scroll.set_offset(Point::default());
    }

    fn sync_tracked_viewer_image(&mut self) {
        if let Some(retired) = take_replaced_viewer_image(
            &mut self.tracked_viewer_image,
            self.file_viewer_state.decoded_image.as_ref(),
        ) {
            self.retired_viewer_images.push(retired);
        }
        self.retired_viewer_images
            .extend(self.file_viewer_state.take_retired_viewer_images());
    }

    fn sync_svg_preview_image(&mut self) {
        let should_decode = self.file_viewer_state.load_state
            == crate::ui_components::file_viewer::FileViewerLoadState::Ready
            && !self.file_viewer_state.svg_decode_attempted
            && self.file_viewer_state.decoded_image.is_none()
            && self.file_viewer_state.meta.as_ref().is_some_and(|m| {
                m.viewer_kind == desk_protocol::file_viewer::ViewerKind::Svg
                    && !crate::ui_components::file_viewer::is_executable_file(m)
                    && m.previewable
            });
        if !should_decode {
            return;
        }
        let Some(sanitized) = self
            .file_viewer_state
            .sanitized_preview
            .as_deref()
            .or(self.file_viewer_state.text_content.as_deref())
            .map(str::to_owned)
        else {
            return;
        };
        let raw_opt = self.file_viewer_state.text_content.clone();
        self.file_viewer_state.svg_decode_attempted = true;
        match crate::ui_components::file_viewer::decode_safe_svg_preview(
            &sanitized,
            raw_opt.as_deref(),
        ) {
            Ok(image) => {
                self.file_viewer_state.decoded_image = Some(image);
                self.file_viewer_state.svg_block_reason = None;
            }
            Err(reason) => {
                self.file_viewer_state.decoded_image = None;
                self.file_viewer_state.svg_block_reason = Some(reason);
            }
        }
    }

    pub(crate) fn release_retired_viewer_images(&mut self, cx: &mut Context<Self>) {
        self.sync_tracked_viewer_image();
        let retired = std::mem::take(&mut self.retired_viewer_images);
        if !retired.is_empty() {
            cx.defer(move |cx| {
                for image in retired {
                    cx.drop_image(image, None);
                }
            });
        }
    }

    fn cached_tree_rows(&mut self, changed: &[ChangedFileSummary]) -> Arc<Vec<TreeRow>> {
        let entries = self
            .file_list
            .as_ref()
            .map(|l| l.entries.as_slice())
            .unwrap_or(&[]);
        cached_tree_rows_with(
            &mut self.tree_cache,
            self.tree_rev,
            entries,
            changed,
            &self.expanded_dirs,
            self.filter_composer.text(),
            self.only_changed,
        )
    }

    fn cached_viewer_lines(&mut self) -> Arc<Vec<SharedString>> {
        let content = self
            .loaded_file
            .as_ref()
            .map(|file| file.content.as_str())
            .unwrap_or("");
        cached_viewer_lines_with(&mut self.viewer_lines_cache, self.viewer_lines_rev, content)
    }

    fn scroll_to_selected_file(&self, file_ix: usize) {
        let target_row = match self.diff_view_mode {
            DiffViewMode::Unified => self.files.get(file_ix).map(|f| f.first_row_index),
            DiffViewMode::Split => self.split_first_row_by_file.get(file_ix).copied(),
        };
        if let Some(row_ix) = target_row {
            self.lines_scroll
                .scroll_to_item_strict(row_ix, ScrollStrategy::Top);
        }
    }

    pub fn select_file(&mut self, file_ix: usize, cx: &mut Context<Self>) {
        self.selected_file_index = file_ix;
        self.scroll_to_selected_file(file_ix);
        cx.notify();
    }

    pub fn set_diff_view_mode(&mut self, mode: DiffViewMode, cx: &mut Context<Self>) {
        if self.diff_view_mode != mode {
            self.diff_view_mode = mode;
            self.scroll_to_selected_file(self.selected_file_index);
            cx.notify();
        }
    }

    pub fn toggle_file_picker(&mut self, cx: &mut Context<Self>) {
        self.file_picker_open = !self.file_picker_open;
        if self.file_picker_open {
            self.review_input_focused = false;
        } else {
            self.filter_focused = false;
        }
        cx.notify();
    }

    pub fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        if path.is_empty() {
            return;
        }
        let has_separate_worktree = self
            .worktree_path
            .as_deref()
            .is_some_and(|w| !w.trim().is_empty());
        let target = if self.browser_project.is_some() && !has_separate_worktree {
            FileOpenTarget::Project(path)
        } else {
            FileOpenTarget::Session(path)
        };
        self.open_file_with_target(target, cx);
    }

    pub fn open_file_with_target(&mut self, target: FileOpenTarget, cx: &mut Context<Self>) {
        let verbatim = match &target {
            FileOpenTarget::Project(p) | FileOpenTarget::Session(p) => p.clone(),
        };
        if verbatim.is_empty() {
            return;
        }
        if !self.commit_analysis_draft() {
            cx.notify();
            return;
        }
        self.reset_analysis();
        self.set_tab(InspectorTab::Files, cx);
        self.selected_file_path = Some(verbatim.clone());
        self.selected_file_origin = Some(target.clone());
        self.loaded_file = None;
        self.invalidate_viewer_lines_cache();
        self.file_loading = true;
        self.file_error = None;
        self.md_preview = is_markdown_path(&verbatim);
        self.viewer_md_scroll.set_offset(Point::default());
        match target {
            FileOpenTarget::Project(path) => {
                if let (Some(project_id), Some(cb)) = (
                    self.browser_project.clone(),
                    self.on_file_viewer_action.as_ref(),
                ) {
                    let request_generation = self
                        .file_viewer_state
                        .begin_open(project_id.clone(), path.clone());
                    self.file_loading = false;
                    cb(crate::backend::BackendMsg::FileViewerOpenRequested {
                        project_id,
                        path,
                        request_generation,
                    });
                } else {
                    self.file_viewer_state.close();
                    self.file_loading = false;
                }
            }
            FileOpenTarget::Session(path) => {
                self.file_viewer_state.close();
                if let Some(sid) = self.session_id.clone() {
                    (self.callbacks.on_read_file)(sid, path);
                } else {
                    self.file_loading = false;
                }
            }
        }
        self.release_retired_viewer_images(cx);
        cx.notify();
    }

    pub fn close_file(&mut self, cx: &mut Context<Self>) {
        if !self.commit_analysis_draft() {
            cx.notify();
            return;
        }
        self.reset_analysis();
        self.file_viewer_state.close();
        self.release_retired_viewer_images(cx);
        if let Some(cb) = self.on_file_viewer_action.as_ref() {
            cb(crate::backend::BackendMsg::CloseMediaLightbox);
        }
        self.clear_open_file_fields();
        cx.notify();
    }

    pub fn toggle_md_preview(&mut self, preview: bool, cx: &mut Context<Self>) {
        self.md_preview = preview;
        if !preview {
            self.viewer_md_scroll.set_offset(Point::default());
        }
        cx.notify();
    }

    pub fn toggle_dir(&mut self, path: &str, cx: &mut Context<Self>) {
        if path.is_empty() {
            return;
        }
        if !self.expanded_dirs.remove(path) {
            self.expanded_dirs.insert(path.to_string());
        }
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: InspectorTab, cx: &mut Context<Self>) {
        if tab != InspectorTab::Browser {
            self.cancel_live();
        }
        self.analysis.invalidate();
        self.active_tab = tab;
        self.filter_focused = false;
        self.sync_browser(cx);
        self.sync_workbench_git(cx);
        cx.notify();
    }

    pub fn open_browser_url(&mut self, url: String, cx: &mut Context<Self>) {
        if !crate::backend::is_allowed_local_browser_url(&url) {
            return;
        }
        self.analysis.invalidate();
        self.active_tab = InspectorTab::Browser;
        self.sync_browser(cx);
        self.browser.update(cx, |browser, cx| {
            browser.open_loopback_url(url, cx);
        });
        cx.notify();
    }

    pub fn open_mobile_device(
        &mut self,
        platform: Option<String>,
        device_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.analysis.invalidate();
        self.active_tab = InspectorTab::Browser;
        self.sync_browser(cx);
        self.browser.update(cx, |browser, cx| {
            browser.focus_mobile_device(platform, device_id, cx);
        });
        cx.notify();
    }

    pub fn set_workbench_client(
        &mut self,
        client: Option<desk_protocol::DeskClient>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .workbench_client
            .as_ref()
            .zip(client.as_ref())
            .is_some_and(|(old, new)| old.gate().same_connection(new.gate()))
        {
            self.clear_analysis();
            self.cancel_live();
            self.review.clear_all();
            self.restore.reset();
            self.review_composer = ComposerBuffer::new();
            self.review_input_focused = false;
        }
        self.session_connected = client.as_ref().is_some_and(|c| !c.gate().is_revoked());
        self.workbench_client = client;
        self.sync_workbench_git(cx);
    }

    pub fn set_on_send_review(&mut self, handler: DiffSendReviewHandler) {
        self.on_send_review = Some(handler);
    }

    pub fn set_on_restore_files(&mut self, handler: DiffRestoreFilesHandler) {
        self.on_restore_files = Some(handler);
    }

    pub fn set_on_file_viewer_action(
        &mut self,
        handler: Arc<dyn Fn(crate::backend::BackendMsg) + Send + Sync>,
    ) {
        self.on_file_viewer_action = Some(handler);
    }

    fn loaded_matches_current_scope(&self) -> bool {
        self.loaded_scope == Some(self.scope) && self.loaded_turn_id == self.selected_turn_id
    }

    fn build_restore_context<'a>(
        &self,
        selected_turn_id: Option<&'a str>,
    ) -> restore::RestoreContext<'a> {
        restore::RestoreContext {
            has_session: self.session_id.is_some(),
            connected: self.session_connected,
            archived: self.session_archived,
            read_only: self.session_read_only,
            capability_available: self
                .is_capability_available(desk_protocol::CapabilityId::SessionsCheckpoints),
            turn_running: self.session_turn_running,
            in_flight: self.restore.in_flight,
            loading: self.loading,
            has_error: self.error_message.is_some(),
            loaded_matches_scope: self.loaded_matches_current_scope(),
            scope: self.scope,
            selected_turn_id,
            file_count: self.files.len(),
        }
    }

    pub fn set_session_guard_context(
        &mut self,
        connection_generation: u64,
        connected: bool,
        archived: bool,
        read_only: bool,
        turn_running: bool,
    ) -> bool {
        let prev_confirm = self.restore.confirm.clone();
        let prev_notice = self.restore.notice.clone();
        let changed = self.connection_generation != connection_generation
            || self.session_connected != connected
            || self.session_archived != archived
            || self.session_read_only != read_only
            || self.session_turn_running != turn_running;
        self.connection_generation = connection_generation;
        self.session_connected = connected;
        self.session_archived = archived;
        self.session_read_only = read_only;
        self.session_turn_running = turn_running;
        let selected_turn_id = self.selected_turn_id.clone();
        let sid = self.session_id.clone();
        let ctx = self.build_restore_context(selected_turn_id.as_deref());
        let mut restore = std::mem::take(&mut self.restore);
        restore.revalidate_confirm(sid.as_deref(), connection_generation, &ctx);
        self.restore = restore;
        changed || self.restore.confirm != prev_confirm || self.restore.notice != prev_notice
    }

    fn sync_review_composer_from_draft(&mut self, draft: Option<String>) {
        let mut buf = ComposerBuffer::new();
        if let Some(text) = draft
            && !text.is_empty()
        {
            buf.replace_text_in_range(None, &text.replace(['\r', '\n'], " "));
        }
        self.review_composer = buf;
    }

    pub fn restore_context(&self) -> restore::RestoreContext<'_> {
        self.build_restore_context(self.selected_turn_id.as_deref())
    }

    pub fn request_restore_all(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            self.restore.notice = Some(restore::RestoreNoticeKind::Blocked(
                restore::RestoreBlockReason::NoSession,
            ));
            cx.notify();
            return;
        };
        let explicit_paths: Vec<String> = self.files.iter().map(|f| f.path.clone()).collect();
        let selected_turn_id = self.selected_turn_id.clone();
        let ctx = self.build_restore_context(selected_turn_id.as_deref());
        let mut restore = std::mem::take(&mut self.restore);
        let _ = restore.request_confirm(
            sid,
            self.connection_generation,
            &ctx,
            &self.turns,
            explicit_paths,
            false,
        );
        self.restore = restore;
        cx.notify();
    }

    pub fn request_restore_file(&mut self, file_index: usize, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        let Some(file) = self.files.get(file_index) else {
            return;
        };
        let path = file.path.clone();
        let removes_file = restore::RestoreConfirmState::is_single_file_removal(file.change);
        let selected_turn_id = self.selected_turn_id.clone();
        let ctx = self.build_restore_context(selected_turn_id.as_deref());
        let mut restore = std::mem::take(&mut self.restore);
        let _ = restore.request_confirm(
            sid,
            self.connection_generation,
            &ctx,
            &self.turns,
            vec![path],
            removes_file,
        );
        self.restore = restore;
        cx.notify();
    }

    pub fn cancel_restore(&mut self, cx: &mut Context<Self>) {
        self.restore.cancel_confirm();
        cx.notify();
    }

    pub fn confirm_restore(&mut self, cx: &mut Context<Self>) {
        let selected_turn_id = self.selected_turn_id.clone();
        let sid = self.session_id.clone();
        let ctx = self.build_restore_context(selected_turn_id.as_deref());
        let mut restore = std::mem::take(&mut self.restore);
        let taken = restore.take_confirmed(sid.as_deref(), self.connection_generation, &ctx);
        self.restore = restore;
        let (sid, req_gen, req) = match taken {
            Ok(confirmed) => confirmed,
            Err(_) => {
                cx.notify();
                return;
            }
        };
        if let Some(handler) = self.on_restore_files.as_ref() {
            handler(sid, req_gen, req);
        } else {
            self.restore.in_flight = false;
            self.restore.notice = Some(restore::RestoreNoticeKind::Blocked(
                restore::RestoreBlockReason::Offline,
            ));
        }
        cx.notify();
    }

    pub fn finish_restore_files(
        &mut self,
        session_id: &str,
        connection_generation: u64,
        result: Result<desk_protocol::RestoreFilesResponse, String>,
        cx: &mut Context<Self>,
    ) {
        if self.session_id.as_deref() != Some(session_id)
            || self.connection_generation != connection_generation
        {
            return;
        }
        self.restore.in_flight = false;
        match result {
            Ok(resp) => {
                self.restore.notice = Some(restore::RestoreNoticeKind::from_response(&resp));
                self.trigger_refresh_all(cx);
            }
            Err(err) => {
                self.restore.notice = Some(restore::RestoreNoticeKind::Error(err));
            }
        }
        cx.notify();
    }

    pub fn finish_review_send(
        &mut self,
        session_id: &str,
        request_id: u64,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.review.finish_send(session_id, request_id, result);
        if self.review.editing_id.is_none() {
            self.review_composer = ComposerBuffer::new();
            self.review_input_focused = false;
        }
        cx.notify();
    }

    pub fn select_diff_line(
        &mut self,
        anchor: diff_review::SelectedLineAnchor,
        extend_range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session_archived || self.session_read_only {
            return;
        }
        let Some(file) = self.files.get(anchor.file_index) else {
            return;
        };
        let path = file.path.clone();
        let scope_key = diff_review::diff_scope_key(self.scope, self.selected_turn_id.as_deref());
        let file_entry = self.file_patch_identities.get(anchor.file_index).copied();
        let selection = if extend_range
            && let Some(existing) = self.review.selection
            && existing.file_index == anchor.file_index
        {
            existing.extend_to(anchor)
        } else {
            diff_review::LineSelection::single(anchor)
        };
        self.review.selection = Some(selection);
        let Some((range, quote)) = diff_review::capture_selection_range(&self.rows, selection)
        else {
            cx.notify();
            return;
        };
        if let Some((_, kept_existing)) = self.review.start_or_update_comment(
            path,
            scope_key,
            range,
            quote,
            file_entry,
            extend_range,
        ) {
            if !kept_existing {
                self.review_composer = ComposerBuffer::new();
            }
            self.file_picker_open = false;
            self.review_input_focused = true;
            self.filter_focused = false;
            self.focus_handle.focus(window);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        }
        cx.notify();
    }

    pub fn save_active_review_comment(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.review.editing_id.clone() else {
            return;
        };
        let text = self.review_composer.text().to_string();
        self.review.save_comment(&id, &text);
        self.review_composer = ComposerBuffer::new();
        self.review_input_focused = false;
        cx.notify();
    }

    pub fn cancel_active_review_comment(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.review.editing_id.clone() {
            self.review.cancel_comment(&id);
        }
        self.review_composer = ComposerBuffer::new();
        self.review_input_focused = false;
        cx.notify();
    }

    pub fn edit_review_comment(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(body) = self.review.begin_edit(id) else {
            return;
        };
        let mut buf = ComposerBuffer::new();
        if !body.is_empty() {
            buf.replace_text_in_range(None, &body);
        }
        self.review_composer = buf;
        self.review_input_focused = true;
        self.filter_focused = false;
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub fn remove_review_comment(&mut self, id: &str, cx: &mut Context<Self>) {
        let was_editing = self.review.editing_id.as_deref() == Some(id);
        self.review.remove_comment(id);
        if was_editing {
            self.review_composer = ComposerBuffer::new();
            self.review_input_focused = false;
        }
        cx.notify();
    }

    pub fn discard_review_comments(&mut self, cx: &mut Context<Self>) {
        self.review.discard_active_session();
        self.review_composer = ComposerBuffer::new();
        self.review_input_focused = false;
        cx.notify();
    }

    pub fn submit_review(&mut self, cx: &mut Context<Self>) {
        if let Some(reason) = self.review.evaluate_send_blocked(
            self.session_connected,
            self.session_archived,
            self.session_read_only,
        ) {
            self.review
                .set_active_notice(Some(diff_review::ReviewNoticeKind::Blocked(reason)));
            cx.notify();
            return;
        }
        let Some(pending) = self.review.begin_send() else {
            return;
        };
        if let Some(handler) = self.on_send_review.as_ref() {
            handler(
                pending.session_id,
                pending.request_id,
                pending.client_message_id,
                pending.message,
            );
        } else {
            self.review.finish_send(
                &pending.session_id,
                pending.request_id,
                Err("server_disconnected".to_string()),
            );
        }
        cx.notify();
    }

    pub fn set_inspector_context(
        &mut self,
        visible: bool,
        project: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if !visible || self.browser_project.as_deref() != project {
            self.analysis.invalidate();
            self.cancel_live();
        }
        self.inspector_visible = visible;
        if self.browser_project.as_deref() != project {
            self.clear_analysis();
            self.file_viewer_state.close();
            if should_clear_project_file_on_project_change(self.selected_file_origin.as_ref()) {
                self.clear_open_file_fields();
            }
            self.release_retired_viewer_images(cx);
            let (_, restored_draft) = self
                .review
                .set_session_context(self.session_id.as_deref(), project);
            self.sync_review_composer_from_draft(restored_draft);
            self.restore.reset();
            self.review_input_focused = false;
            self.af_run_id = None;
            self.browser_project = project.map(str::to_owned);
        }
        self.sync_browser(cx);
        self.sync_workbench_git(cx);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn apply_browser_update(
        &mut self,
        id: u64,
        result: Result<BrowserUpdate, String>,
        cx: &mut Context<Self>,
    ) {
        self.browser
            .update(cx, |browser, cx| browser.apply_update(id, result, cx));
    }

    fn cancel_live(&mut self) {
        self.live_stop.take();
        self.live_serial = self.live_serial.wrapping_add(1);
        self.live_status.clear();
    }

    fn toggle_live(&mut self, cx: &mut Context<Self>) {
        let running = self.live_stop.is_some();
        self.cancel_live();
        cx.notify();
        if running {
            return;
        }
        let (Some(runtime), Some(client), Some(session)) = (
            self.live_runtime.clone(),
            self.workbench_client.clone(),
            self.session_id.clone(),
        ) else {
            return;
        };
        let serial = self.live_serial;
        let (stop, cancelled) = tokio::sync::oneshot::channel();
        let (done, result) = tokio::sync::oneshot::channel();
        let (progress, mut steps) = tokio::sync::mpsc::channel(8);
        self.live_stop = Some(stop);
        runtime.spawn(async move {
            tokio::select! {
                biased;
                _ = cancelled => (),
                count = client.play_live_game(&session, |event| { let _ = progress.try_send(event); }) => { let _ = done.send(count); }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some(step) = steps.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if this.live_serial == serial {
                        this.live_status = lang_format!(
                            this.display_lang,
                            " · {}/8 · 입력 {}회",
                            " · {}/8 · {} inputs",
                            step["step"],
                            step["sent"]
                        );
                        cx.notify();
                    }
                });
            }
            let status = result.await.unwrap_or(Err("disconnected"));
            let _ = this.update(cx, |this, cx| {
                if this.live_serial == serial {
                    this.live_stop.take();
                    this.live_status = match status {
                        Ok(n) => lang_format!(this.display_lang, " · 입력 {n}회", " · {n} inputs"),
                        Err(e) => lang_format!(
                            this.display_lang,
                            "{} · 중단 {e}",
                            "{} · stopped {e}",
                            this.live_status
                        ),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn live_strip(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let lang = self.display_lang;
        self.session_id.as_ref()?;
        self.live_runtime.as_ref()?;
        if self.workbench_client.as_ref()?.config().is_remote_attach() || !self.live_enabled {
            return None;
        }
        let label = if self.live_stop.is_some() {
            lang_format!(
                lang,
                "세션 복싱 입력 취소{}",
                "Cancel session boxing input{}",
                self.live_status
            )
        } else {
            lang_format!(
                lang,
                "세션 복싱 영상 제어 · 최대 8회{}",
                "Session boxing video control · up to 8 times{}",
                self.live_status
            )
        };
        Some(
            div()
                .id("live-boxing")
                .w_full()
                .min_w_0()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .bg(rgb(palette.s2))
                .text_color(rgb(palette.fg))
                .text_size(px(type_scale::UI))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.toggle_live(cx)))
                .child(label),
        )
    }

    fn sync_browser(&self, cx: &mut Context<Self>) {
        self.browser.update(cx, |browser, cx| {
            browser.set_context(
                self.inspector_visible && self.active_tab == InspectorTab::Browser,
                self.theme_mode,
                self.browser_project.as_deref(),
                cx,
            );
        });
    }

    fn sync_workbench_git(&mut self, cx: &mut Context<Self>) {
        self.workbench_git_dirty = false;
        let theme = self.theme_mode;
        let client = self.workbench_client.clone();
        let project = self.browser_project.clone();
        let session = self.session_id.clone();
        let git_status = self.git_status.clone();
        let af_gc_available = desk_protocol::is_capability_available(
            self.capabilities.as_ref(),
            desk_protocol::CapabilityId::AfGcRun,
        );
        let af_gc_reason = (!af_gc_available).then(|| {
            self.capabilities
                .as_ref()
                .and_then(|caps| caps.items.get("af.gc_run"))
                .and_then(|entry| match entry {
                    desk_protocol::CapabilityState::Unavailable { reason } => {
                        Some(format!("af.gc_run unavailable ({})", reason.as_str()))
                    }
                    desk_protocol::CapabilityState::Available => None,
                })
                .unwrap_or_else(|| {
                    self.display_lang
                        .text(
                            "이 서버에서 af gc 기능을 사용할 수 없습니다.",
                            "af gc is unavailable on this server.",
                        )
                        .to_string()
                })
        });
        let af_run_id = self.af_run_id.clone();
        let af_caps = self.capabilities.clone();
        self.workbench_git.update(cx, |wb, cx| {
            wb.set_theme(theme, cx);
            wb.set_context(client, project, session, git_status, cx);
            wb.set_af_gc_capability(af_caps, af_gc_reason, af_run_id, cx);
        });
    }

    pub fn total_stats(&self) -> (u64, u64) {
        self.files
            .iter()
            .fold((0, 0), |(a, d), f| (a + f.additions, d + f.deletions))
    }

    pub fn pipe_inspector_refresh(
        &self,
    ) -> (DiffScopeChoice, Option<String>, Option<FileOpenTarget>) {
        let open_target = self.selected_file_path.as_ref().map(|path| {
            self.selected_file_origin.clone().unwrap_or_else(|| {
                let has_separate_worktree = self
                    .worktree_path
                    .as_deref()
                    .is_some_and(|w| !w.trim().is_empty());
                if self.browser_project.is_some() && !has_separate_worktree {
                    FileOpenTarget::Project(path.clone())
                } else {
                    FileOpenTarget::Session(path.clone())
                }
            })
        });
        (self.scope, self.selected_turn_id.clone(), open_target)
    }

    pub fn trigger_refresh_all(&mut self, cx: &mut Context<Self>) {
        self.analysis.invalidate();
        self.loading = true;
        self.files_loading = true;
        self.error_message = None;
        self.files_error = None;
        (self.callbacks.on_refresh_all)(self.scope, self.selected_turn_id.clone());
        if let Some(target) = self.pipe_inspector_refresh().2 {
            match target {
                FileOpenTarget::Project(path) => {
                    if let (Some(project_id), Some(cb)) = (
                        self.browser_project.clone(),
                        self.on_file_viewer_action.as_ref(),
                    ) {
                        let request_generation = self
                            .file_viewer_state
                            .begin_open(project_id.clone(), path.clone());
                        self.file_loading = false;
                        self.file_error = None;
                        cb(crate::backend::BackendMsg::FileViewerOpenRequested {
                            project_id,
                            path,
                            request_generation,
                        });
                    }
                }
                FileOpenTarget::Session(path) => {
                    self.file_viewer_state.close();
                    if let Some(sid) = self.session_id.clone() {
                        self.file_loading = true;
                        self.file_error = None;
                        (self.callbacks.on_read_file)(sid, path);
                    }
                }
            }
            self.release_retired_viewer_images(cx);
        }
        cx.notify();
    }

    fn reconcile_follow_changes(&mut self) {
        let current = self.changed_files();
        let current_paths: HashSet<String> = current.iter().map(|f| f.path.clone()).collect();
        if !self.changed_baseline_initialized {
            self.known_changed_paths = current_paths;
            self.changed_baseline_initialized = true;
            return;
        }
        let newly_added: Vec<String> = current
            .iter()
            .filter(|f| !self.known_changed_paths.contains(&f.path))
            .map(|f| f.path.clone())
            .collect();
        if self.follow_changes && !newly_added.is_empty() {
            self.highlighted_changed_paths = newly_added.iter().cloned().collect();
            self.highlighted_tree_paths = current
                .iter()
                .filter(|f| self.highlighted_changed_paths.contains(&f.path))
                .filter_map(|f| f.session_path.clone())
                .filter(|p| !p.is_empty())
                .collect();
            for session_path in &self.highlighted_tree_paths {
                expand_ancestors(&mut self.expanded_dirs, session_path);
            }
            if let Some(first_new) = newly_added.first() {
                if let Some(file_ix) = self.files.iter().position(|f| f.path == *first_new) {
                    self.selected_file_index = file_ix;
                    self.files_scroll
                        .scroll_to_item_strict(file_ix, ScrollStrategy::Center);
                    if let Some(file) = self.files.get(file_ix) {
                        self.lines_scroll
                            .scroll_to_item_strict(file.first_row_index, ScrollStrategy::Top);
                    }
                }
                let first_session_path = current
                    .iter()
                    .find(|f| &f.path == first_new)
                    .and_then(|f| f.session_path.as_deref())
                    .filter(|p| !p.is_empty());
                if let Some(target_tree_path) = first_session_path {
                    let rows = self.cached_tree_rows(&current);
                    if let Some(tree_ix) = rows
                        .iter()
                        .position(|r| !r.is_dir && r.path == target_tree_path)
                    {
                        self.tree_scroll
                            .scroll_to_item_strict(tree_ix, ScrollStrategy::Center);
                    }
                }
            }
        }
        self.known_changed_paths = current_paths;
    }

    pub fn switch_scope(
        &mut self,
        scope: DiffScopeChoice,
        turn_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.scope = scope;
        self.selected_turn_id = turn_id.clone();
        self.loaded_scope = None;
        self.loaded_turn_id = None;
        self.restore.cancel_confirm();
        sync_scope_slot(&self.current_scope_slot, scope, turn_id.clone());
        self.loading = true;
        self.error_message = None;
        (self.callbacks.on_reload)(scope, turn_id);
        cx.notify();
    }

    fn active_filter_composer(&self) -> &ComposerBuffer {
        if self.review_input_focused && self.review.editing_id.is_some() {
            &self.review_composer
        } else if self.active_tab == InspectorTab::Changes {
            &self.changes_filter_composer
        } else {
            self.analysis
                .draft
                .as_ref()
                .filter(|_| self.editing_analysis_draft())
                .unwrap_or(&self.filter_composer)
        }
    }

    fn active_filter_composer_mut(&mut self) -> &mut ComposerBuffer {
        if self.review_input_focused && self.review.editing_id.is_some() {
            return &mut self.review_composer;
        }
        let editing_draft = self.editing_analysis_draft();
        if self.active_tab == InspectorTab::Changes {
            &mut self.changes_filter_composer
        } else {
            self.analysis
                .draft
                .as_mut()
                .filter(|_| editing_draft)
                .unwrap_or(&mut self.filter_composer)
        }
    }

    fn editing_analysis_draft(&self) -> bool {
        self.analysis.draft.is_some() && self.analysis_enabled()
    }

    fn input_focused(&self) -> bool {
        (self.review_input_focused && self.review.editing_id.is_some())
            || (self.filter_focused && self.draft_focused == self.editing_analysis_draft())
    }

    fn sync_active_review_draft(&mut self) {
        if self.review_input_focused
            && let Some(id) = self.review.editing_id.clone()
        {
            let text = self.review_composer.text().to_string();
            self.review.set_draft(&id, text);
        }
    }

    fn file_filter_focused(&self) -> bool {
        !self.review_input_focused
            && self.input_focused()
            && !self.draft_focused
            && self.active_tab == InspectorTab::Files
    }

    fn accept_input(&mut self, text: &str) -> Option<String> {
        if self.review_input_focused && self.review.editing_id.is_some() {
            return Some(text.replace(['\r', '\n'], " "));
        }
        if self.editing_analysis_draft() {
            if !code_analysis::is_single_line(text) {
                self.analysis.reject_line_break();
                return None;
            }
            self.analysis.invalidate();
        }
        Some(text.replace('\n', " "))
    }

    fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.review_input_focused = false;
        self.filter_focused = true;
        self.draft_focused = self.editing_analysis_draft();
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        *self.active_filter_composer_mut() = ComposerBuffer::new();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if self.restore.confirm.is_some() {
            if ks.key == "escape" {
                self.cancel_restore(cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.review_input_focused
            && self.review.editing_id.is_some()
            && crate::theme::is_primary_shortcut_modifier(&ks.modifiers)
            && ks.key == "enter"
        {
            if !self.review_composer.is_composing() {
                self.save_active_review_comment(cx);
            }
            cx.stop_propagation();
            return;
        }
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) || !self.input_focused() {
            return;
        }
        if self.review_input_focused && self.review.editing_id.is_some() {
            match ks.key.as_str() {
                "escape" => {
                    if self.review_composer.is_composing() {
                        return;
                    }
                    self.review_composer.unmark_text();
                    self.cancel_active_review_comment(cx);
                    cx.stop_propagation();
                    return;
                }
                "enter" => {
                    if self.review_composer.is_composing() {
                        return;
                    }
                    self.save_active_review_comment(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        let editing_draft = self.editing_analysis_draft();
        if editing_draft && !self.review_input_focused {
            self.analysis.invalidate();
        }
        match ks.key.as_str() {
            "escape" => {
                if self.active_filter_composer().is_composing() {
                    return;
                }
                self.active_filter_composer_mut().unmark_text();
                if !editing_draft && !self.active_filter_composer().text().is_empty() {
                    *self.active_filter_composer_mut() = ComposerBuffer::new();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                } else {
                    self.filter_focused = false;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.active_filter_composer().is_composing() {
                    return;
                }
                if self.active_filter_composer_mut().backspace() {
                    self.sync_active_review_draft();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.active_filter_composer().is_composing() {
                    return;
                }
                if self.active_filter_composer_mut().delete() {
                    self.sync_active_review_draft();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.active_filter_composer().is_composing() {
                    return;
                }
                self.active_filter_composer_mut().move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.active_filter_composer().is_composing() {
                    return;
                }
                self.active_filter_composer_mut().move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.active_filter_composer().is_composing() {
                    return;
                }
                self.active_filter_composer_mut().move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.active_filter_composer().is_composing() {
                    return;
                }
                self.active_filter_composer_mut().move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &DiffFilterPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if self.input_focused()
            && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
        {
            let Some(text) = self.accept_input(&text) else {
                cx.notify();
                return;
            };
            self.active_filter_composer_mut()
                .replace_text_in_range(None, &text);
            self.sync_active_review_draft();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn resolved_repo_label(&self) -> String {
        let lang = self.display_lang;
        if let Some(label) = self
            .repo_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return label.to_string();
        }
        if let Some(root) = self.file_list.as_ref().map(|f| f.root.as_str())
            && let Some(name) = path_basename(root)
        {
            return name.to_string();
        }
        lang.text("작업 공간", "Workspace").to_string()
    }

    fn resolved_branch(&self) -> Option<String> {
        self.git_status
            .as_ref()
            .and_then(|g| g.branch.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.session_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
    }

    fn has_worktree(&self) -> bool {
        self.worktree_path
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
    }
}

impl Focusable for DiffPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for DiffPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_filter_composer_mut()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self
                .active_filter_composer_mut()
                .selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.active_filter_composer().marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.active_filter_composer_mut().unmark_text();
        if self.filter_focused {
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.input_focused() {
            return;
        }
        let Some(text) = self.accept_input(text) else {
            cx.notify();
            return;
        };
        self.active_filter_composer_mut()
            .replace_text_in_range(range_utf16, &text);
        self.sync_active_review_draft();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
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
        if !self.input_focused() {
            return;
        }
        let Some(text) = self.accept_input(new_text) else {
            cx.notify();
            return;
        };
        self.active_filter_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, &text, new_selected_range);
        self.sync_active_review_draft();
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
        let base = self.filter_bounds.unwrap_or(element_bounds);
        let x = self
            .filter_caret_x
            .unwrap_or_else(|| base.left() + px(space::S1U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S1U)),
            size(px(space::S3U), px(space::legacy::PX18)),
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

struct FileFilterHook {
    pane: Entity<DiffPane>,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

impl IntoElement for FileFilterHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for FileFilterHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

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
        style.size.height = px(space::legacy::PX22).into();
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
        let display: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            self.text.clone().into()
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
                .shape_line(display, px(type_scale::legacy::T12), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(space::S0_5U) + shaped.x_for_index(cursor_utf8);
        self.pane.update(cx, |pane, _| {
            pane.filter_bounds = Some(bounds);
            pane.filter_caret_x = Some(caret_x);
        });
        Some(shaped)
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
        let focus_handle = self.pane.read(cx).focus_handle.clone();
        if self.focused {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(
                bounds.left() + px(space::S0_5U),
                bounds.top() + px(space::S1U),
            );
            let _ = line.paint(origin, px(type_scale::legacy::LH_16), window, cx);
            if self.caret_visible {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        gpui::point(cx_pos, origin.y),
                        size(px(space::legacy::PX1_5), px(space::S3_5U)),
                    ),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

pub fn format_badge_count(count: usize) -> String {
    if count > 99 {
        "99+".to_string()
    } else {
        count.to_string()
    }
}

pub fn is_markdown_path(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".mdx")
}

fn path_basename(path: &str) -> Option<&str> {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    trimmed.rsplit(['/', '\\']).next().filter(|s| !s.is_empty())
}

fn expand_ancestors(expanded_dirs: &mut HashSet<String>, path: &str) {
    let mut current = path;
    while let Some((parent, _)) = current.rsplit_once('/') {
        if !parent.is_empty() {
            expanded_dirs.insert(parent.to_string());
        }
        current = parent;
    }
}

fn is_turn_pill_active(
    scope: DiffScopeChoice,
    selected_turn_id: Option<&str>,
    turn_id: &str,
) -> bool {
    scope == DiffScopeChoice::Turn && selected_turn_id == Some(turn_id)
}

pub fn git_status_to_diff_change(code: &str) -> DiffChange {
    let c = code.trim();
    if c.contains('D') {
        DiffChange::Delete
    } else if c.contains('R') {
        DiffChange::Rename
    } else if c == "??" || c.contains('A') {
        DiffChange::Add
    } else {
        DiffChange::Modify
    }
}

pub fn resolve_changed_file_open_target(
    session_path: Option<&str>,
    project_path: Option<&str>,
    has_browser_project: bool,
) -> Option<FileOpenTarget> {
    if has_browser_project && let Some(p) = project_path.filter(|s| !s.is_empty()) {
        return Some(FileOpenTarget::Project(p.to_string()));
    }
    session_path
        .filter(|s| !s.is_empty())
        .map(|s| FileOpenTarget::Session(s.to_string()))
}

pub fn merge_changed_files(
    diff_files: &[DiffFileEntry],
    git_files: &[SessionGitStatusFile],
) -> Vec<ChangedFileSummary> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for f in diff_files {
        if f.path.is_empty() || !seen.insert(f.path.clone()) {
            continue;
        }
        out.push(ChangedFileSummary {
            path: f.path.clone(),
            session_path: f.session_path.clone(),
            project_path: f.project_path.clone(),
            change: f.change,
            additions: f.additions,
            deletions: f.deletions,
            stats_measured: true,
        });
    }
    for gf in git_files {
        if gf.path.is_empty() || !seen.insert(gf.path.clone()) {
            continue;
        }
        out.push(ChangedFileSummary {
            path: gf.path.clone(),
            session_path: gf.session_path.clone(),
            project_path: gf.project_path.clone(),
            change: git_status_to_diff_change(&gf.status),
            additions: 0,
            deletions: 0,
            stats_measured: false,
        });
    }
    out
}

pub fn filter_diff_files<'a>(
    files: &'a [DiffFileEntry],
    query: &str,
) -> Vec<(usize, &'a DiffFileEntry)> {
    let q = query.trim().to_ascii_lowercase();
    files
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            if q.is_empty() {
                return true;
            }
            f.path.to_ascii_lowercase().contains(&q)
                || f.previous_path
                    .as_deref()
                    .is_some_and(|prev| prev.to_ascii_lowercase().contains(&q))
        })
        .collect()
}

pub fn summarize_git_status(
    git_status: Option<&SessionGitStatusResponse>,
    files: &[DiffFileEntry],
) -> GitStatusStripSummary {
    let mut summary = GitStatusStripSummary {
        diff_file_count: files.len(),
        total_additions: files.iter().map(|f| f.additions).sum(),
        total_deletions: files.iter().map(|f| f.deletions).sum(),
        ..Default::default()
    };
    if let Some(status) = git_status {
        summary.has_branch = status.branch.is_some() || status.ahead > 0 || status.behind > 0;
        summary.ahead = status.ahead;
        summary.behind = status.behind;
        for gf in &status.files {
            let trimmed = gf.status.trim();
            if trimmed == "??" {
                summary.unstaged_count += 1;
                continue;
            }
            let bytes = gf.status.as_bytes();
            if bytes.len() >= 2 {
                if bytes[0] != b' ' && bytes[0] != b'?' {
                    summary.staged_count += 1;
                }
                if bytes[1] != b' ' {
                    summary.unstaged_count += 1;
                }
            } else if !trimmed.is_empty() {
                summary.unstaged_count += 1;
            }
        }
    }
    summary
}

pub fn build_split_rows(
    rows: &[VirtualDiffRow],
    file_count: usize,
) -> (Vec<SplitDiffRow>, Vec<usize>) {
    let mut out = Vec::new();
    let mut first_row_by_file = vec![0usize; file_count];
    let mut pending_del: Vec<(Option<u64>, &str, usize, usize)> = Vec::new();
    let mut pending_add: Vec<(Option<u64>, &str, usize, usize)> = Vec::new();

    let flush_pending = |del: &mut Vec<(Option<u64>, &str, usize, usize)>,
                         add: &mut Vec<(Option<u64>, &str, usize, usize)>,
                         out: &mut Vec<SplitDiffRow>| {
        let count = del.len().max(add.len());
        for i in 0..count {
            let left = del
                .get(i)
                .map(|(line_no, text, file_index, row_index)| SplitSideCell {
                    line_number: *line_no,
                    content: (*text).to_string(),
                    kind: SplitCellKind::Deletion,
                    file_index: *file_index,
                    unified_row_index: Some(*row_index),
                })
                .unwrap_or_else(SplitSideCell::empty);
            let right = add
                .get(i)
                .map(|(line_no, text, file_index, row_index)| SplitSideCell {
                    line_number: *line_no,
                    content: (*text).to_string(),
                    kind: SplitCellKind::Addition,
                    file_index: *file_index,
                    unified_row_index: Some(*row_index),
                })
                .unwrap_or_else(SplitSideCell::empty);
            out.push(SplitDiffRow::Pair { left, right });
        }
        del.clear();
        add.clear();
    };

    for (row_index, row) in rows.iter().enumerate() {
        match row {
            VirtualDiffRow::FileHeader {
                file_index,
                path,
                previous_path,
                change,
                additions,
                deletions,
                binary,
            } => {
                flush_pending(&mut pending_del, &mut pending_add, &mut out);
                if let Some(slot) = first_row_by_file.get_mut(*file_index) {
                    *slot = out.len();
                }
                out.push(SplitDiffRow::FileHeader {
                    file_index: *file_index,
                    path: path.clone(),
                    previous_path: previous_path.clone(),
                    change: *change,
                    additions: *additions,
                    deletions: *deletions,
                    binary: *binary,
                });
            }
            VirtualDiffRow::BinaryNotice { file_index, path } => {
                flush_pending(&mut pending_del, &mut pending_add, &mut out);
                out.push(SplitDiffRow::BinaryNotice {
                    file_index: *file_index,
                    path: path.clone(),
                });
            }
            VirtualDiffRow::HunkHeader {
                file_index,
                hunk_index,
                header,
            } => {
                flush_pending(&mut pending_del, &mut pending_add, &mut out);
                out.push(SplitDiffRow::HunkHeader {
                    file_index: *file_index,
                    hunk_index: *hunk_index,
                    header: header.clone(),
                });
            }
            VirtualDiffRow::Line {
                file_index,
                kind,
                old_line,
                new_line,
                content,
                ..
            } => match kind {
                ProtoLineKind::Deletion => {
                    pending_del.push((*old_line, content.as_str(), *file_index, row_index))
                }
                ProtoLineKind::Addition => {
                    pending_add.push((*new_line, content.as_str(), *file_index, row_index))
                }
                ProtoLineKind::Context => {
                    flush_pending(&mut pending_del, &mut pending_add, &mut out);
                    out.push(SplitDiffRow::Pair {
                        left: SplitSideCell {
                            line_number: *old_line,
                            content: content.clone(),
                            kind: SplitCellKind::Context,
                            file_index: *file_index,
                            unified_row_index: Some(row_index),
                        },
                        right: SplitSideCell {
                            line_number: *new_line,
                            content: content.clone(),
                            kind: SplitCellKind::Context,
                            file_index: *file_index,
                            unified_row_index: Some(row_index),
                        },
                    });
                }
                ProtoLineKind::NoNewlineMeta => {
                    flush_pending(&mut pending_del, &mut pending_add, &mut out);
                    out.push(SplitDiffRow::Pair {
                        left: SplitSideCell {
                            line_number: None,
                            content: content.clone(),
                            kind: SplitCellKind::NoNewlineMeta,
                            file_index: *file_index,
                            unified_row_index: None,
                        },
                        right: SplitSideCell {
                            line_number: None,
                            content: content.clone(),
                            kind: SplitCellKind::NoNewlineMeta,
                            file_index: *file_index,
                            unified_row_index: None,
                        },
                    });
                }
            },
        }
    }
    flush_pending(&mut pending_del, &mut pending_add, &mut out);
    (out, first_row_by_file)
}

#[derive(Clone)]
struct TreeNodeMeta {
    path: String,
    name: String,
    is_dir: bool,
    dirty: bool,
    change: Option<DiffChange>,
    size_bytes: Option<u64>,
    openable: bool,
    children: Vec<String>,
}

pub fn build_tree_rows(
    entries: &[SessionFileEntry],
    changed: &[ChangedFileSummary],
    expanded_dirs: &HashSet<String>,
    search_query: &str,
    only_changed: bool,
) -> Vec<TreeRow> {
    let mut changed_map: HashMap<String, (DiffChange, bool)> = HashMap::new();
    let mut dirty_dirs: HashSet<String> = HashSet::new();
    for c in changed {
        let Some(key) = c.session_path.as_deref().filter(|sp| !sp.is_empty()) else {
            continue;
        };
        let openable = c.change != DiffChange::Delete;
        changed_map.insert(key.to_string(), (c.change, openable));
        let mut cursor = key;
        while let Some((parent, _)) = cursor.rsplit_once('/') {
            if !parent.is_empty() {
                dirty_dirs.insert(parent.to_string());
            }
            cursor = parent;
        }
    }

    let mut nodes: BTreeMap<String, TreeNodeMeta> = BTreeMap::new();
    let mut roots: Vec<String> = Vec::new();

    let ensure_dir_chain =
        |dir_path: &str, nodes: &mut BTreeMap<String, TreeNodeMeta>, roots: &mut Vec<String>| {
            let mut prefix = String::new();
            let mut parent_path: Option<String> = None;
            for part in dir_path.split('/').filter(|p| !p.is_empty()) {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                if !nodes.contains_key(&prefix) {
                    let dirty = dirty_dirs.contains(&prefix);
                    nodes.insert(
                        prefix.clone(),
                        TreeNodeMeta {
                            path: prefix.clone(),
                            name: part.to_string(),
                            is_dir: true,
                            dirty,
                            change: None,
                            size_bytes: None,
                            openable: false,
                            children: Vec::new(),
                        },
                    );
                    if let Some(parent) = &parent_path {
                        if let Some(p_node) = nodes.get_mut(parent)
                            && !p_node.children.contains(&prefix)
                        {
                            p_node.children.push(prefix.clone());
                        }
                    } else if !roots.contains(&prefix) {
                        roots.push(prefix.clone());
                    }
                }
                parent_path = Some(prefix.clone());
            }
        };

    for entry in entries {
        if entry.path.is_empty() {
            continue;
        }
        let is_dir = entry.kind == "dir";
        if let Some((parent, _)) = entry.path.rsplit_once('/')
            && !parent.is_empty()
        {
            ensure_dir_chain(parent, &mut nodes, &mut roots);
        }
        if is_dir {
            ensure_dir_chain(&entry.path, &mut nodes, &mut roots);
            continue;
        }
        let (_, name) = split_file_path(&entry.path);
        let change = changed_map.get(&entry.path).map(|(c, _)| *c);
        let dirty = change.is_some();
        if let Some(existing) = nodes.get_mut(&entry.path) {
            existing.size_bytes = entry.size_bytes;
            existing.change = change;
            existing.dirty = dirty;
            existing.openable = true;
        } else {
            nodes.insert(
                entry.path.clone(),
                TreeNodeMeta {
                    path: entry.path.clone(),
                    name: name.to_string(),
                    is_dir: false,
                    dirty,
                    change,
                    size_bytes: entry.size_bytes,
                    openable: true,
                    children: Vec::new(),
                },
            );
            if let Some((parent, _)) = entry.path.rsplit_once('/') {
                if !parent.is_empty()
                    && let Some(p_node) = nodes.get_mut(parent)
                    && !p_node.children.contains(&entry.path)
                {
                    p_node.children.push(entry.path.clone());
                }
            } else if !roots.contains(&entry.path) {
                roots.push(entry.path.clone());
            }
        }
    }

    for (path, (change, openable)) in &changed_map {
        if nodes.contains_key(path) {
            continue;
        }
        if let Some((parent, _)) = path.rsplit_once('/')
            && !parent.is_empty()
        {
            ensure_dir_chain(parent, &mut nodes, &mut roots);
        }
        let (_, name) = split_file_path(path);
        nodes.insert(
            path.clone(),
            TreeNodeMeta {
                path: path.clone(),
                name: name.to_string(),
                is_dir: false,
                dirty: true,
                change: Some(*change),
                size_bytes: None,
                openable: *openable,
                children: Vec::new(),
            },
        );
        if let Some((parent, _)) = path.rsplit_once('/') {
            if !parent.is_empty()
                && let Some(p_node) = nodes.get_mut(parent)
                && !p_node.children.contains(path)
            {
                p_node.children.push(path.clone());
            }
        } else if !roots.contains(path) {
            roots.push(path.clone());
        }
    }

    let query_lower = search_query.trim().to_ascii_lowercase();
    let filtering = only_changed || !query_lower.is_empty();

    let kept_set: HashSet<String> = if filtering {
        let mut kept = HashSet::new();
        for node in nodes.values() {
            if node.is_dir {
                continue;
            }
            let matches_changed = !only_changed || node.dirty;
            let matches_query =
                query_lower.is_empty() || node.path.to_ascii_lowercase().contains(&query_lower);
            if matches_changed && matches_query {
                kept.insert(node.path.clone());
                let mut cursor = node.path.as_str();
                while let Some((parent, _)) = cursor.rsplit_once('/') {
                    if !parent.is_empty() {
                        kept.insert(parent.to_string());
                    }
                    cursor = parent;
                }
            }
        }
        if !only_changed && !query_lower.is_empty() {
            for node in nodes.values() {
                if node.is_dir && node.path.to_ascii_lowercase().contains(&query_lower) {
                    kept.insert(node.path.clone());
                    let mut cursor = node.path.as_str();
                    while let Some((parent, _)) = cursor.rsplit_once('/') {
                        if !parent.is_empty() {
                            kept.insert(parent.to_string());
                        }
                        cursor = parent;
                    }
                }
            }
        }
        kept
    } else {
        HashSet::new()
    };

    let sort_keys = |keys: &mut Vec<String>, nodes: &BTreeMap<String, TreeNodeMeta>| {
        keys.sort_by(|a, b| {
            let na = &nodes[a];
            let nb = &nodes[b];
            (!na.is_dir)
                .cmp(&(!nb.is_dir))
                .then_with(|| {
                    na.name
                        .to_ascii_lowercase()
                        .cmp(&nb.name.to_ascii_lowercase())
                })
                .then_with(|| na.name.cmp(&nb.name))
        });
    };

    let all_keys: Vec<String> = nodes.keys().cloned().collect();
    for key in all_keys {
        if let Some(mut children) = nodes.get(&key).map(|n| n.children.clone()) {
            sort_keys(&mut children, &nodes);
            if let Some(n) = nodes.get_mut(&key) {
                n.children = children;
            }
        }
    }
    sort_keys(&mut roots, &nodes);

    fn emit(
        key: &str,
        depth: usize,
        nodes: &BTreeMap<String, TreeNodeMeta>,
        expanded_dirs: &HashSet<String>,
        filtering: bool,
        kept_set: &HashSet<String>,
        out: &mut Vec<TreeRow>,
    ) {
        if filtering && !kept_set.contains(key) {
            return;
        }
        let Some(node) = nodes.get(key) else {
            return;
        };
        let expanded = node.is_dir && (filtering || expanded_dirs.contains(&node.path));
        out.push(TreeRow {
            path: node.path.clone(),
            name: node.name.clone(),
            depth,
            is_dir: node.is_dir,
            expanded,
            dirty: node.dirty,
            change: node.change,
            size_bytes: node.size_bytes,
            openable: node.openable,
        });
        if expanded {
            for child in &node.children {
                emit(
                    child,
                    depth + 1,
                    nodes,
                    expanded_dirs,
                    filtering,
                    kept_set,
                    out,
                );
            }
        }
    }

    let mut out = Vec::new();
    for root in &roots {
        emit(
            root,
            0,
            &nodes,
            expanded_dirs,
            filtering,
            &kept_set,
            &mut out,
        );
    }
    out
}

fn change_badge(change: DiffChange) -> &'static str {
    match change {
        DiffChange::Add => "A",
        DiffChange::Modify => "M",
        DiffChange::Delete => "D",
        DiffChange::Rename => "R",
    }
}

fn change_tone_hex(change: DiffChange, palette: &'static ThemePalette) -> u32 {
    match change {
        DiffChange::Add => palette.done,
        DiffChange::Modify => palette.needs,
        DiffChange::Delete => palette.failed,
        DiffChange::Rename => palette.merged,
    }
}

fn is_benign_empty_diff_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("no_checkpoints")
        || lower.contains("no checkpoints")
        || lower.contains("session_file_evidence_unavailable")
        || lower.contains("turn_file_evidence_unavailable")
        || (lower.contains("checkpoint")
            && (lower.contains("409") || lower.contains("not found") || lower.contains("none")))
}

fn split_file_path(path: &str) -> (Option<&str>, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) if !dir.is_empty() => (Some(dir), name),
        _ => (None, path),
    }
}

impl Render for DiffPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_svg_preview_image();
        self.release_retired_viewer_images(cx);
        let lang = self.display_lang;
        if self.workbench_git_dirty {
            self.sync_workbench_git(cx);
        }
        self.sync_analysis_connection();
        let is_focused = self.focus_handle.is_focused(window);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let body = self.active_tab.body(self.is_no_workspace_state());
        if body != InspectorBody::Workspace {
            let content = match body {
                InspectorBody::Browser => div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .children(self.live_strip(palette, cx))
                    .child(self.browser.clone()),
                InspectorBody::Workbench => div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(self.workbench_git.clone()),
                _ => div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(space::S6U))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .text_center()
                    .child(lang.text(
                        "파일을 찾아보려면 프로젝트를 선택하세요.",
                        "Select a project to browse its files.",
                    )),
            };
            let dock_header = div()
                .w_full()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .flex_shrink_0()
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .bg(rgb(palette.s1))
                .child(self.render_primary_tabs(0, palette, cx))
                .into_any_element();
            return nara_dock_with_header(
                dock_header,
                content.into_any_element(),
                PartState::Empty,
                crate::theme::nara_layout::ZERO_PX,
                is_focused,
                palette,
            )
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("diff-header", b);
                        }
                        if let Some(b) = children.last().copied() {
                            map.insert("diff-body", b);
                        }
                    }
                })
            })
            .id("diff-pane")
            .track_focus(&self.focus_handle)
            .bg(rgb(palette.sunk))
            .into_any_element();
        }
        let changed_files = self.changed_files();
        let changed_count = changed_files.len();
        let (total_add, total_del) = self.total_stats();
        let file_count = self.files.len();
        let row_count = self.rows.len();
        let split_row_count = self.split_rows.len();
        let (active_bg, active_fg) = primary_action_style(palette, true);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let visible_error = self
            .error_message
            .as_deref()
            .filter(|err| !is_benign_empty_diff_error(err))
            .map(str::to_string);

        let git_summary = summarize_git_status(self.git_status.as_ref(), &self.files);
        let pr_header = self.render_pr_header(
            palette,
            PrHeaderStats {
                total_add,
                total_del,
                file_count,
                changed_count,
            },
            &git_summary,
            cx,
        );
        let primary_tabs = self.render_primary_tabs(changed_count, palette, cx);

        let header = div()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("diff-pr-header", b);
                        }
                        if let Some(b) = children.last().copied() {
                            map.insert("diff-primary-tabs", b);
                        }
                    }
                })
            })
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(pr_header)
            .child(primary_tabs);

        let mut workspace_body = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden();

        if let Some(err) = visible_error {
            workspace_body = workspace_body.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err),
            );
        }

        let show_status_strip =
            matches!(self.active_tab, InspectorTab::Files | InspectorTab::Changes);
        let tree_rows =
            (self.active_tab == InspectorTab::Files).then(|| self.cached_tree_rows(&changed_files));
        let tree_count = tree_rows.as_ref().map_or(0, |rows| rows.len());

        workspace_body = match self.active_tab {
            InspectorTab::Files => {
                if self.selected_file_path.is_some() {
                    workspace_body.child(self.render_inspector_file_panel(window, palette, cx))
                } else {
                    workspace_body.child(self.render_files_explorer(
                        window,
                        palette,
                        &changed_files,
                        tree_rows.unwrap_or_default(),
                        cx,
                    ))
                }
            }
            InspectorTab::Browser => workspace_body.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .children(self.live_strip(palette, cx))
                    .child(self.browser.clone()),
            ),
            InspectorTab::Workbench => workspace_body.child(self.workbench_git.clone()),
            InspectorTab::Changes => workspace_body.child(self.render_changes_tab(
                window,
                palette,
                active_bg,
                active_fg,
                file_count,
                row_count,
                split_row_count,
                cx,
            )),
        };

        if show_status_strip {
            let strip = self.render_bottom_status_strip(palette, &git_summary, tree_count);
            workspace_body = workspace_body.child(strip);
        }

        let dock = nara_dock_with_header(
            header.into_any_element(),
            workspace_body.into_any_element(),
            if self.loading || self.files_loading {
                PartState::Running
            } else {
                PartState::Idle
            },
            crate::theme::nara_layout::ZERO_PX,
            is_focused,
            palette,
        )
        .when_some(self.layout_probe.clone(), |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert("diff-header", b);
                    }
                    if let Some(b) = children.last().copied() {
                        map.insert("diff-body", b);
                    }
                }
            })
        })
        .id("diff-pane")
        .key_context("DiffPane")
        .track_focus(&self.focus_handle)
        .on_action(cx.listener(Self::on_paste))
        .on_key_down(cx.listener(Self::on_key_down))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                if !this.review_input_focused {
                    this.filter_focused = false;
                }
                this.focus_handle.focus(window);
                cx.notify();
            }),
        )
        .bg(rgb(palette.sunk))
        .border(px(border::FOCUS))
        .border_color(if is_focused {
            rgb(palette.ring)
        } else {
            panel_border(palette, false)
        });

        if let Some(confirm) = self.restore.confirm.clone() {
            let modal = self.render_restore_confirm_modal(&confirm, palette, cx);
            return div()
                .relative()
                .size_full()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .min_h_0()
                .child(dock)
                .child(modal)
                .into_any_element();
        }
        dock.into_any_element()
    }
}

impl DiffPane {
    fn render_restore_confirm_modal(
        &self,
        confirm: &restore::RestoreConfirmState,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let (on_danger_fg, danger_bg) = palette.danger_solid_colors();
        crate::ui_components::render_modal_scrim(
            palette,
            div()
                .id("restore-confirm-dialog")
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .w_full()
                .max_w(px(dim::legacy::D400))
                .p(px(space::S5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s1))
                .shadow(palette.lift_2())
                .flex()
                .flex_col()
                .gap(px(space::S3U))
                .child(
                    div()
                        .text_size(px(type_scale::MESSAGE))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(confirm.title(lang)),
                )
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg2))
                        .child(confirm.description(lang)),
                )
                .when_some(confirm.removes_notice(lang), |d, notice| {
                    d.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.failed))
                            .child(notice),
                    )
                })
                .child(
                    div()
                        .pt(px(space::S1U))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .id("restore-confirm-cancel")
                                .px(px(space::S3U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_restore(cx);
                                }))
                                .child(restore::restore_cancel_label(lang)),
                        )
                        .child(
                            div()
                                .id("restore-confirm-submit")
                                .px(px(space::S3U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::SM))
                                .bg(danger_bg)
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(on_danger_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_restore(cx);
                                }))
                                .child(restore::restore_confirm_label(lang)),
                        ),
                ),
        )
    }

    fn render_restore_action_button(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let lang = self.display_lang;
        let eligible = restore::evaluate_restore_eligibility(&self.restore_context());
        let enabled = eligible.is_ok();
        let label = restore::restore_button_label(lang);
        let mut btn = div()
            .id("diff-restore-btn")
            .flex_shrink_0()
            .whitespace_nowrap()
            .h(px(space::legacy::PX18))
            .px(px(space::S1_5U))
            .rounded(px(radius::XS))
            .border_1()
            .border_color(if enabled {
                rgba(palette.line2)
            } else {
                rgba(palette.line)
            })
            .bg(if enabled {
                rgb(palette.s2)
            } else {
                crate::theme::transparent()
            })
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .text_size(px(type_scale::XS3))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if enabled {
                rgb(palette.fg2)
            } else {
                rgb(palette.fg4)
            })
            .child(icon_svg(
                IconName::History,
                10.0,
                Hsla::from(rgb(if enabled { palette.fg2 } else { palette.fg4 })),
            ))
            .child(label);
        if enabled {
            btn = btn
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.request_restore_all(cx);
                }));
        } else if let Err(reason) = eligible {
            btn = btn.on_click(cx.listener(move |this, _, _, cx| {
                this.restore.notice = Some(restore::RestoreNoticeKind::Blocked(reason));
                cx.notify();
            }));
        }
        btn
    }

    fn render_review_bar(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let lang = self.display_lang;
        let saved_count = self.review.saved_count();
        let notice = self.review.active_notice().cloned();
        if saved_count == 0 && notice.is_none() {
            return None;
        }
        let blocked = self.review.evaluate_send_blocked(
            self.session_connected,
            self.session_archived,
            self.session_read_only,
        );
        let send_enabled = blocked.is_none();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let (active_bg, active_fg) = primary_action_style(palette, send_enabled);

        let mut bar = div()
            .flex_shrink_0()
            .w_full()
            .bg(rgb(palette.s2))
            .border_b_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col();

        if saved_count > 0 {
            let expanded = self.review.list_expanded;
            bar = bar.child(
                div()
                    .h(px(space::legacy::PX28))
                    .px(px(space::S2_5U))
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .id("diff-review-toggle-list")
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .cursor_pointer()
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review.list_expanded = !this.review.list_expanded;
                                cx.notify();
                            }))
                            .child(icon_svg(
                                if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                },
                                10.0,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child(diff_review::comments_count_label(saved_count, lang)),
                    )
                    .child(div().flex_1().min_w_0())
                    .child(
                        div()
                            .id("diff-review-discard-btn")
                            .flex_shrink_0()
                            .px(px(space::S1_5U))
                            .py(px(space::legacy::PX1_5))
                            .rounded(px(radius::XS))
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.discard_review_comments(cx);
                            }))
                            .child(diff_review::discard_label(lang)),
                    )
                    .child(
                        div()
                            .id("diff-review-send-btn")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX1_5))
                            .rounded(px(radius::XS))
                            .bg(active_bg)
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(active_fg)
                            .when(send_enabled, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_review(cx);
                                }))
                            })
                            .child(diff_review::send_review_label(
                                self.review.is_sending(),
                                lang,
                            )),
                    ),
            );

            if let Some(reason) = blocked
                && reason != diff_review::ReviewSendBlockReason::Empty
            {
                bar = bar.child(
                    div()
                        .px(px(space::S2_5U))
                        .pb(px(space::S1U))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(reason.message(lang)),
                );
            }

            if expanded {
                let mut list = div()
                    .id("diff-review-list")
                    .w_full()
                    .max_h(px(dim::legacy::D180))
                    .overflow_y_scroll()
                    .px(px(space::S2_5U))
                    .pb(px(space::S1_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U));
                for (comment_ix, comment) in self.review.saved_comments().into_iter().enumerate() {
                    let id_edit = comment.id.clone();
                    let id_del = comment.id.clone();
                    let range_text = diff_review::range_label(if comment.outdated {
                        comment.range
                    } else {
                        comment.current_range()
                    });
                    list = list.child(
                        div()
                            .w_full()
                            .p(px(space::S1_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s1))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.fg3))
                                            .child(format!("{}, {range_text}", comment.path)),
                                    )
                                    .when(comment.outdated, |d| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(space::S1U))
                                                .rounded(px(radius::XS))
                                                .bg(palette.tint_bg(palette.needs))
                                                .text_size(px(type_scale::XS3))
                                                .text_color(rgb(palette.needs))
                                                .child(diff_review::outdated_label(lang)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("diff-review-edit", comment_ix))
                                            .flex_shrink_0()
                                            .px(px(space::S1U))
                                            .rounded(px(radius::XS))
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.fg3))
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(rgb(palette.s2)).text_color(rgb(palette.fg))
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.edit_review_comment(&id_edit, window, cx);
                                            }))
                                            .child(diff_review::edit_label(lang)),
                                    )
                                    .child(
                                        div()
                                            .id(("diff-review-del", comment_ix))
                                            .flex_shrink_0()
                                            .px(px(space::S1U))
                                            .rounded(px(radius::XS))
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.fg3))
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(rgb(palette.s2))
                                                    .text_color(rgb(palette.failed))
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.remove_review_comment(&id_del, cx);
                                            }))
                                            .child(diff_review::delete_label(lang)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .child(comment.body.clone()),
                            ),
                    );
                }
                bar = bar.child(list);
            }
        }

        if let Some(n) = notice {
            let is_error = n.is_error();
            bar = bar.child(
                div()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .bg(if is_error {
                        danger_bg
                    } else {
                        palette.tint_bg(palette.done)
                    })
                    .border_t_1()
                    .border_color(if is_error {
                        danger_border
                    } else {
                        palette.tint_border(palette.done)
                    })
                    .text_size(px(type_scale::XS3))
                    .text_color(if is_error {
                        danger_fg
                    } else {
                        rgb(palette.done)
                    })
                    .child(n.text(lang)),
            );
        }

        Some(bar)
    }

    fn render_review_editor(
        &mut self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let (label, quote_preview) = {
            let comment = self.review.editing_comment()?;
            let label = format!(
                "{}, {}",
                comment.path,
                diff_review::range_label(comment.current_range())
            );
            let quote_preview = if comment.quote.is_empty() {
                None
            } else {
                let max_lines = 3usize;
                let mut preview = comment
                    .quote
                    .iter()
                    .take(max_lines)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                if comment.quote.len() > max_lines {
                    preview.push_str("\n…");
                }
                Some(preview)
            };
            (label, quote_preview)
        };
        let lang = self.display_lang;
        let is_focused = self.focus_handle.is_focused(window) && self.review_input_focused;
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && window.is_window_active(),
            cx,
        );
        let text = self.review_composer.text().to_string();
        let can_save = !text.trim().is_empty();
        let (save_bg, save_fg) = primary_action_style(palette, can_save);

        Some(
            div()
                .flex_shrink_0()
                .w_full()
                .p(px(space::S2_5U))
                .bg(rgb(palette.s2))
                .border_b_1()
                .border_color(rgba(palette.line2))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .child(icon_svg(
                            IconName::Pencil,
                            11.0,
                            Hsla::from(rgb(palette.fg3)),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child(label),
                        ),
                )
                .when_some(quote_preview, |d, q| {
                    d.child(
                        div()
                            .w_full()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(q),
                    )
                })
                .child(
                    div()
                        .id("diff-review-input-box")
                        .w_full()
                        .min_h(px(space::legacy::PX28))
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(if is_focused {
                            palette.active_border()
                        } else {
                            rgba(palette.line2)
                        })
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.file_picker_open = false;
                                this.review_input_focused = true;
                                this.filter_focused = false;
                                this.focus_handle.focus(window);
                                CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                                cx.notify();
                            }),
                        )
                        .child(FileFilterHook {
                            pane: cx.entity().clone(),
                            palette,
                            placeholder: diff_review::comment_placeholder(lang),
                            text,
                            selected: self.review_composer.selected_range(),
                            marked: self.review_composer.marked_range(),
                            focused: is_focused,
                            caret_visible,
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .id("diff-review-cancel-edit")
                                .px(px(space::S2U))
                                .py(px(space::legacy::PX1_5))
                                .rounded(px(radius::XS))
                                .bg(rgb(palette.s1))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_active_review_comment(cx);
                                }))
                                .child(diff_review::cancel_label(lang)),
                        )
                        .child(
                            div()
                                .id("diff-review-save-edit")
                                .px(px(space::S2U))
                                .py(px(space::legacy::PX1_5))
                                .rounded(px(radius::XS))
                                .bg(save_bg)
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(save_fg)
                                .when(can_save, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        this.save_active_review_comment(cx);
                                    }))
                                })
                                .child(diff_review::save_comment_label(lang)),
                        ),
                ),
        )
    }
}

struct PrHeaderStats {
    total_add: u64,
    total_del: u64,
    file_count: usize,
    changed_count: usize,
}

impl DiffPane {
    fn select_file_from_picker(&mut self, file_ix: usize, cx: &mut Context<Self>) {
        self.file_picker_open = false;
        self.filter_focused = false;
        self.select_file(file_ix, cx);
    }

    fn render_pr_header(
        &self,
        palette: &'static ThemePalette,
        stats: PrHeaderStats,
        git_summary: &GitStatusStripSummary,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let PrHeaderStats {
            total_add,
            total_del,
            file_count,
            changed_count,
        } = stats;
        let repo_label = self.resolved_repo_label();
        let branch = self.resolved_branch();
        let has_worktree = self.has_worktree();
        let has_drift = git_summary.ahead > 0 || git_summary.behind > 0;
        let has_changes = changed_count > 0 || file_count > 0 || total_add > 0 || total_del > 0;
        let status_dot_hex = if self.loading || self.files_loading {
            palette.running
        } else if has_changes || has_drift {
            palette.needs
        } else {
            palette.done
        };
        let branch_or_repo = branch.clone().unwrap_or(repo_label);
        let status_tag = if has_worktree {
            Some(("WT", palette.human))
        } else if branch.is_some() && has_changes {
            Some(("PR", palette.running))
        } else {
            None
        };
        let show_diff_stats = file_count > 0 || total_add > 0 || total_del > 0;
        let quick_target = if self.active_tab == InspectorTab::Workbench {
            InspectorTab::Changes
        } else {
            InspectorTab::Workbench
        };
        let quick_label = if self.active_tab == InspectorTab::Workbench {
            "Diff"
        } else {
            "Git · PR"
        };

        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .overflow_hidden()
            .child(
                div()
                    .min_w(px(space::S8U))
                    .flex_shrink()
                    .h(px(space::legacy::PX22))
                    .px(px(space::S1_5U))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .items_center()
                    .gap(px(space::S1U))
                    .overflow_hidden()
                    .child(
                        div()
                            .size(px(space::S1_5U))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(status_dot_hex)),
                    )
                    .child(
                        div()
                            .min_w(px(diff_layout::BRANCH_MIN_WIDTH_PX))
                            .flex_1()
                            .truncate()
                            .whitespace_nowrap()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(branch_or_repo),
                    ),
            )
            .when_some(status_tag, |d, (tag, tone)| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S1_5U))
                        .py(px(space::legacy::PX1))
                        .rounded(px(radius::XS))
                        .bg(palette.tint_bg(tone))
                        .border_1()
                        .border_color(palette.tint_border(tone))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(tone))
                        .child(tag),
                )
            })
            .when(show_diff_stats, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .px(px(space::S1U))
                                .py(px(space::legacy::PX1))
                                .rounded(px(radius::XS))
                                .bg(rgba(palette.diff_add_bg))
                                .text_color(rgb(palette.diff_add))
                                .child(format!("+{total_add}")),
                        )
                        .child(
                            div()
                                .px(px(space::S1U))
                                .py(px(space::legacy::PX1))
                                .rounded(px(radius::XS))
                                .bg(rgba(palette.diff_del_bg))
                                .text_color(rgb(palette.diff_del))
                                .child(format!("−{total_del}")),
                        ),
                )
            });

        let right = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .child(
                div()
                    .id("pr-header-action-btn")
                    .h(px(space::legacy::PX22))
                    .px(px(space::S1_5U))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_tab(quick_target, cx);
                    }))
                    .child(quick_label),
            )
            .child(
                div()
                    .id("workspace-refresh-btn")
                    .size(px(space::legacy::PX22))
                    .flex_shrink_0()
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.trigger_refresh_all(cx);
                    }))
                    .child(icon_svg(
                        IconName::Refresh,
                        12.0,
                        Hsla::from(rgb(if self.loading || self.files_loading {
                            palette.needs
                        } else {
                            palette.fg2
                        })),
                    )),
            );

        build_pr_header_bar().child(left).child(right)
    }

    fn render_bottom_status_strip(
        &self,
        palette: &'static ThemePalette,
        summary: &GitStatusStripSummary,
        tree_count: usize,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .overflow_hidden();

        if summary.has_branch {
            let has_drift = summary.ahead > 0 || summary.behind > 0;
            left = left.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S1U))
                    .rounded(px(radius::XS))
                    .bg(if has_drift {
                        palette.tint_bg(palette.needs)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if has_drift {
                        palette.tint_border(palette.needs)
                    } else {
                        rgba(palette.line)
                    })
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(if has_drift {
                        rgb(palette.needs)
                    } else {
                        rgb(palette.fg3)
                    })
                    .child(format!("↑{} ↓{}", summary.ahead, summary.behind)),
            );
        }

        if summary.staged_count > 0 {
            left = left.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.done))
                    .child(lang_format!(
                        lang,
                        "스테이지 {}",
                        "{} staged",
                        summary.staged_count
                    )),
            );
        }
        if summary.unstaged_count > 0 {
            left = left.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.needs))
                    .child(lang_format!(
                        lang,
                        "미스테이지 {}",
                        "{} unstaged",
                        summary.unstaged_count
                    )),
            );
        }
        if summary.diff_file_count > 0 {
            left = left.child(
                div()
                    .min_w(px(space::legacy::PX40))
                    .truncate()
                    .whitespace_nowrap()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg2))
                    .child(lang_format!(
                        lang,
                        "Diff {}개",
                        "{} diffs",
                        summary.diff_file_count
                    )),
            );
        } else if summary.staged_count == 0 && summary.unstaged_count == 0 {
            left = left.child(
                div()
                    .min_w(px(space::legacy::PX40))
                    .truncate()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .child(lang.text("변경 없음", "No changes")),
            );
        }

        let right_label = match self.active_tab {
            InspectorTab::Changes => {
                let mode_label = match self.diff_view_mode {
                    DiffViewMode::Unified => lang.text("통합", "Unified"),
                    DiffViewMode::Split => lang.text("분할", "Split"),
                };
                lang_format!(
                    lang,
                    "{}줄 · {mode_label}",
                    "{} lines · {mode_label}",
                    self.line_count
                )
            }
            InspectorTab::Files => lang_format!(lang, "{tree_count}항목", "{tree_count} items"),
            _ => String::new(),
        };

        let right = render_mono_caption(palette).child(right_label);

        build_bottom_status_strip_bar(palette)
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("diff-status-left", b);
                        }
                        if let Some(b) = children.last().copied() {
                            map.insert("diff-status-right", b);
                        }
                    }
                })
            })
            .child(left)
            .child(right)
    }

    fn render_primary_tabs(
        &self,
        changed_count: usize,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let tabs = [
            (
                InspectorTab::Files,
                "inspector-tab-files",
                lang.text("폴더", "Files"),
            ),
            (
                InspectorTab::Changes,
                "inspector-tab-changes",
                lang.text("변경", "Changes"),
            ),
            (
                InspectorTab::Browser,
                "inspector-tab-browser",
                lang.text("브라우저", "Browser"),
            ),
            (
                InspectorTab::Workbench,
                "inspector-tab-workbench",
                lang.text("Git · 터미널", "Git · Terminal"),
            ),
        ]
        .map(|(tab, id, label)| {
            let selected = self.active_tab == tab;
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .h(px(space::legacy::PX22))
                .px(px(space::S1U))
                .rounded(px(radius::SM))
                .overflow_hidden()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(space::S1U))
                .cursor_pointer()
                .text_size(px(type_scale::XS2))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .bg(if selected {
                    rgb(palette.s2)
                } else {
                    crate::theme::transparent()
                })
                .text_color(rgb(if selected { palette.fg } else { palette.fg3 }))
                .when(!selected, |button| {
                    button.hover(|style| style.bg(rgb(palette.s1)).text_color(rgb(palette.fg2)))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                .child(label)
                .when(
                    tab == InspectorTab::Changes && changed_count > 0,
                    |button| {
                        button.child(
                            div()
                                .flex_shrink_0()
                                .px(px(space::S1U))
                                .py(px(space::legacy::PX0_5))
                                .rounded_full()
                                .bg(palette.tint_bg(palette.needs))
                                .border_1()
                                .border_color(palette.tint_border(palette.needs))
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.needs))
                                .child(format_badge_count(changed_count)),
                        )
                    },
                )
        });
        div()
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .p(px(space::S0_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .children(tabs)
    }

    fn render_files_explorer(
        &mut self,
        window: &mut Window,
        palette: &'static ThemePalette,
        changed_files: &[ChangedFileSummary],
        tree_rows: Arc<Vec<TreeRow>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let query = self.filter_composer.text().to_string();
        let has_query = !query.trim().is_empty();
        let is_focused = self.focus_handle.is_focused(window);
        let filter_active = is_focused && self.file_filter_focused();
        let filter_caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            filter_active && window.is_window_active(),
            cx,
        );

        let search_box = div()
            .id("workspace-file-filter-box")
            .h(px(space::legacy::PX26))
            .flex_1()
            .min_w(px(dim::legacy::D80))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .px(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(if filter_active {
                palette.active_border()
            } else {
                rgba(palette.line2)
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_filter(window, cx);
                }),
            )
            .child(icon_svg(
                IconName::Search,
                12.0,
                Hsla::from(rgb(palette.fg4)),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(FileFilterHook {
                        pane: cx.entity().clone(),
                        palette,
                        placeholder: lang.text("파일 찾기", "Find files"),
                        text: query,
                        selected: self.filter_composer.selected_range(),
                        marked: self.filter_composer.marked_range(),
                        focused: filter_active,
                        caret_visible: filter_caret_visible,
                    }),
            )
            .when(has_query, |d| {
                d.child(
                    div()
                        .id("workspace-file-filter-clear")
                        .size(px(space::legacy::PX18))
                        .rounded(px(radius::legacy::R4))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.clear_filter(cx);
                            }),
                        )
                        .child(icon_svg(
                            IconName::Close,
                            11.0,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                )
            });

        let only_changed_active = self.only_changed;
        let follow_active = self.follow_changes;

        let toolbar = div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .border_b_1()
            .border_color(rgba(palette.line))
            .bg(rgb(palette.s1))
            .child(search_box)
            .child(
                div()
                    .id("workspace-only-changed-pill")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::PILL))
                    .cursor_pointer()
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if only_changed_active {
                        palette.tint_bg(palette.needs)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if only_changed_active {
                        palette.tint_border(palette.needs)
                    } else {
                        rgba(palette.line)
                    })
                    .text_color(if only_changed_active {
                        rgb(palette.needs)
                    } else {
                        rgb(palette.fg3)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.only_changed = !this.only_changed;
                        cx.notify();
                    }))
                    .child(lang.text("변경만", "Changed only")),
            )
            .child(
                div()
                    .id("workspace-follow-changes-pill")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::PILL))
                    .cursor_pointer()
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if follow_active {
                        palette.tint_bg(palette.done)
                    } else {
                        rgb(palette.s1)
                    })
                    .border_1()
                    .border_color(if follow_active {
                        palette.tint_border(palette.done)
                    } else {
                        rgba(palette.line)
                    })
                    .text_color(if follow_active {
                        rgb(palette.done)
                    } else {
                        rgb(palette.fg3)
                    })
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.follow_changes = !this.follow_changes;
                        cx.notify();
                    }))
                    .child(lang.text("따라가기", "Follow")),
            );

        let mut container = render_fill_column_clip().child(toolbar);

        if let Some(err) = &self.files_error {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            container = container.child(
                div()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        if !changed_files.is_empty() {
            container =
                container.child(self.render_changed_summary_card(palette, changed_files, cx));
        }

        let tree_count = tree_rows.len();

        if self.files_loading && self.file_list.is_none() && tree_count == 0 {
            return container.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("파일 목록 불러오는 중…", "Loading files…")),
            );
        }

        if tree_count == 0 {
            let empty_msg = if self.only_changed || has_query {
                lang.text("일치하는 파일이 없습니다", "No matching files")
            } else {
                lang.text("표시할 파일이 없습니다", "No files to show")
            };
            return container.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(space::S6U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(empty_msg),
            );
        }

        let highlighted = self.highlighted_tree_paths.clone();
        let tree_scroll_base = self.tree_scroll.0.borrow().base_handle.clone();
        let tree_area = div().flex_1().min_h_0().w_full().py(px(space::S1U)).child(
            uniform_list(
                "workspace-file-tree",
                tree_count,
                cx.processor(move |_this: &mut Self, range: Range<usize>, _window, cx| {
                    let mut items = Vec::with_capacity(range.len());
                    for ix in range {
                        let Some(row) = tree_rows.get(ix) else {
                            continue;
                        };
                        let is_highlighted = highlighted.contains(&row.path);
                        items.push(render_tree_row(ix, row, is_highlighted, palette, cx));
                    }
                    items
                }),
            )
            .track_scroll(self.tree_scroll.clone())
            .pb(px(space::S6U))
            .size_full(),
        );
        container.child(wrap_scroll_fade(tree_area, &tree_scroll_base, palette))
    }

    fn render_changed_summary_card(
        &self,
        palette: &'static ThemePalette,
        changed_files: &[ChangedFileSummary],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let total = changed_files.len();
        let extra = total.saturating_sub(4);
        let mut list = div().flex().flex_col().gap(px(space::S0_5U));

        for (ix, file) in changed_files.iter().take(4).enumerate() {
            let tone_hex = change_tone_hex(file.change, palette);
            let (dir, name) = split_file_path(&file.path);
            let open_target = resolve_changed_file_open_target(
                file.session_path.as_deref(),
                file.project_path.as_deref(),
                self.browser_project.is_some(),
            );
            let is_highlighted = self.highlighted_changed_paths.contains(&file.path);
            let badge_slot = div()
                .size(px(space::legacy::PX15))
                .flex_shrink_0()
                .rounded(px(radius::XS))
                .bg(palette.tint_bg(tone_hex))
                .border_1()
                .border_color(palette.tint_border(tone_hex))
                .flex()
                .items_center()
                .justify_center()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(tone_hex))
                .child(change_badge(file.change))
                .into_any_element();
            let size_label = if file.stats_measured {
                format!("+{} -{}", file.additions, file.deletions)
            } else {
                String::new()
            };
            let mut tile = nara_out_with_slots(
                NaraOutputTile {
                    name: name.to_string(),
                    creator: dir
                        .unwrap_or(lang.text("작업 공간", "Workspace"))
                        .to_string(),
                    size_label,
                    status_tag: None,
                    state: PartState::Done,
                },
                is_highlighted,
                Some(badge_slot),
                palette,
            )
            .id(("summary-changed-file", ix));
            if let Some(target) = open_target {
                tile = tile
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_file_with_target(target.clone(), cx);
                    }));
            }

            list = list.child(tile);
        }
        const SUMMARY_TILE_PROBE_KEYS: [&str; 4] = [
            "summary-changed-file[0]",
            "summary-changed-file[1]",
            "summary-changed-file[2]",
            "summary-changed-file[3]",
        ];
        let list = list.when_some(self.layout_probe.clone(), |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    for (ix, b) in children.iter().enumerate() {
                        if let Some(key) = SUMMARY_TILE_PROBE_KEYS.get(ix) {
                            map.insert(*key, *b);
                        }
                    }
                }
            })
        });

        let bounded_list = div()
            .w_full()
            .min_w(px(crate::theme::nara_layout::ZERO_PX))
            .max_h(px(dim::legacy::D140))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(render_block_scroll_viewport(
                "diff-summary-scroll",
                &self.summary_scroll,
                list,
            ));

        let mut card = div()
            .flex_shrink_0()
            .mx(px(space::S2_5U))
            .mt(px(space::S1_5U))
            .mb(px(space::S1U))
            .p(px(space::S1_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .px(px(space::S1U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(
                                lang.text("이 에이전트가 고친 파일", "Files this agent changed"),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(space::S1_5U))
                            .py(px(space::legacy::PX1))
                            .rounded_full()
                            .bg(palette.tint_bg(palette.needs))
                            .border_1()
                            .border_color(palette.tint_border(palette.needs))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.needs))
                            .child(format_badge_count(total)),
                    ),
            )
            .child(bounded_list);

        if extra > 0 {
            card = card.child(
                div()
                    .id("summary-see-all-changes")
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_tab(InspectorTab::Changes, cx);
                    }))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.running))
                    .child(lang_format!(
                        lang,
                        "+{extra}개 더 · 변경 탭에서 보기",
                        "+{extra} more · see Changes"
                    )),
            );
        }

        card
    }

    fn render_inspector_file_panel(
        &mut self,
        window: &Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let selected_path = self.selected_file_path.clone().unwrap_or_default();
        let is_md = is_markdown_path(&selected_path);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let back_button = div()
            .id("file-viewer-back")
            .flex_shrink_0()
            .px(px(space::S2U))
            .py(px(space::legacy::PX3))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.s3)))
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg2))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_file(cx);
            }))
            .child(lang.text("← 목록", "← List"));

        let mut viewer_body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden();

        if is_md {
            viewer_body = viewer_body.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .child(
                        render_sunk_toggle_group(palette)
                            .child(
                                div()
                                    .id("md-toggle-preview")
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::XS))
                                    .cursor_pointer()
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(if self.md_preview {
                                        rgb(palette.s2)
                                    } else {
                                        crate::theme::transparent()
                                    })
                                    .text_color(if self.md_preview {
                                        rgb(palette.fg)
                                    } else {
                                        rgb(palette.fg3)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_md_preview(true, cx);
                                    }))
                                    .child(lang.text("미리보기", "Preview")),
                            )
                            .child(
                                div()
                                    .id("md-toggle-code")
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::XS))
                                    .cursor_pointer()
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(if !self.md_preview {
                                        rgb(palette.s2)
                                    } else {
                                        crate::theme::transparent()
                                    })
                                    .text_color(if !self.md_preview {
                                        rgb(palette.fg)
                                    } else {
                                        rgb(palette.fg3)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_md_preview(false, cx);
                                    }))
                                    .child(lang.text("코드", "Code")),
                            ),
                    ),
            );
        }

        let view_state = inspector_file_view_state(
            &self.file_viewer_state.load_state,
            self.file_loading,
            self.loaded_file.is_some(),
            self.file_error.is_some(),
        );

        let header_trailing = back_button.into_any_element();

        if let Some(err) = &self.file_error {
            viewer_body = viewer_body.child(
                div()
                    .m(px(space::S3U))
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        } else if let Some((is_binary, is_empty, is_truncated)) = self
            .loaded_file
            .as_ref()
            .map(|file| (file.binary, file.content.is_empty(), file.truncated))
        {
            if is_binary {
                if let Some(file) = &self.loaded_file {
                    viewer_body = viewer_body.child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(space::S1_5U))
                            .px(px(space::S6U))
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child(lang.text("바이너리 파일", "Binary file")),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("{} ({} bytes)", file.path, file.size_bytes)),
                            ),
                    );
                }
            } else if is_empty {
                viewer_body = viewer_body.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(space::S6U))
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text("빈 파일입니다", "This file is empty")),
                );
            } else {
                if is_truncated {
                    viewer_body = viewer_body.child(
                        div()
                            .px(px(space::S3U))
                            .py(px(space::S1U))
                            .bg(palette.tint_bg(palette.needs))
                            .border_b_1()
                            .border_color(palette.tint_border(palette.needs))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.needs))
                            .child(lang.text(
                                "파일이 커서 앞부분만 표시합니다.",
                                "The file is large, so only the beginning is shown.",
                            )),
                    );
                }
                if is_md && self.md_preview {
                    if let Some(file) = &self.loaded_file {
                        let preview =
                            render_markdown_preview(&file.content, palette, &self.viewer_md_scroll);
                        viewer_body = viewer_body.child(wrap_scroll_fade(
                            preview,
                            &self.viewer_md_scroll,
                            palette,
                        ));
                    }
                } else {
                    let analysis_enabled = self
                        .is_capability_available(desk_protocol::CapabilityId::LspManager)
                        && self.analysis_enabled();
                    if analysis_enabled {
                        viewer_body = viewer_body.child(
                            div()
                                .flex_shrink_0()
                                .when_some(self.layout_probe.clone(), |el, probe| {
                                    el.on_children_prepainted(move |children, _, _| {
                                        if let Some(bounds) = children.first()
                                            && let Ok(mut map) = probe.lock()
                                        {
                                            map.insert("lsp-panel", *bounds);
                                        }
                                    })
                                })
                                .child(self.render_analysis(palette, window, cx)),
                        );
                    }
                    let lines = self.cached_viewer_lines();
                    let line_count = lines.len();
                    let use_project_code_find = self.file_viewer_state.load_state
                        == crate::ui_components::file_viewer::FileViewerLoadState::Ready
                        && self.file_viewer_state.meta.as_ref().is_some_and(|m| {
                            m.viewer_kind == desk_protocol::file_viewer::ViewerKind::Code
                                && !crate::ui_components::file_viewer::is_executable_file(m)
                                && m.previewable
                                && self
                                    .loaded_file
                                    .as_ref()
                                    .is_some_and(|f| f.path == m.path && !f.binary)
                        });
                    let (find_matches, active_find_line) = if use_project_code_find
                        && !self.file_viewer_state.find_query.trim().is_empty()
                    {
                        let text = self.file_viewer_state.text_content.as_deref().unwrap_or("");
                        let matches = crate::ui_components::file_viewer::find_line_matches(
                            text,
                            &self.file_viewer_state.find_query,
                        );
                        let active = (!matches.is_empty()).then(|| {
                            matches[self.file_viewer_state.find_match_idx % matches.len()]
                        });
                        (Arc::new(matches), active)
                    } else {
                        (Arc::new(Vec::new()), None)
                    };
                    if let Some(active_line) = active_find_line
                        && line_count > 0
                    {
                        let key = (
                            self.file_viewer_state.find_epoch,
                            self.file_viewer_state.find_query.clone(),
                            self.file_viewer_state.find_match_idx,
                        );
                        if self.last_viewer_find_scroll.as_ref() != Some(&key) {
                            self.last_viewer_find_scroll = Some(key);
                            let target_ix = active_line.saturating_sub(1).min(line_count - 1);
                            self.viewer_lines_scroll
                                .scroll_to_item_strict(target_ix, ScrollStrategy::Center);
                        }
                    } else {
                        self.last_viewer_find_scroll = None;
                    }
                    let viewer_scroll_base =
                        self.viewer_lines_scroll.0.borrow().base_handle.clone();
                    let lines_area =
                        div().flex_1().min_h_0().w_full().child(
                            uniform_list(
                                "file-viewer-lines",
                                line_count,
                                cx.processor(
                                    move |_this: &mut Self, range: Range<usize>, _window, cx| {
                                        let mut out = Vec::with_capacity(range.len());
                                        for ix in range {
                                            let Some(line) = lines.get(ix) else {
                                                continue;
                                            };
                                            let line_no = ix + 1;
                                            let is_active = active_find_line == Some(line_no);
                                            let is_match = !is_active
                                                && find_matches.binary_search(&line_no).is_ok();
                                            out.push(
                                                render_code_line_row(
                                                    ix,
                                                    line.clone(),
                                                    palette,
                                                    is_active,
                                                    is_match,
                                                )
                                                    .when(analysis_enabled, |row| {
                                                        row.cursor_pointer()
                                                            .hover(|s| s.bg(rgb(palette.s2)))
                                                            .on_click(cx.listener(
                                                                move |pane, _, window, cx| {
                                                                    pane.select_analysis_row(ix);
                                                                    pane.focus_filter(window, cx);
                                                                },
                                                            ))
                                                    }),
                                            );
                                        }
                                        out
                                    },
                                ),
                            )
                            .track_scroll(self.viewer_lines_scroll.clone())
                            .pb(px(space::legacy::PX36))
                            .size_full(),
                        );
                    viewer_body = viewer_body.child(wrap_scroll_fade(
                        lines_area,
                        &viewer_scroll_base,
                        palette,
                    ));
                }
            }
        }

        let fv_tx = self.on_file_viewer_action.clone();
        let fv_tab = fv_tx.clone();
        let fv_approve = fv_tx.clone();
        let fv_open_lb = fv_tx.clone();
        let fv_expand = fv_tx.clone();
        let fv_copy = fv_tx.clone();
        let fv_export = fv_tx.clone();
        let fv_ql = fv_tx.clone();
        let fv_page_tbl = fv_tx.clone();
        let fv_page_code = fv_tx.clone();
        let fv_find_change = fv_tx.clone();
        let fv_find_step = fv_tx.clone();
        let fv_find_step_bar = fv_tx.clone();
        let fv_retry = fv_tx.clone();
        let fv_close = fv_tx.clone();
        let fv_epoch = self.file_viewer_state.find_epoch;
        let fv_query = self.file_viewer_state.find_query.clone();
        self.file_viewer_find_input.update(cx, |input, _| {
            input.sync_state(
                fv_epoch,
                &fv_query,
                palette,
                self.display_lang,
                Arc::new(move |epoch, query| {
                    if let Some(cb) = &fv_find_change {
                        cb(crate::backend::BackendMsg::FileViewerFindChanged { epoch, query });
                    }
                }),
                Arc::new(move |epoch, delta| {
                    if let Some(cb) = &fv_find_step {
                        cb(crate::backend::BackendMsg::FileViewerFindStep { epoch, delta });
                    }
                }),
            );
        });
        let fallback_body = match &self.file_viewer_state.load_state {
            crate::ui_components::file_viewer::FileViewerLoadState::Idle => {
                Some(viewer_body.into_any_element())
            }
            crate::ui_components::file_viewer::FileViewerLoadState::Ready => self
                .file_viewer_state
                .meta
                .as_ref()
                .filter(|m| {
                    m.viewer_kind == desk_protocol::file_viewer::ViewerKind::Code
                        && !crate::ui_components::file_viewer::is_executable_file(m)
                        && m.previewable
                })
                .filter(|m| {
                    self.loaded_file
                        .as_ref()
                        .is_some_and(|f| f.path == m.path && !f.binary)
                })
                .map(|_| viewer_body.into_any_element()),
            _ => None,
        };
        let mounted_viewer = crate::ui_components::file_viewer::render_file_viewer(
            &self.file_viewer_state,
            palette,
            self.display_lang,
            &self.file_viewer_scroll,
            Some(self.file_viewer_find_input.clone().into_any_element()),
            crate::ui_components::file_viewer::FileViewerCallbacks {
                on_select_tab: Arc::new(move |tab| {
                    if let Some(cb) = &fv_tab {
                        cb(crate::backend::BackendMsg::FileViewerSelectTab(tab));
                    }
                }),
                on_approve_executable: Arc::new(move |project_id, path, etag| {
                    if let Some(cb) = &fv_approve {
                        cb(crate::backend::BackendMsg::FileViewerApproveExecutable {
                            project_id,
                            path,
                            etag,
                        });
                    }
                }),
                on_open_lightbox: Arc::new(move || {
                    if let Some(cb) = &fv_open_lb {
                        cb(crate::backend::BackendMsg::FileViewerOpenActiveLightbox);
                    }
                }),
                on_toggle_expand: Arc::new(move || {
                    if let Some(cb) = &fv_expand {
                        cb(crate::backend::BackendMsg::FileViewerToggleExpand);
                    }
                }),
                on_copy: Arc::new(move || {
                    if let Some(cb) = &fv_copy {
                        cb(crate::backend::BackendMsg::FileViewerCopy);
                    }
                }),
                on_export: Arc::new(move || {
                    if let Some(cb) = &fv_export {
                        cb(crate::backend::BackendMsg::FileViewerExport);
                    }
                }),
                on_quicklook: Arc::new(move || {
                    if let Some(cb) = &fv_ql {
                        cb(crate::backend::BackendMsg::FileViewerQuickLook);
                    }
                }),
                on_page_table: Arc::new(move |page| {
                    if let Some(cb) = &fv_page_tbl {
                        cb(crate::backend::BackendMsg::FileViewerPageTable(page));
                    }
                }),
                on_page_code: Arc::new(move |page| {
                    if let Some(cb) = &fv_page_code {
                        cb(crate::backend::BackendMsg::FileViewerPageCode(page));
                    }
                }),
                on_find_step: Arc::new(move |epoch, delta| {
                    if let Some(cb) = &fv_find_step_bar {
                        cb(crate::backend::BackendMsg::FileViewerFindStep { epoch, delta });
                    }
                }),
                on_retry: Arc::new(move || {
                    if let Some(cb) = &fv_retry {
                        cb(crate::backend::BackendMsg::FileViewerRetry);
                    }
                }),
                on_close: Arc::new(move || {
                    if let Some(cb) = &fv_close {
                        cb(crate::backend::BackendMsg::FileViewerClose);
                    }
                }),
            },
            fallback_body,
            |text, palette, scroll| {
                render_markdown_preview(text, palette, scroll).into_any_element()
            },
        );

        render_fill_column_clip().child(
            nara_view_with_slots(
                selected_path,
                view_state,
                self.display_lang,
                false,
                Some(header_trailing),
                mounted_viewer.into_any_element(),
                palette,
            )
            .flex_1()
            .min_h_0()
            .overflow_hidden(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_changes_tab(
        &mut self,
        window: &mut Window,
        palette: &'static ThemePalette,
        active_bg: Rgba,
        active_fg: Rgba,
        file_count: usize,
        row_count: usize,
        split_row_count: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let selected_file = self.selected_file_index;
        let query = self.changes_filter_composer.text().to_string();
        let has_query = !query.trim().is_empty();
        let is_focused = self.focus_handle.is_focused(window);
        let filter_active =
            is_focused && self.input_focused() && self.active_tab == InspectorTab::Changes;
        let filter_caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            filter_active && window.is_window_active(),
            cx,
        );

        let segment_btn = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S1_5U))
                .py(px(space::legacy::PX1_5))
                .rounded(px(radius::XS))
                .cursor_pointer()
                .text_size(px(type_scale::XS3))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .bg(if active {
                    active_bg
                } else {
                    crate::theme::transparent()
                })
                .text_color(if active { active_fg } else { rgb(palette.fg3) })
                .hover(|s| {
                    if active {
                        s
                    } else {
                        s.bg(rgb(palette.s2)).text_color(rgb(palette.fg))
                    }
                })
                .child(label)
        };

        let picker_button = {
            let selected_entry = self.files.get(selected_file).or_else(|| self.files.first());
            let mut btn = div()
                .id("diff-file-picker-btn")
                .flex_1()
                .min_w(px(space::S9U))
                .h(px(space::legacy::PX22))
                .px(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(if self.file_picker_open {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .border_1()
                .border_color(if self.file_picker_open {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S1U))
                .overflow_hidden()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.s3)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_file_picker(cx);
                }));

            if let Some(file) = selected_entry {
                let tone_hex = change_tone_hex(file.change, palette);
                let (_, name) = split_file_path(&file.path);
                let display_idx = selected_file.min(file_count.saturating_sub(1)) + 1;
                btn = btn
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .overflow_hidden()
                            .child(
                                div()
                                    .size(px(space::S3_5U))
                                    .flex_shrink_0()
                                    .rounded(px(radius::XS))
                                    .bg(palette.tint_bg(tone_hex))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(tone_hex))
                                    .child(change_badge(file.change)),
                            )
                            .child(
                                div()
                                    .min_w(px(space::legacy::PX36))
                                    .flex_1()
                                    .truncate()
                                    .whitespace_nowrap()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .child(name.to_string()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("{display_idx}/{file_count}")),
                            )
                            .child(icon_svg(
                                if self.file_picker_open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                },
                                10.0,
                                Hsla::from(rgb(palette.fg3)),
                            )),
                    );
            } else {
                btn = btn
                    .child(
                        div()
                            .min_w(px(space::legacy::PX36))
                            .flex_1()
                            .truncate()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("변경 파일 없음", "No changed files")),
                    )
                    .child(icon_svg(
                        IconName::ChevronRight,
                        10.0,
                        Hsla::from(rgb(palette.fg4)),
                    ));
            }
            btn
        };

        let scope_switch = render_sunk_toggle_group(palette)
            .child(
                segment_btn(
                    "scope-session",
                    lang.text("세션", "Session"),
                    self.scope == DiffScopeChoice::Session,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.switch_scope(DiffScopeChoice::Session, None, cx);
                })),
            )
            .child(
                segment_btn(
                    "scope-uncommitted",
                    lang.text("미커밋", "Uncommitted"),
                    self.scope == DiffScopeChoice::Uncommitted,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.switch_scope(DiffScopeChoice::Uncommitted, None, cx);
                })),
            );

        let mode_switch = render_sunk_toggle_group(palette)
            .child(
                segment_btn(
                    "diff-mode-unified",
                    lang.text("통합", "Unified"),
                    self.diff_view_mode == DiffViewMode::Unified,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_diff_view_mode(DiffViewMode::Unified, cx);
                })),
            )
            .child(
                segment_btn(
                    "diff-mode-split",
                    lang.text("분할", "Split"),
                    self.diff_view_mode == DiffViewMode::Split,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_diff_view_mode(DiffViewMode::Split, cx);
                })),
            );

        let files_toolbar = build_files_toolbar_bar(palette)
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("diff-toolbar-picker", b);
                        }
                        if let Some(b) = children.last().copied() {
                            map.insert("diff-toolbar-mode", b);
                        }
                    }
                })
            })
            .child(picker_button)
            .child(scope_switch)
            .child(mode_switch);

        let mut root = render_fill_column_clip().child(files_toolbar);
        let restore_btn = self.render_restore_action_button(palette, cx);

        if !self.turns.is_empty() {
            let mut turn_pills = div()
                .when_some(self.layout_probe.clone(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock()
                            && let Some(first) = children.first().copied()
                        {
                            map.insert("diff-turn-bar-pill-0", first);
                        }
                        if let Ok(mut map) = probe.lock()
                            && let Some(last) = children.last().copied()
                        {
                            map.insert("diff-turn-bar-pill-last", last);
                        }
                    })
                })
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .overflow_hidden();
            for turn in &self.turns {
                let tid = turn.id.clone();
                let active =
                    is_turn_pill_active(self.scope, self.selected_turn_id.as_deref(), tid.as_str());
                turn_pills = turn_pills.child(
                    div()
                        .id(("diff-turn", turn.index as usize))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S1_5U))
                        .py(px(space::legacy::PX1))
                        .rounded(px(radius::PILL))
                        .cursor_pointer()
                        .text_size(px(type_scale::XS3))
                        .bg(if active { active_bg } else { rgb(palette.s2) })
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(if active { active_fg } else { rgb(palette.fg3) })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.switch_scope(DiffScopeChoice::Turn, Some(tid.clone()), cx);
                        }))
                        .child(turn.label.clone()),
                );
            }
            let turn_bar = div()
                .flex_shrink_0()
                .w_full()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .h(px(diff_layout::COMPACT_ROW_HEIGHT_PX))
                .px(px(space::S2_5U))
                .bg(rgb(palette.s1))
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .overflow_hidden()
                .child(turn_pills)
                .child(restore_btn);
            root = root.child(turn_bar);
        } else if file_count > 0 {
            let hint_bar = div()
                .flex_shrink_0()
                .w_full()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .h(px(diff_layout::COMPACT_ROW_HEIGHT_PX))
                .px(px(space::S2_5U))
                .bg(rgb(palette.s1))
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(self.display_lang.text(
                            "줄을 클릭해 리뷰 의견을 남기세요",
                            "Click a line to add a review comment",
                        )),
                )
                .child(restore_btn);
            root = root.child(hint_bar);
        }

        if let Some(notice) = self.restore.notice.clone() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            let is_error = notice.is_error();
            let lang = self.display_lang;
            root = root.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .bg(if is_error {
                        danger_bg
                    } else {
                        palette.tint_bg(palette.done)
                    })
                    .border_b_1()
                    .border_color(if is_error {
                        danger_border
                    } else {
                        palette.tint_border(palette.done)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS3))
                            .text_color(if is_error {
                                danger_fg
                            } else {
                                rgb(palette.done)
                            })
                            .child(notice.text(lang)),
                    )
                    .child(
                        div()
                            .id("diff-restore-notice-dismiss")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.restore.notice = None;
                                cx.notify();
                            }))
                            .child(icon_svg(
                                IconName::Close,
                                10.0,
                                Hsla::from(rgb(palette.fg3)),
                            )),
                    ),
            );
        }

        if let Some(review_bar) = self.render_review_bar(palette, cx) {
            root = root.child(review_bar);
        }
        if let Some(editor) = self.render_review_editor(window, palette, cx) {
            root = root.child(editor);
        }

        if self.loading && row_count == 0 {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(space::S2U))
                    .px(px(space::S6U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("변경 내역 불러오는 중…", "Loading changes…")),
                    ),
            );
        }

        if file_count == 0 {
            return root.child(render_empty_diff(palette, lang));
        }

        if self.file_picker_open {
            let filtered_indices: Vec<usize> = filter_diff_files(&self.files, &query)
                .into_iter()
                .map(|(ix, _)| ix)
                .collect();
            let filtered_count = filtered_indices.len();
            let picker_list_height = ((filtered_count.min(6) as f32) * 26.0).max(26.0);

            let quick_filter_box = div()
                .id("diff-changes-filter-box")
                .h(px(diff_layout::COMPACT_ROW_HEIGHT_PX))
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .px(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(if filter_active {
                    palette.active_border()
                } else {
                    rgba(palette.line2)
                })
                .cursor_text()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.focus_filter(window, cx);
                    }),
                )
                .child(icon_svg(
                    IconName::Search,
                    12.0,
                    Hsla::from(rgb(palette.fg4)),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(FileFilterHook {
                            pane: cx.entity().clone(),
                            palette,
                            placeholder: lang.text("변경 파일 필터…", "Filter changed files…"),
                            text: query,
                            selected: self.changes_filter_composer.selected_range(),
                            marked: self.changes_filter_composer.marked_range(),
                            focused: filter_active,
                            caret_visible: filter_caret_visible,
                        }),
                )
                .when(has_query, |d| {
                    d.child(
                        div()
                            .id("diff-changes-filter-clear")
                            .size(px(component_size::ICON_MD))
                            .rounded(px(radius::legacy::R4))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.clear_filter(cx);
                                }),
                            )
                            .child(icon_svg(
                                IconName::Close,
                                10.0,
                                Hsla::from(rgb(palette.fg3)),
                            )),
                    )
                });

            let mut drawer = div()
                .flex_shrink_0()
                .w_full()
                .bg(rgb(palette.s1))
                .border_b_1()
                .border_color(rgba(palette.line2))
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(space::S2_5U))
                        .py(px(space::S1U))
                        .border_b_1()
                        .border_color(rgba(palette.line))
                        .child(quick_filter_box),
                );

            if filtered_count == 0 {
                drawer = drawer.child(
                    div()
                        .h(px(space::legacy::PX30))
                        .px(px(space::S3U))
                        .flex()
                        .items_center()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(
                            lang.text("일치하는 변경 파일이 없습니다", "No matching changed files"),
                        ),
                );
            } else {
                drawer = drawer.child(
                    div().h(px(picker_list_height)).w_full().child(
                        uniform_list(
                            "diff-files-list",
                            filtered_count,
                            cx.processor(
                                move |this: &mut Self, range: Range<usize>, _window, cx| {
                                    let mut items = Vec::with_capacity(range.len());
                                    for row_ix in range {
                                        let Some(&orig_ix) = filtered_indices.get(row_ix) else {
                                            continue;
                                        };
                                        let Some(file) = this.files.get(orig_ix) else {
                                            continue;
                                        };
                                        items.push(render_file_row(
                                            row_ix,
                                            orig_ix,
                                            file,
                                            orig_ix == selected_file,
                                            palette,
                                            cx,
                                        ));
                                    }
                                    items
                                },
                            ),
                        )
                        .track_scroll(self.files_scroll.clone())
                        .size_full(),
                    ),
                );
            }

            root = root.child(drawer);
        }

        let restore_enabled =
            restore::evaluate_restore_eligibility(&self.restore_context()).is_ok();
        let commentable = !self.session_archived && !self.session_read_only;
        let scope_key = diff_review::diff_scope_key(self.scope, self.selected_turn_id.as_deref());
        let lang = self.display_lang;

        let viewport = match self.diff_view_mode {
            DiffViewMode::Unified => uniform_list(
                "diff-lines-list",
                row_count,
                cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
                    let mut items = Vec::with_capacity(range.len());
                    let ctx = DiffRowRenderCtx {
                        scope_key: &scope_key,
                        commentable,
                        restore_enabled,
                        lang,
                        palette,
                    };
                    for ix in range {
                        let Some(row) = this.rows.get(ix) else {
                            continue;
                        };
                        items.push(render_virtual_row(
                            ix,
                            row,
                            this,
                            &ctx,
                            cx,
                            this.display_lang,
                        ));
                    }
                    items
                }),
            )
            .track_scroll(self.lines_scroll.clone())
            .pb(px(space::legacy::PX28))
            .size_full(),
            DiffViewMode::Split => uniform_list(
                "diff-split-lines-list",
                split_row_count,
                cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
                    let mut items = Vec::with_capacity(range.len());
                    let ctx = DiffRowRenderCtx {
                        scope_key: &scope_key,
                        commentable,
                        restore_enabled,
                        lang,
                        palette,
                    };
                    for ix in range {
                        let Some(row) = this.split_rows.get(ix) else {
                            continue;
                        };
                        items.push(render_split_row(ix, row, this, &ctx, cx, this.display_lang));
                    }
                    items
                }),
            )
            .track_scroll(self.lines_scroll.clone())
            .pb(px(space::legacy::PX28))
            .size_full(),
        };

        let lines_scroll_base = self.lines_scroll.0.borrow().base_handle.clone();
        let viewport_area = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(viewport);
        root.child(wrap_scroll_fade(viewport_area, &lines_scroll_base, palette))
    }
}

fn read_scroll_handle_metrics(handle: &ScrollHandle, viewport_height: f32) -> (f32, f32) {
    let vp = viewport_height.max(0.0);
    let offset_y = (-f32::from(handle.offset().y)).max(0.0);
    let max_scroll = f32::from(handle.max_offset().height).max(0.0);
    (offset_y, vp + max_scroll)
}

fn wrap_scroll_fade(
    content: impl IntoElement,
    handle: &ScrollHandle,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let (offset_y, content_height) = read_scroll_handle_metrics(handle, 1.0);
    let fade_edges = crate::theme::nara_layout::scroll_fade_edges(offset_y, content_height, 1.0);
    let mut container = div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(content);
    for overlay in crate::ui_components::nara::render_scroll_fade_overlay(fade_edges, palette) {
        container = container.child(overlay);
    }
    container
}

fn render_tree_row(
    ix: usize,
    row: &TreeRow,
    is_highlighted: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<DiffPane>,
) -> gpui::Div {
    let indent_px = 8.0 + (row.depth as f32) * 14.0;
    let path_for_click = row.path.clone();
    let is_dir = row.is_dir;

    let mut inner = div()
        .id(("workspace-tree-row", ix))
        .h_full()
        .w_full()
        .pl(px(indent_px))
        .pr(px(space::S2U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .bg(if is_highlighted {
            palette.tint_bg(palette.needs)
        } else {
            crate::theme::transparent()
        });
    if is_dir || row.openable {
        inner = inner
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.s2)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if is_dir {
                    this.toggle_dir(&path_for_click, cx);
                } else {
                    this.open_file(path_for_click.clone(), cx);
                }
            }));
    }

    if row.is_dir {
        inner = inner
            .child(icon_svg(
                if row.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                11.0,
                Hsla::from(rgb(palette.fg3)),
            ))
            .child(icon_svg(
                IconName::Folder,
                13.0,
                Hsla::from(rgb(if row.dirty {
                    palette.needs
                } else {
                    palette.fg3
                })),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .child(row.name.clone()),
            )
            .when(row.dirty, |d| {
                d.child(
                    div()
                        .size(px(space::S1_5U))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(palette.needs)),
                )
            });
    } else {
        inner = inner
            .child(div().w(px(space::legacy::PX11)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(type_scale::XS2))
                    .text_color(if row.dirty {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .child(row.name.clone()),
            )
            .when_some(row.change, |d, ch| {
                let tone_hex = change_tone_hex(ch, palette);
                d.child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::S1U))
                        .rounded(px(radius::XS))
                        .bg(palette.tint_bg(tone_hex))
                        .border_1()
                        .border_color(palette.tint_border(tone_hex))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(tone_hex))
                        .child(change_badge(ch)),
                )
            });
    }

    div()
        .h(px(diff_layout::TOOLBAR_ROW_HEIGHT_PX))
        .w_full()
        .px(px(space::S1U))
        .child(inner)
}

fn render_code_line_row(
    ix: usize,
    line: SharedString,
    palette: &'static ThemePalette,
    is_active: bool,
    is_match: bool,
) -> gpui::Stateful<gpui::Div> {
    let mut row = div()
        .id(("viewer-line", ix))
        .h(px(code_view::ROW_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::legacy::T12));
    if is_active {
        row = row
            .bg(palette.tint_bg(palette.needs))
            .border_l(px(border::FOCUS))
            .border_color(palette.tint_border(palette.needs));
    } else if is_match {
        row = row.bg(rgb(palette.s2));
    }
    row.child(
        div()
            .w(px(code_view::GUTTER_WIDTH))
            .flex_shrink_0()
            .h_full()
            .pr(px(space::S2U))
            .flex()
            .items_center()
            .justify_end()
            .border_r_1()
            .border_color(rgba(palette.line))
            .bg(if is_active {
                palette.tint_bg(palette.needs)
            } else {
                rgb(palette.s1)
            })
            .text_color(if is_active {
                rgb(palette.needs)
            } else if is_match {
                rgb(palette.fg2)
            } else {
                rgb(palette.fg4)
            })
            .child(format!("{}", ix + 1)),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .pl(px(space::S2_5U))
            .pr(px(space::S2U))
            .text_color(if is_active || is_match {
                rgb(palette.fg)
            } else {
                rgb(palette.fg2)
            })
            .whitespace_nowrap()
            .child(line),
    )
}

pub(crate) fn render_markdown_preview(
    content: &str,
    palette: &'static ThemePalette,
    scroll_handle: &ScrollHandle,
) -> gpui::Stateful<gpui::Div> {
    let blocks = parse_message_blocks(content);
    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .p(px(space::S3U))
        .pb(px(space::legacy::PX36));
    let code_bg = palette.inline_code_bg();

    for (b_ix, block) in blocks.into_iter().enumerate() {
        match block {
            MessageBlock::Prose(prose) | MessageBlock::A2UiSentinel { raw: prose, .. } => {
                for (l_ix, line) in prose.lines().enumerate() {
                    let trimmed = line.trim_start();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(h3) = trimmed.strip_prefix("### ") {
                        body = body.child(
                            div()
                                .id(("md-h3", b_ix * 1000 + l_ix))
                                .text_size(px(type_scale::legacy::T13_5))
                                .line_height(px(type_scale::legacy::LH_20))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(render_inline_markdown(
                                    h3,
                                    palette,
                                    rgb(palette.fg),
                                    code_bg,
                                )),
                        );
                    } else if let Some(h2) = trimmed.strip_prefix("## ") {
                        body = body.child(
                            div()
                                .id(("md-h2", b_ix * 1000 + l_ix))
                                .pt(px(space::S1U))
                                .text_size(px(type_scale::legacy::T15))
                                .line_height(px(type_scale::LH_BODY))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(render_inline_markdown(
                                    h2,
                                    palette,
                                    rgb(palette.fg),
                                    code_bg,
                                )),
                        );
                    } else if let Some(h1) = trimmed.strip_prefix("# ") {
                        body = body.child(
                            div()
                                .id(("md-h1", b_ix * 1000 + l_ix))
                                .pt(px(space::S1U))
                                .pb(px(space::S1U))
                                .border_b_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T16_5))
                                .line_height(px(type_scale::legacy::LH_24))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(render_inline_markdown(
                                    h1,
                                    palette,
                                    rgb(palette.fg),
                                    code_bg,
                                )),
                        );
                    } else if let Some(quote) = trimmed.strip_prefix("> ") {
                        body = body.child(
                            div()
                                .pl(px(space::S2_5U))
                                .border_l(px(border::THICK))
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T13))
                                .line_height(px(type_scale::legacy::LH_20))
                                .text_color(rgb(palette.fg3))
                                .child(render_inline_markdown(
                                    quote,
                                    palette,
                                    rgb(palette.fg3),
                                    code_bg,
                                )),
                        );
                    } else if let Some(item) = trimmed
                        .strip_prefix("- ")
                        .or_else(|| trimmed.strip_prefix("* "))
                    {
                        body = body.child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(space::S1_5U))
                                .pl(px(space::S1U))
                                .text_size(px(type_scale::legacy::T13))
                                .line_height(px(type_scale::legacy::LH_20))
                                .text_color(rgb(palette.fg2))
                                .child(div().text_color(rgb(palette.fg4)).child("•"))
                                .child(div().flex_1().min_w_0().child(render_inline_markdown(
                                    item,
                                    palette,
                                    rgb(palette.fg2),
                                    code_bg,
                                ))),
                        );
                    } else {
                        body = body.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T13))
                                .line_height(px(type_scale::legacy::LH_20))
                                .text_color(rgb(palette.fg2))
                                .child(render_inline_markdown(
                                    line,
                                    palette,
                                    rgb(palette.fg2),
                                    code_bg,
                                )),
                        );
                    }
                }
            }
            MessageBlock::Heading { level, text } => {
                let md_style = crate::thread_pane::MarkdownBlockStyle {
                    palette,
                    base_color: rgb(palette.fg2),
                    code_bg,
                    text_size_px: 13.0,
                    line_height_px: 20.0,
                };
                body = body.child(crate::thread_pane::render_markdown_heading_block(
                    level, &text, md_style, None,
                ));
            }
            MessageBlock::BulletList { ordered, items } => {
                let md_style = crate::thread_pane::MarkdownBlockStyle {
                    palette,
                    base_color: rgb(palette.fg2),
                    code_bg,
                    text_size_px: 13.0,
                    line_height_px: 20.0,
                };
                body = body.child(crate::thread_pane::render_markdown_list_block(
                    ordered, &items, md_style, None,
                ));
            }
            MessageBlock::Blockquote(quote) => {
                let md_style = crate::thread_pane::MarkdownBlockStyle {
                    palette,
                    base_color: rgb(palette.fg2),
                    code_bg,
                    text_size_px: 13.0,
                    line_height_px: 20.0,
                };
                body = body.child(crate::thread_pane::render_markdown_blockquote_block(
                    &quote, md_style, None,
                ));
            }
            MessageBlock::Table { headers, rows } => {
                let md_style = crate::thread_pane::MarkdownBlockStyle {
                    palette,
                    base_color: rgb(palette.fg2),
                    code_bg,
                    text_size_px: 13.0,
                    line_height_px: 20.0,
                };
                body = body.child(crate::thread_pane::render_markdown_table_block(
                    ("diff-md-table", b_ix),
                    &headers,
                    &rows,
                    md_style,
                    None,
                ));
            }
            MessageBlock::Code { lang, content, .. } => {
                body = body.child(
                    div()
                        .w_full()
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .overflow_hidden()
                        .when_some(lang, |d, l| {
                            d.child(
                                div()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1U))
                                    .border_b_1()
                                    .border_color(rgba(palette.line))
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg4))
                                    .child(l),
                            )
                        })
                        .child(
                            div()
                                .p(px(space::S2_5U))
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::legacy::T12))
                                .line_height(px(type_scale::LH_UI))
                                .text_color(rgb(palette.fg2))
                                .child(content),
                        ),
                );
            }
        }
    }

    div()
        .id("file-viewer-md-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .block()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(body)
}

fn render_empty_diff(palette: &'static ThemePalette, lang: NaraDisplayLang) -> gpui::Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(space::S2U))
        .px(px(space::S6U))
        .child(
            div()
                .size(px(space::legacy::PX36))
                .rounded_full()
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_center()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::BODY))
                .text_color(rgb(palette.fg4))
                .child("±"),
        )
        .child(
            div()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(lang.text("변경된 파일이 없습니다", "No files changed")),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child(lang.text(
                    "에이전트가 파일을 수정하거나 체크포인트가 생성되면 여기에 표시됩니다.",
                    "Changes appear here when an agent edits files or a checkpoint is created.",
                )),
        )
}

fn build_pr_header_bar() -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .h(px(component_size::CONTROL_SM))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S1_5U))
        .overflow_hidden()
}

fn build_files_toolbar_bar(palette: &'static ThemePalette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .h(px(space::legacy::PX30))
        .px(px(space::S2_5U))
        .bg(rgb(palette.s1))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .overflow_hidden()
}

fn build_bottom_status_strip_bar(palette: &'static ThemePalette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .h(px(diff_layout::COMPACT_ROW_HEIGHT_PX))
        .px(px(space::S2_5U))
        .bg(rgb(palette.s1))
        .border_t_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .overflow_hidden()
}

fn render_file_row(
    row_ix: usize,
    orig_ix: usize,
    file: &DiffFileEntry,
    is_sel: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<DiffPane>,
) -> gpui::Div {
    let tone_hex = change_tone_hex(file.change, palette);
    let (dir, name) = split_file_path(&file.path);

    div()
        .h(px(space::legacy::PX26))
        .w_full()
        .px(px(space::S1U))
        .py(px(space::legacy::PX1))
        .border_b_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .id(("diff-file", row_ix))
                .h_full()
                .w_full()
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .px(px(space::S2U))
                .text_size(px(type_scale::legacy::T12))
                .cursor_pointer()
                .bg(if is_sel {
                    rgb(palette.s2)
                } else {
                    crate::theme::transparent()
                })
                .hover(|s| s.bg(rgb(palette.s2)))
                .active(|s| s.bg(rgb(palette.s3)))
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.select_file_from_picker(orig_ix, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .overflow_hidden()
                        .child(
                            div()
                                .size(px(component_size::ICON_MD))
                                .flex_shrink_0()
                                .rounded(px(radius::legacy::R4))
                                .bg(palette.tint_bg(tone_hex))
                                .border_1()
                                .border_color(palette.tint_border(tone_hex))
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(tone_hex))
                                .child(change_badge(file.change)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(space::S1U))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .min_w(px(space::legacy::PX56))
                                        .max_w_full()
                                        .truncate()
                                        .font_weight(if is_sel {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(rgb(palette.fg))
                                        .child(name.to_string()),
                                )
                                .when_some(dir, |d, dir_path| {
                                    d.child(
                                        div()
                                            .min_w_0()
                                            .flex_shrink()
                                            .truncate()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_color(rgb(palette.fg4))
                                            .child(dir_path.to_string()),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .font_family(MONO_FONT_FAMILY)
                        .child(
                            div()
                                .text_color(rgb(palette.diff_add))
                                .child(format!("+{}", file.additions)),
                        )
                        .child(
                            div()
                                .text_color(rgb(palette.diff_del))
                                .child(format!("−{}", file.deletions)),
                        ),
                ),
        )
}

struct DiffHeaderRowMeta<'a> {
    id_prefix: &'static str,
    ix: usize,
    path: &'a str,
    previous_path: Option<&'a str>,
    change: DiffChange,
    additions: u64,
    deletions: u64,
}

fn render_diff_file_header_row(
    meta: DiffHeaderRowMeta<'_>,
    file_index: usize,
    restore_enabled: bool,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    cx: &mut Context<DiffPane>,
) -> gpui::Stateful<gpui::Div> {
    let tone_hex = change_tone_hex(meta.change, palette);
    let display_path = match meta.previous_path {
        Some(prev) => format!("{prev} → {}", meta.path),
        None => meta.path.to_string(),
    };
    div()
        .id((meta.id_prefix, meta.ix))
        .h(px(space::legacy::PX22))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .px(px(space::S2_5U))
        .bg(rgb(palette.s1))
        .border_t_1()
        .border_b_1()
        .border_color(rgba(palette.line2))
        .text_size(px(type_scale::legacy::T12))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .overflow_hidden()
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(MONO_FONT_FAMILY)
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(tone_hex))
                        .child(change_badge(meta.change)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(MONO_FONT_FAMILY)
                        .text_color(rgb(palette.fg))
                        .child(display_path),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .font_family(MONO_FONT_FAMILY)
                .child(
                    div()
                        .text_color(rgb(palette.diff_add))
                        .child(format!("+{}", meta.additions)),
                )
                .child(
                    div()
                        .text_color(rgb(palette.diff_del))
                        .child(format!("−{}", meta.deletions)),
                )
                .when(restore_enabled, |d| {
                    d.child(
                        div()
                            .id((meta.id_prefix, meta.ix.saturating_add(1_000_000)))
                            .px(px(space::S1U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.request_restore_file(file_index, cx);
                            }))
                            .child(restore::restore_file_button_label(lang)),
                    )
                }),
        )
}

fn render_diff_binary_notice_row(
    id_prefix: &'static str,
    ix: usize,
    path: &str,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id((id_prefix, ix))
        .h(px(space::legacy::PX22))
        .overflow_hidden()
        .flex()
        .items_center()
        .px(px(space::S3U))
        .bg(rgb(palette.s1))
        .text_size(px(type_scale::legacy::T12))
        .text_color(rgb(palette.fg3))
        .child(lang_format!(
            lang,
            "바이너리 파일: {path}",
            "Binary file: {path}"
        ))
}

fn render_diff_hunk_header_row(
    id_prefix: &'static str,
    ix: usize,
    header: &str,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id((id_prefix, ix))
        .h(px(space::legacy::PX22))
        .overflow_hidden()
        .flex()
        .items_center()
        .px(px(space::S2_5U))
        .bg(rgba(palette.diff_hunk_bg))
        .border_b_1()
        .border_color(rgba(palette.line))
        .text_size(px(type_scale::legacy::T12))
        .font_family(MONO_FONT_FAMILY)
        .text_color(rgb(palette.running))
        .whitespace_nowrap()
        .child(header.to_string())
}

struct DiffRowRenderCtx<'a> {
    scope_key: &'a str,
    commentable: bool,
    restore_enabled: bool,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
}

fn render_virtual_row(
    ix: usize,
    row: &VirtualDiffRow,
    pane: &DiffPane,
    ctx: &DiffRowRenderCtx<'_>,
    cx: &mut Context<DiffPane>,
    lang: NaraDisplayLang,
) -> gpui::Stateful<gpui::Div> {
    match row {
        VirtualDiffRow::FileHeader {
            file_index,
            path,
            previous_path,
            change,
            additions,
            deletions,
            ..
        } => render_diff_file_header_row(
            DiffHeaderRowMeta {
                id_prefix: "diff-row",
                ix,
                path,
                previous_path: previous_path.as_deref(),
                change: *change,
                additions: *additions,
                deletions: *deletions,
            },
            *file_index,
            ctx.restore_enabled,
            ctx.lang,
            ctx.palette,
            cx,
        ),
        VirtualDiffRow::BinaryNotice { path, .. } => {
            render_diff_binary_notice_row("diff-row", ix, path, ctx.palette, lang)
        }
        VirtualDiffRow::HunkHeader { header, .. } => {
            render_diff_hunk_header_row("diff-row", ix, header, ctx.palette)
        }
        VirtualDiffRow::Line {
            file_index,
            kind,
            old_line,
            new_line,
            content,
            ..
        } => {
            let selected = pane
                .review
                .selection
                .is_some_and(|s| s.contains_row(*file_index, ix));
            let anchor = diff_review::anchor_from_unified_row(ix, row);
            let comment_count = anchor
                .and_then(|a| {
                    let path = pane.files.get(a.file_index)?.path.as_str();
                    Some(pane.review.line_comment_count(
                        path,
                        a.side,
                        a.line_number,
                        ctx.scope_key,
                        pane.file_patch_identities.get(a.file_index).copied(),
                    ))
                })
                .unwrap_or(0);
            let (bg, fg, sign_fg, prefix): (Rgba, Rgba, Rgba, &str) = match kind {
                ProtoLineKind::Addition => (
                    rgba(ctx.palette.diff_add_bg),
                    rgb(ctx.palette.diff_add),
                    rgb(ctx.palette.diff_add),
                    "+",
                ),
                ProtoLineKind::Deletion => (
                    rgba(ctx.palette.diff_del_bg),
                    rgb(ctx.palette.diff_del),
                    rgb(ctx.palette.diff_del),
                    "−",
                ),
                ProtoLineKind::NoNewlineMeta => (
                    rgb(ctx.palette.s1),
                    rgb(ctx.palette.fg3),
                    rgb(ctx.palette.fg4),
                    "\\",
                ),
                ProtoLineKind::Context => (
                    rgb(ctx.palette.sunk),
                    rgb(ctx.palette.fg2),
                    rgb(ctx.palette.fg4),
                    " ",
                ),
            };
            let old_num = old_line
                .map(|n| format!("{n:>4}"))
                .unwrap_or_else(|| "    ".to_string());
            let new_num = new_line
                .map(|n| format!("{n:>4}"))
                .unwrap_or_else(|| "    ".to_string());

            let mut line_div = div()
                .id(("diff-row", ix))
                .h(px(space::legacy::PX22))
                .overflow_hidden()
                .flex()
                .items_center()
                .bg(if selected {
                    ctx.palette.tint_bg(ctx.palette.running)
                } else {
                    bg
                })
                .text_size(px(type_scale::legacy::T12))
                .font_family(MONO_FONT_FAMILY)
                .when(ctx.commentable && anchor.is_some(), |d| {
                    let line_anchor = anchor.expect("checked anchor");
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(ctx.palette.s2)))
                        .on_click(
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                this.select_diff_line(
                                    line_anchor,
                                    event.modifiers().shift,
                                    window,
                                    cx,
                                );
                            }),
                        )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .h_full()
                        .px(px(space::S2U))
                        .border_r_1()
                        .border_color(rgba(ctx.palette.line))
                        .text_color(rgb(ctx.palette.fg4))
                        .child(old_num)
                        .child(new_num),
                )
                .child(
                    div()
                        .w(px(space::legacy::PX18))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(sign_fg)
                        .child(prefix),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr(px(space::S2U))
                        .text_color(fg)
                        .whitespace_nowrap()
                        .child(content.clone()),
                );
            if comment_count > 0 {
                line_div = line_div.child(
                    div()
                        .flex_shrink_0()
                        .mr(px(space::S1_5U))
                        .px(px(space::S1U))
                        .rounded(px(radius::PILL))
                        .bg(ctx.palette.tint_bg(ctx.palette.running))
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ctx.palette.running))
                        .child(icon_svg(
                            IconName::Pencil,
                            9.0,
                            Hsla::from(rgb(ctx.palette.running)),
                        ))
                        .child(format!("{comment_count}")),
                );
            }
            line_div
        }
    }
}

fn split_cell_anchor(
    cell: &SplitSideCell,
    is_right: bool,
) -> Option<diff_review::SelectedLineAnchor> {
    let row_index = cell.unified_row_index?;
    let line_number = cell.line_number?;
    let side = match cell.kind {
        SplitCellKind::Addition => diff_review::DiffSide::Additions,
        SplitCellKind::Deletion => diff_review::DiffSide::Deletions,
        SplitCellKind::Context => {
            if is_right {
                diff_review::DiffSide::Additions
            } else {
                diff_review::DiffSide::Deletions
            }
        }
        SplitCellKind::Empty | SplitCellKind::NoNewlineMeta => return None,
    };
    Some(diff_review::SelectedLineAnchor {
        file_index: cell.file_index,
        row_index,
        line_number,
        side,
    })
}

fn render_split_cell(
    ix: usize,
    is_right: bool,
    cell: &SplitSideCell,
    pane: &DiffPane,
    ctx: &DiffRowRenderCtx<'_>,
    cx: &mut Context<DiffPane>,
) -> gpui::Stateful<gpui::Div> {
    let anchor = split_cell_anchor(cell, is_right);
    let selected = anchor
        .zip(pane.review.selection)
        .is_some_and(|(a, s)| s.contains_row(a.file_index, a.row_index));
    let comment_count = anchor
        .and_then(|a| {
            let path = pane.files.get(a.file_index)?.path.as_str();
            Some(pane.review.line_comment_count(
                path,
                a.side,
                a.line_number,
                ctx.scope_key,
                pane.file_patch_identities.get(a.file_index).copied(),
            ))
        })
        .unwrap_or(0);
    let (bg, fg, sign_fg, prefix): (Rgba, Rgba, Rgba, &str) = match cell.kind {
        SplitCellKind::Empty => (
            rgb(ctx.palette.s1),
            rgb(ctx.palette.fg4),
            rgb(ctx.palette.fg4),
            " ",
        ),
        SplitCellKind::Addition => (
            rgba(ctx.palette.diff_add_bg),
            rgb(ctx.palette.diff_add),
            rgb(ctx.palette.diff_add),
            "+",
        ),
        SplitCellKind::Deletion => (
            rgba(ctx.palette.diff_del_bg),
            rgb(ctx.palette.diff_del),
            rgb(ctx.palette.diff_del),
            "−",
        ),
        SplitCellKind::NoNewlineMeta => (
            rgb(ctx.palette.s1),
            rgb(ctx.palette.fg3),
            rgb(ctx.palette.fg4),
            "\\",
        ),
        SplitCellKind::Context => (
            rgb(ctx.palette.sunk),
            rgb(ctx.palette.fg2),
            rgb(ctx.palette.fg4),
            " ",
        ),
    };
    let num_text = cell
        .line_number
        .map(|n| format!("{n:>3}"))
        .unwrap_or_else(|| "   ".to_string());
    let cell_id = ix.saturating_mul(2) + usize::from(is_right);

    let mut cell_div = div()
        .id(("diff-split-cell", cell_id))
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .flex()
        .items_center()
        .bg(if selected {
            ctx.palette.tint_bg(ctx.palette.running)
        } else {
            bg
        })
        .when(ctx.commentable && anchor.is_some(), |d| {
            let line_anchor = anchor.expect("checked anchor");
            d.cursor_pointer()
                .hover(|s| s.bg(rgb(ctx.palette.s2)))
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        this.select_diff_line(line_anchor, event.modifiers().shift, window, cx);
                    }),
                )
        })
        .child(
            div()
                .w(px(space::legacy::PX30))
                .flex_shrink_0()
                .h_full()
                .px(px(space::S1U))
                .flex()
                .items_center()
                .justify_end()
                .border_r_1()
                .border_color(rgba(ctx.palette.line))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(ctx.palette.fg4))
                .child(num_text),
        )
        .child(
            div()
                .w(px(space::S3_5U))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .text_color(sign_fg)
                .child(prefix),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pr(px(space::S1_5U))
                .truncate()
                .whitespace_nowrap()
                .text_color(fg)
                .child(cell.content.clone()),
        );
    if comment_count > 0 {
        cell_div = cell_div.child(
            div()
                .flex_shrink_0()
                .mr(px(space::S1U))
                .px(px(space::S1U))
                .rounded(px(radius::PILL))
                .bg(ctx.palette.tint_bg(ctx.palette.running))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(ctx.palette.running))
                .child(format!("{comment_count}")),
        );
    }
    cell_div
}

fn build_split_pair_frame(ix: usize) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("diff-split-row", ix))
        .h(px(space::legacy::PX22))
        .w_full()
        .overflow_hidden()
        .flex()
        .items_center()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::legacy::T12))
}

fn render_split_row(
    ix: usize,
    row: &SplitDiffRow,
    pane: &DiffPane,
    ctx: &DiffRowRenderCtx<'_>,
    cx: &mut Context<DiffPane>,
    lang: NaraDisplayLang,
) -> gpui::Stateful<gpui::Div> {
    match row {
        SplitDiffRow::FileHeader {
            file_index,
            path,
            previous_path,
            change,
            additions,
            deletions,
            ..
        } => render_diff_file_header_row(
            DiffHeaderRowMeta {
                id_prefix: "diff-split-row",
                ix,
                path,
                previous_path: previous_path.as_deref(),
                change: *change,
                additions: *additions,
                deletions: *deletions,
            },
            *file_index,
            ctx.restore_enabled,
            ctx.lang,
            ctx.palette,
            cx,
        ),
        SplitDiffRow::BinaryNotice { path, .. } => {
            render_diff_binary_notice_row("diff-split-row", ix, path, ctx.palette, lang)
        }
        SplitDiffRow::HunkHeader { header, .. } => {
            render_diff_hunk_header_row("diff-split-row", ix, header, ctx.palette)
        }
        SplitDiffRow::Pair { left, right } => build_split_pair_frame(ix)
            .child(
                render_split_cell(ix, false, left, pane, ctx, cx)
                    .border_r_1()
                    .border_color(rgba(ctx.palette.line2)),
            )
            .child(render_split_cell(ix, true, right, pane, ctx, cx)),
    }
}

pub(crate) fn has_no_workspace_state(
    has_session_id: bool,
    has_file_list: bool,
    has_diff_files: bool,
    loading: bool,
    files_loading: bool,
) -> bool {
    !has_session_id && !has_file_list && !has_diff_files && !loading && !files_loading
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries() -> Vec<SessionFileEntry> {
        vec![
            SessionFileEntry {
                path: "src".to_string(),
                kind: "dir".to_string(),
                size_bytes: None,
            },
            SessionFileEntry {
                path: "src/ui".to_string(),
                kind: "dir".to_string(),
                size_bytes: None,
            },
            SessionFileEntry {
                path: "src/ui/panel.rs".to_string(),
                kind: "file".to_string(),
                size_bytes: Some(240),
            },
            SessionFileEntry {
                path: "src/main.rs".to_string(),
                kind: "file".to_string(),
                size_bytes: Some(100),
            },
            SessionFileEntry {
                path: "README.md".to_string(),
                kind: "file".to_string(),
                size_bytes: Some(50),
            },
        ]
    }

    #[test]
    fn treats_no_checkpoints_errors_as_benign_empty_state() {
        assert!(is_benign_empty_diff_error(
            "HTTP 409 Conflict: no_checkpoints"
        ));
        assert!(is_benign_empty_diff_error(
            "no checkpoints available for session"
        ));
        assert!(is_benign_empty_diff_error("409: checkpoint not found"));
        assert!(is_benign_empty_diff_error(
            "HTTP 409 Conflict: session_file_evidence_unavailable"
        ));
        assert!(is_benign_empty_diff_error(
            "HTTP 404 Not Found: turn_file_evidence_unavailable"
        ));
        assert!(!is_benign_empty_diff_error(
            "HTTP 500 Internal Server Error"
        ));
        assert!(!is_benign_empty_diff_error("connection refused"));
    }

    #[test]
    fn splits_nested_and_root_paths() {
        assert_eq!(
            split_file_path("src/security/tamper_gate.rs"),
            (Some("src/security"), "tamper_gate.rs")
        );
        assert_eq!(split_file_path("Cargo.toml"), (None, "Cargo.toml"));
    }

    #[test]
    fn formats_badge_count_with_99_plus_cap() {
        assert_eq!(format_badge_count(0), "0");
        assert_eq!(format_badge_count(5), "5");
        assert_eq!(format_badge_count(99), "99");
        assert_eq!(format_badge_count(100), "99+");
        assert_eq!(format_badge_count(420), "99+");
    }

    #[test]
    fn builds_sorted_tree_and_propagates_ancestor_dirty_dots() {
        let entries = sample_entries();
        let changed = vec![ChangedFileSummary {
            path: "src/ui/panel.rs".to_string(),
            session_path: Some("src/ui/panel.rs".to_string()),
            project_path: Some("src/ui/panel.rs".to_string()),
            change: DiffChange::Modify,
            additions: 4,
            deletions: 1,
            stats_measured: true,
        }];
        let mut expanded = HashSet::new();
        expanded.insert("src".to_string());
        expanded.insert("src/ui".to_string());

        let rows = build_tree_rows(&entries, &changed, &expanded, "", false);
        let paths: Vec<(&str, bool, bool)> = rows
            .iter()
            .map(|r| (r.path.as_str(), r.is_dir, r.dirty))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("src", true, true),
                ("src/ui", true, true),
                ("src/ui/panel.rs", false, true),
                ("src/main.rs", false, false),
                ("README.md", false, false),
            ]
        );
        assert_eq!(rows[2].change, Some(DiffChange::Modify));
        assert_eq!(rows[3].change, None);
    }

    #[test]
    fn tree_only_changed_and_search_auto_expand_matching_ancestors() {
        let entries = sample_entries();
        let changed = vec![ChangedFileSummary {
            path: "src/ui/panel.rs".to_string(),
            session_path: Some("src/ui/panel.rs".to_string()),
            project_path: Some("src/ui/panel.rs".to_string()),
            change: DiffChange::Add,
            additions: 12,
            deletions: 0,
            stats_measured: true,
        }];
        let expanded = HashSet::new();

        let only_changed_rows = build_tree_rows(&entries, &changed, &expanded, "", true);
        assert_eq!(
            only_changed_rows
                .iter()
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>(),
            vec!["src", "src/ui", "src/ui/panel.rs"]
        );
        assert!(only_changed_rows[0].expanded);
        assert!(only_changed_rows[1].expanded);

        let search_rows = build_tree_rows(&entries, &changed, &expanded, "panel", false);
        assert_eq!(
            search_rows
                .iter()
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>(),
            vec!["src", "src/ui", "src/ui/panel.rs"]
        );
        assert!(search_rows[0].expanded);
        assert!(search_rows[1].expanded);
    }

    #[test]
    fn merges_diff_and_git_status_without_duplicates() {
        let diff_files = vec![DiffFileEntry {
            path: "src/main.rs".to_string(),
            previous_path: None,
            session_path: Some("src/main.rs".to_string()),
            project_path: Some("src/main.rs".to_string()),
            change: DiffChange::Modify,
            additions: 3,
            deletions: 1,
            binary: false,
            first_row_index: 0,
        }];
        let git_files = vec![
            SessionGitStatusFile {
                path: "src/main.rs".to_string(),
                status: "M".to_string(),
                session_path: Some("src/main.rs".to_string()),
                project_path: Some("src/main.rs".to_string()),
            },
            SessionGitStatusFile {
                path: "notes.md".to_string(),
                status: "??".to_string(),
                session_path: Some("notes.md".to_string()),
                project_path: Some("notes.md".to_string()),
            },
            SessionGitStatusFile {
                path: "old.txt".to_string(),
                status: "D".to_string(),
                session_path: None,
                project_path: None,
            },
        ];

        let merged = merge_changed_files(&diff_files, &git_files);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].path, "src/main.rs");
        assert_eq!(merged[0].additions, 3);
        assert_eq!(merged[1].path, "notes.md");
        assert_eq!(merged[1].change, DiffChange::Add);
        assert_eq!(merged[2].path, "old.txt");
        assert_eq!(merged[2].change, DiffChange::Delete);
    }

    #[test]
    fn markdown_detection_and_preview_default_rules() {
        assert!(is_markdown_path("README.md"));
        assert!(is_markdown_path("docs/guide.MDX"));
        assert!(!is_markdown_path("src/main.rs"));
    }

    #[test]
    fn markdown_preview_toggles_between_preview_and_code() {
        let mut md_preview = is_markdown_path("CHANGELOG.md");
        assert!(md_preview);
        md_preview = !md_preview;
        assert!(!md_preview);
        md_preview = !md_preview;
        assert!(md_preview);

        assert!(!is_markdown_path("src/lib.rs"));
    }

    #[test]
    fn browser_tab_bypasses_the_workspace_requirement() {
        let empty = has_no_workspace_state(false, false, false, false, false);
        assert_eq!(InspectorTab::Browser.body(empty), InspectorBody::Browser);
        assert_eq!(InspectorTab::Browser.body(!empty), InspectorBody::Browser);
        assert_eq!(
            InspectorTab::Workbench.body(empty),
            InspectorBody::Workbench
        );
        assert_eq!(
            InspectorTab::Workbench.body(!empty),
            InspectorBody::Workbench
        );
        for tab in [InspectorTab::Files, InspectorTab::Changes] {
            assert_eq!(tab.body(empty), InspectorBody::Empty);
            assert_eq!(tab.body(!empty), InspectorBody::Workspace);
        }
    }

    #[test]
    fn no_workspace_state_only_active_when_cleared_and_idle() {
        assert!(has_no_workspace_state(false, false, false, false, false));
        assert!(!has_no_workspace_state(true, false, false, false, false));
        assert!(!has_no_workspace_state(false, true, false, false, false));
        assert!(!has_no_workspace_state(false, false, true, false, false));
        assert!(!has_no_workspace_state(false, false, false, true, false));
        assert!(!has_no_workspace_state(false, false, false, false, true));
    }

    #[test]
    fn build_split_rows_pairs_deletions_additions_and_tracks_file_offsets() {
        let rows = vec![
            VirtualDiffRow::FileHeader {
                file_index: 0,
                path: "src/a.rs".to_string(),
                previous_path: None,
                change: DiffChange::Modify,
                additions: 2,
                deletions: 1,
                binary: false,
            },
            VirtualDiffRow::HunkHeader {
                file_index: 0,
                hunk_index: 0,
                header: "@@ -1,2 +1,3 @@".to_string(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 0,
                kind: ProtoLineKind::Context,
                old_line: Some(1),
                new_line: Some(1),
                content: "fn main() {".to_string(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 1,
                kind: ProtoLineKind::Deletion,
                old_line: Some(2),
                new_line: None,
                content: "old_call();".to_string(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 2,
                kind: ProtoLineKind::Addition,
                old_line: None,
                new_line: Some(2),
                content: "new_call();".to_string(),
            },
            VirtualDiffRow::Line {
                file_index: 0,
                hunk_index: 0,
                line_index: 3,
                kind: ProtoLineKind::Addition,
                old_line: None,
                new_line: Some(3),
                content: "extra_call();".to_string(),
            },
            VirtualDiffRow::FileHeader {
                file_index: 1,
                path: "assets/logo.png".to_string(),
                previous_path: None,
                change: DiffChange::Add,
                additions: 0,
                deletions: 0,
                binary: true,
            },
            VirtualDiffRow::BinaryNotice {
                file_index: 1,
                path: "assets/logo.png".to_string(),
            },
        ];

        let (split, offsets) = build_split_rows(&rows, 2);
        assert_eq!(offsets, vec![0, 5]);
        assert_eq!(split.len(), 7);
        assert!(matches!(
            split[0],
            SplitDiffRow::FileHeader { file_index: 0, .. }
        ));
        assert!(matches!(split[1], SplitDiffRow::HunkHeader { .. }));
        match &split[2] {
            SplitDiffRow::Pair { left, right } => {
                assert_eq!(left.kind, SplitCellKind::Context);
                assert_eq!(right.kind, SplitCellKind::Context);
                assert_eq!(left.line_number, Some(1));
                assert_eq!(right.line_number, Some(1));
            }
            other => panic!("expected context pair, got {other:?}"),
        }
        match &split[3] {
            SplitDiffRow::Pair { left, right } => {
                assert_eq!(left.kind, SplitCellKind::Deletion);
                assert_eq!(left.content, "old_call();");
                assert_eq!(right.kind, SplitCellKind::Addition);
                assert_eq!(right.content, "new_call();");
            }
            other => panic!("expected del/add pair, got {other:?}"),
        }
        match &split[4] {
            SplitDiffRow::Pair { left, right } => {
                assert_eq!(left.kind, SplitCellKind::Empty);
                assert_eq!(left.line_number, None);
                assert_eq!(right.kind, SplitCellKind::Addition);
                assert_eq!(right.content, "extra_call();");
            }
            other => panic!("expected empty/add pair, got {other:?}"),
        }
        assert!(matches!(
            split[5],
            SplitDiffRow::FileHeader { file_index: 1, .. }
        ));
        assert!(matches!(
            split[6],
            SplitDiffRow::BinaryNotice { file_index: 1, .. }
        ));
    }

    #[test]
    fn filter_diff_files_matches_path_and_previous_path_case_insensitively() {
        let files = vec![
            DiffFileEntry {
                path: "crates/desk-gpui/src/diff_pane.rs".to_string(),
                previous_path: None,
                session_path: None,
                project_path: None,
                change: DiffChange::Modify,
                additions: 40,
                deletions: 12,
                binary: false,
                first_row_index: 0,
            },
            DiffFileEntry {
                path: "crates/desk-gpui/src/new_name.rs".to_string(),
                previous_path: Some("crates/desk-gpui/src/LegacyBar.rs".to_string()),
                session_path: None,
                project_path: None,
                change: DiffChange::Rename,
                additions: 1,
                deletions: 1,
                binary: false,
                first_row_index: 20,
            },
        ];

        assert_eq!(filter_diff_files(&files, "").len(), 2);
        let by_path = filter_diff_files(&files, "DIFF_PANE");
        assert_eq!(by_path.len(), 1);
        assert_eq!(by_path[0].0, 0);

        let by_prev = filter_diff_files(&files, "legacybar");
        assert_eq!(by_prev.len(), 1);
        assert_eq!(by_prev[0].0, 1);

        assert!(filter_diff_files(&files, "nonexistent").is_empty());
    }

    #[test]
    fn summarize_git_status_counts_staged_unstaged_ahead_behind_and_totals() {
        let git_status = SessionGitStatusResponse {
            branch: Some("feat/compact-pr".to_string()),
            base_branch: Some("main".to_string()),
            ahead: 2,
            behind: 1,
            files: vec![
                SessionGitStatusFile {
                    path: "staged_only.rs".to_string(),
                    status: "M ".to_string(),
                    session_path: None,
                    project_path: None,
                },
                SessionGitStatusFile {
                    path: "both.rs".to_string(),
                    status: "MM".to_string(),
                    session_path: None,
                    project_path: None,
                },
                SessionGitStatusFile {
                    path: "unstaged_only.rs".to_string(),
                    status: " M".to_string(),
                    session_path: None,
                    project_path: None,
                },
                SessionGitStatusFile {
                    path: "untracked.rs".to_string(),
                    status: "??".to_string(),
                    session_path: None,
                    project_path: None,
                },
            ],
        };
        let files = vec![
            DiffFileEntry {
                path: "staged_only.rs".to_string(),
                previous_path: None,
                session_path: None,
                project_path: None,
                change: DiffChange::Modify,
                additions: 15,
                deletions: 4,
                binary: false,
                first_row_index: 0,
            },
            DiffFileEntry {
                path: "both.rs".to_string(),
                previous_path: None,
                session_path: None,
                project_path: None,
                change: DiffChange::Modify,
                additions: 5,
                deletions: 2,
                binary: false,
                first_row_index: 10,
            },
        ];

        let summary = summarize_git_status(Some(&git_status), &files);
        assert!(summary.has_branch);
        assert_eq!(summary.ahead, 2);
        assert_eq!(summary.behind, 1);
        assert_eq!(summary.staged_count, 2);
        assert_eq!(summary.unstaged_count, 3);
        assert_eq!(summary.diff_file_count, 2);
        assert_eq!(summary.total_additions, 20);
        assert_eq!(summary.total_deletions, 6);

        let empty_summary = summarize_git_status(None, &[]);
        assert!(!empty_summary.has_branch);
        assert_eq!(empty_summary.staged_count, 0);
        assert_eq!(empty_summary.unstaged_count, 0);
        assert_eq!(empty_summary.diff_file_count, 0);
    }

    #[test]
    fn session_git_status_json_preserves_ahead_behind_for_strip_summary() {
        let status: SessionGitStatusResponse = serde_json::from_value(serde_json::json!({
            "clean": false,
            "branch": "agy/feature",
            "baseBranch": "main",
            "ahead": 4,
            "behind": 2,
            "files": [{"path": "src/lib.rs", "status": "M "}]
        }))
        .expect("deserialize git status");
        assert_eq!(status.ahead, 4);
        assert_eq!(status.behind, 2);
        let summary = summarize_git_status(Some(&status), &[]);
        assert!(summary.has_branch);
        assert_eq!(summary.ahead, 4);
        assert_eq!(summary.behind, 2);
        assert_eq!(summary.staged_count, 1);
    }

    #[test]
    fn diff_result_json_preserves_turns_and_turn_pill_selection_predicate() {
        let result: DiffResult = serde_json::from_value(serde_json::json!({
            "scope": {"kind": "uncommitted"},
            "files": [],
            "turns": [
                {"id": "t1", "index": 1, "label": "1턴", "at": "2026-12-07T00:00:00Z"},
                {"id": "t3", "index": 3, "label": "3턴", "at": "2026-12-07T00:02:00Z"}
            ]
        }))
        .expect("deserialize diff result");
        assert_eq!(result.turns.len(), 2);
        assert_eq!(result.turns[0].id, "t1");
        assert_eq!(result.turns[1].label, "3턴");
        assert!(!is_turn_pill_active(
            DiffScopeChoice::Uncommitted,
            Some("t1"),
            "t1"
        ));
        assert!(!is_turn_pill_active(
            DiffScopeChoice::Session,
            Some("t1"),
            "t1"
        ));
        assert!(is_turn_pill_active(DiffScopeChoice::Turn, Some("t1"), "t1"));
        assert!(!is_turn_pill_active(
            DiffScopeChoice::Turn,
            Some("t1"),
            "t3"
        ));
    }

    #[test]
    fn git_mutated_refresh_reads_latest_scope_and_turn_id() {
        type RecordedRefreshes = Arc<Mutex<Vec<(DiffScopeChoice, Option<String>)>>>;
        let recorded: RecordedRefreshes = Arc::new(Mutex::new(Vec::new()));
        let recorded_cb = Arc::clone(&recorded);
        let scope_slot = Arc::new(Mutex::new((DiffScopeChoice::Session, None)));
        let on_git_mutated = build_git_mutated_callback(
            Arc::clone(&scope_slot),
            Arc::new(move |scope, turn_id| {
                recorded_cb.lock().expect("recorded").push((scope, turn_id));
            }),
        );

        sync_scope_slot(&scope_slot, DiffScopeChoice::Uncommitted, None);
        on_git_mutated();

        sync_scope_slot(
            &scope_slot,
            DiffScopeChoice::Turn,
            Some("turn-7".to_string()),
        );
        on_git_mutated();

        sync_scope_slot(&scope_slot, DiffScopeChoice::Session, None);
        on_git_mutated();

        assert_eq!(
            *recorded.lock().expect("recorded"),
            vec![
                (DiffScopeChoice::Uncommitted, None),
                (DiffScopeChoice::Turn, Some("turn-7".to_string())),
                (DiffScopeChoice::Session, None),
            ]
        );
    }

    #[test]
    fn tree_cache_matches_uncached_across_all_mutations() {
        let mut cache: Option<TreeCache> = None;
        let mut rev = 0u64;
        let mut entries = sample_entries();
        let mut diff_files = vec![DiffFileEntry {
            path: "src/main.rs".to_string(),
            previous_path: None,
            session_path: Some("src/main.rs".to_string()),
            project_path: Some("src/main.rs".to_string()),
            change: DiffChange::Modify,
            additions: 1,
            deletions: 0,
            binary: false,
            first_row_index: 0,
        }];
        let mut git_files: Vec<SessionGitStatusFile> = Vec::new();
        let mut expanded = HashSet::from(["src".to_string()]);
        let mut query = "";
        let mut only_changed = false;

        let check = |cache: &mut Option<TreeCache>,
                     rev: u64,
                     entries: &[SessionFileEntry],
                     diff_files: &[DiffFileEntry],
                     git_files: &[SessionGitStatusFile],
                     expanded: &HashSet<String>,
                     query: &str,
                     only_changed: bool| {
            let changed = merge_changed_files(diff_files, git_files);
            let expected = build_tree_rows(entries, &changed, expanded, query, only_changed);
            let actual =
                cached_tree_rows_with(cache, rev, entries, &changed, expanded, query, only_changed);
            assert_eq!(actual.as_slice(), expected.as_slice());
            actual
        };

        let first = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        let hit = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(Arc::ptr_eq(&first, &hit));

        diff_files.push(DiffFileEntry {
            path: "README.md".to_string(),
            previous_path: None,
            session_path: Some("README.md".to_string()),
            project_path: Some("README.md".to_string()),
            change: DiffChange::Modify,
            additions: 3,
            deletions: 1,
            binary: false,
            first_row_index: 1,
        });
        rev = rev.wrapping_add(1);
        let after_diff = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(!Arc::ptr_eq(&hit, &after_diff));
        assert!(after_diff.iter().any(|r| r.path == "README.md" && r.dirty));

        git_files.push(SessionGitStatusFile {
            path: "src/ui/panel.rs".to_string(),
            status: "??".to_string(),
            session_path: Some("src/ui/panel.rs".to_string()),
            project_path: Some("src/ui/panel.rs".to_string()),
        });
        rev = rev.wrapping_add(1);
        let after_git = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(!Arc::ptr_eq(&after_diff, &after_git));
        assert!(after_git.iter().any(|r| r.path == "src/ui" && r.dirty));

        entries.push(SessionFileEntry {
            path: "src/extra.rs".to_string(),
            kind: "file".to_string(),
            size_bytes: Some(42),
        });
        rev = rev.wrapping_add(1);
        let after_files = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(!Arc::ptr_eq(&after_git, &after_files));
        assert!(after_files.iter().any(|r| r.path == "src/extra.rs"));

        query = "panel";
        let after_query = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(!Arc::ptr_eq(&after_files, &after_query));
        assert!(after_query.iter().any(|r| r.path == "src/ui/panel.rs"));

        query = "";
        only_changed = true;
        let after_only_changed = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(!Arc::ptr_eq(&after_query, &after_only_changed));
        assert!(after_only_changed.iter().all(|r| r.dirty));

        only_changed = false;
        expanded.insert("src/ui".to_string());
        let after_expand = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(!Arc::ptr_eq(&after_only_changed, &after_expand));
        assert!(after_expand.iter().any(|r| r.path == "src/ui/panel.rs"));

        expanded.remove("src");
        let after_collapse = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(!Arc::ptr_eq(&after_expand, &after_collapse));
        assert!(!after_collapse.iter().any(|r| r.path == "src/main.rs"));

        entries.clear();
        diff_files.clear();
        git_files.clear();
        expanded.clear();
        rev = rev.wrapping_add(1);
        cache = None;
        let after_clear = check(
            &mut cache,
            rev,
            &entries,
            &diff_files,
            &git_files,
            &expanded,
            query,
            only_changed,
        );
        assert!(after_clear.is_empty());
    }

    #[test]
    fn viewer_lines_cache_matches_uncached_and_invalidates_on_rev() {
        let mut cache: Option<ViewerLinesCache> = None;
        let first_text = "alpha\nbeta\ngamma\n";
        let first = cached_viewer_lines_with(&mut cache, 1, first_text);
        let hit = cached_viewer_lines_with(&mut cache, 1, first_text);
        assert!(Arc::ptr_eq(&first, &hit));
        assert_eq!(
            first.iter().map(SharedString::as_ref).collect::<Vec<_>>(),
            first_text.lines().collect::<Vec<_>>()
        );

        let updated_text = "one\ntwo\nthree\nfour";
        let updated = cached_viewer_lines_with(&mut cache, 2, updated_text);
        assert!(!Arc::ptr_eq(&hit, &updated));
        assert_eq!(
            updated.iter().map(SharedString::as_ref).collect::<Vec<_>>(),
            updated_text.lines().collect::<Vec<_>>()
        );

        cache = None;
        let cleared = cached_viewer_lines_with(&mut cache, 3, "");
        assert!(cleared.is_empty());
    }

    #[test]
    fn cache_hits_return_same_arc_for_tree_and_viewer_lines() {
        let entries = sample_entries();
        let changed = vec![ChangedFileSummary {
            path: "src/ui/panel.rs".to_string(),
            session_path: Some("src/ui/panel.rs".to_string()),
            project_path: Some("src/ui/panel.rs".to_string()),
            change: DiffChange::Modify,
            additions: 4,
            deletions: 2,
            stats_measured: true,
        }];
        let expanded = HashSet::from(["src".to_string(), "src/ui".to_string()]);
        let expected = build_tree_rows(&entries, &changed, &expanded, "", false);

        let mut tree_cache: Option<TreeCache> = None;
        let first =
            cached_tree_rows_with(&mut tree_cache, 1, &entries, &changed, &expanded, "", false);
        let hit =
            cached_tree_rows_with(&mut tree_cache, 1, &entries, &changed, &expanded, "", false);
        assert_eq!(first.as_slice(), expected.as_slice());
        assert!(Arc::ptr_eq(&first, &hit));

        let content = "alpha\nbeta\ngamma\n";
        let mut viewer_cache: Option<ViewerLinesCache> = None;
        let v_first = cached_viewer_lines_with(&mut viewer_cache, 1, content);
        let v_hit = cached_viewer_lines_with(&mut viewer_cache, 1, content);
        assert_eq!(
            v_first.iter().map(SharedString::as_ref).collect::<Vec<_>>(),
            content.lines().collect::<Vec<_>>()
        );
        assert!(Arc::ptr_eq(&v_first, &v_hit));
    }

    #[test]
    fn open_target_uses_only_server_verified_paths_and_separates_worktree() {
        assert_eq!(
            resolve_changed_file_open_target(Some("src/lib.rs"), Some("src/lib.rs"), true),
            Some(FileOpenTarget::Project("src/lib.rs".to_string()))
        );
        assert_eq!(
            resolve_changed_file_open_target(Some("src/lib.rs"), None, true),
            Some(FileOpenTarget::Session("src/lib.rs".to_string()))
        );
        assert_eq!(
            resolve_changed_file_open_target(Some("src/lib.rs"), Some("src/lib.rs"), false),
            Some(FileOpenTarget::Session("src/lib.rs".to_string()))
        );
        assert_eq!(resolve_changed_file_open_target(None, None, true), None);
        assert_eq!(resolve_changed_file_open_target(None, None, false), None);
        assert_eq!(
            resolve_changed_file_open_target(Some("back\\slash.txt"), None, true),
            Some(FileOpenTarget::Session("back\\slash.txt".to_string()))
        );
        assert_eq!(
            resolve_changed_file_open_target(Some(" lead.md"), Some(" lead.md"), true),
            Some(FileOpenTarget::Project(" lead.md".to_string()))
        );
    }

    #[test]
    fn tree_rows_match_session_path_only_and_ignore_unverified_repo_paths() {
        let entries = vec![
            SessionFileEntry {
                path: "src/lib.rs".to_string(),
                kind: "file".to_string(),
                size_bytes: Some(10),
            },
            SessionFileEntry {
                path: "packages/api/src/lib.rs".to_string(),
                kind: "file".to_string(),
                size_bytes: Some(20),
            },
            SessionFileEntry {
                path: "back\\slash.txt".to_string(),
                kind: "file".to_string(),
                size_bytes: Some(12),
            },
            SessionFileEntry {
                path: "back/slash.txt".to_string(),
                kind: "file".to_string(),
                size_bytes: Some(13),
            },
        ];
        let changed = vec![
            ChangedFileSummary {
                path: "packages/api/packages/api/src/lib.rs".to_string(),
                session_path: Some("packages/api/src/lib.rs".to_string()),
                project_path: Some("packages/api/src/lib.rs".to_string()),
                change: DiffChange::Modify,
                additions: 1,
                deletions: 0,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "packages/api-v2/src/lib.rs".to_string(),
                session_path: None,
                project_path: None,
                change: DiffChange::Modify,
                additions: 2,
                deletions: 0,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "back\\slash.txt".to_string(),
                session_path: Some("back\\slash.txt".to_string()),
                project_path: None,
                change: DiffChange::Add,
                additions: 1,
                deletions: 0,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "old_gone.txt".to_string(),
                session_path: None,
                project_path: None,
                change: DiffChange::Delete,
                additions: 0,
                deletions: 1,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "src/lib.rs".to_string(),
                session_path: None,
                project_path: None,
                change: DiffChange::Delete,
                additions: 0,
                deletions: 3,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "packages/api/deleted_in_proj.txt".to_string(),
                session_path: None,
                project_path: None,
                change: DiffChange::Delete,
                additions: 0,
                deletions: 2,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "packages/api-v2/src/gone.rs".to_string(),
                session_path: None,
                project_path: None,
                change: DiffChange::Delete,
                additions: 0,
                deletions: 4,
                stats_measured: true,
            },
        ];
        let expanded = HashSet::from([
            "src".to_string(),
            "packages".to_string(),
            "packages/api".to_string(),
            "packages/api/src".to_string(),
            "back".to_string(),
        ]);
        let rows = build_tree_rows(&entries, &changed, &expanded, "", false);
        assert!(
            rows.iter()
                .any(|r| r.path == "packages/api/src/lib.rs" && r.dirty && r.openable)
        );
        assert!(
            rows.iter()
                .any(|r| r.path == "src/lib.rs" && !r.dirty && r.change.is_none() && r.openable)
        );
        assert!(
            rows.iter()
                .any(|r| r.path == "back\\slash.txt" && r.dirty && r.openable)
        );
        assert!(
            rows.iter()
                .any(|r| r.path == "back/slash.txt" && !r.dirty && r.openable)
        );
        assert!(!rows.iter().any(|r| r.path == "old_gone.txt"));
        assert!(!rows.iter().any(|r| r.path == "deleted_in_proj.txt"));
        assert!(!rows.iter().any(|r| r.path.contains("api-v2")));
        assert!(
            !rows
                .iter()
                .any(|r| r.path == "packages/api/packages/api/src/lib.rs")
        );
    }

    #[test]
    fn project_file_viewer_states_do_not_collapse_to_empty() {
        use crate::ui_components::file_viewer::FileViewerLoadState;

        assert_eq!(
            inspector_file_view_state(&FileViewerLoadState::Idle, false, false, false),
            PartState::Empty
        );
        assert_eq!(
            inspector_file_view_state(&FileViewerLoadState::Idle, true, false, false),
            PartState::Loading
        );
        assert_eq!(
            inspector_file_view_state(&FileViewerLoadState::Idle, false, true, false),
            PartState::Idle
        );
        assert_eq!(
            inspector_file_view_state(&FileViewerLoadState::Idle, false, false, true),
            PartState::Failed
        );

        for state in [
            FileViewerLoadState::LoadingMeta,
            FileViewerLoadState::LoadingBody,
            FileViewerLoadState::AwaitingExecutableApproval,
            FileViewerLoadState::Ready,
            FileViewerLoadState::Revoked,
            FileViewerLoadState::Conflict,
        ] {
            assert_eq!(
                inspector_file_view_state(&state, false, false, false),
                PartState::Idle,
                "state {state:?} must pass through to render_file_viewer"
            );
        }

        assert_eq!(
            inspector_file_view_state(
                &FileViewerLoadState::Failed("boom".to_string()),
                false,
                false,
                false,
            ),
            PartState::Failed
        );
    }

    #[test]
    fn replaced_or_cleared_viewer_image_is_retired_for_drop() {
        let img_a = Arc::new(gpui::RenderImage::new([image::Frame::new(
            image::RgbaImage::new(1, 1),
        )]));
        let img_b = Arc::new(gpui::RenderImage::new([image::Frame::new(
            image::RgbaImage::new(1, 1),
        )]));
        let weak_a = Arc::downgrade(&img_a);
        let weak_b = Arc::downgrade(&img_b);
        let mut tracked = None;

        assert!(take_replaced_viewer_image(&mut tracked, Some(&img_a)).is_none());
        assert!(take_replaced_viewer_image(&mut tracked, Some(&img_a)).is_none());

        let retired_a = take_replaced_viewer_image(&mut tracked, Some(&img_b))
            .expect("switching images must retire previous image");
        assert!(Arc::ptr_eq(&retired_a, &img_a));
        drop(img_a);
        assert!(weak_a.upgrade().is_some());
        drop(retired_a);
        assert!(weak_a.upgrade().is_none());

        let retired_b = take_replaced_viewer_image(&mut tracked, None)
            .expect("clearing image must retire tracked image");
        assert!(Arc::ptr_eq(&retired_b, &img_b));
        drop(img_b);
        drop(retired_b);
        assert!(weak_b.upgrade().is_none());
        assert!(tracked.is_none());
    }

    #[test]
    fn project_switch_clears_only_project_file_origin() {
        assert!(should_clear_project_file_on_project_change(Some(
            &FileOpenTarget::Project("README.md".to_string())
        )));
        assert!(!should_clear_project_file_on_project_change(Some(
            &FileOpenTarget::Session("src/lib.rs".to_string())
        )));
        assert!(!should_clear_project_file_on_project_change(None));
    }
}
