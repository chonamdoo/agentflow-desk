use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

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
use crate::icons::{IconName, icon_svg};
use crate::qa_browser_backend::BrowserUpdate;
use crate::qa_browser_panel::{BrowserRequestHandler, QaBrowserPanel};
use crate::theme::{
    MONO_FONT_FAMILY, ThemeMode, ThemePalette, danger_pill_colors, panel_border,
    primary_action_style, radius, type_scale,
};
use crate::thread_pane::{MessageBlock, parse_message_blocks, render_inline_markdown};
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
}

impl InspectorTab {
    fn body(self, no_workspace: bool) -> InspectorBody {
        match self {
            Self::Browser | Self::Workbench => InspectorBody::Browser,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFileEntry {
    pub path: String,
    pub previous_path: Option<String>,
    pub change: DiffChange,
    pub additions: u64,
    pub deletions: u64,
    pub binary: bool,
    pub first_row_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFileSummary {
    pub path: String,
    pub change: DiffChange,
    pub additions: u64,
    pub deletions: u64,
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
}

pub type DiffReloadHandler = Arc<dyn Fn(DiffScopeChoice, Option<String>) + Send + Sync>;
pub type DiffRefreshAllHandler = Arc<dyn Fn(DiffScopeChoice, Option<String>) + Send + Sync>;
pub type DiffReadFileHandler = Arc<dyn Fn(String, String) + Send + Sync>;

pub struct DiffPaneCallbacks {
    pub on_reload: DiffReloadHandler,
    pub on_refresh_all: DiffRefreshAllHandler,
    pub on_read_file: DiffReadFileHandler,
    pub on_browser_request: BrowserRequestHandler,
}

pub struct DiffPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub session_id: Option<String>,
    pub displayed_session_id: Option<String>,
    pub active_tab: InspectorTab,
    pub repo_label: Option<String>,
    pub session_branch: Option<String>,
    pub worktree_path: Option<String>,
    pub scope: DiffScopeChoice,
    pub selected_turn_id: Option<String>,
    pub turns: Vec<DiffTurn>,
    pub files: Vec<DiffFileEntry>,
    pub rows: Vec<VirtualDiffRow>,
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
    pub loaded_file: Option<SessionFileContentResponse>,
    pub file_loading: bool,
    pub file_error: Option<String>,
    pub md_preview: bool,
    pub only_changed: bool,
    pub follow_changes: bool,
    pub expanded_dirs: HashSet<String>,
    seen_root_dirs: HashSet<String>,
    known_changed_paths: HashSet<String>,
    highlighted_changed_paths: HashSet<String>,
    changed_baseline_initialized: bool,
    filter_composer: ComposerBuffer,
    filter_focused: bool,
    cursor_blink: CursorBlink,
    filter_bounds: Option<Bounds<Pixels>>,
    filter_caret_x: Option<Pixels>,
    files_scroll: UniformListScrollHandle,
    lines_scroll: UniformListScrollHandle,
    tree_scroll: UniformListScrollHandle,
    viewer_lines_scroll: UniformListScrollHandle,
    viewer_md_scroll: ScrollHandle,
    callbacks: DiffPaneCallbacks,
    pub browser: Entity<QaBrowserPanel>,
    workbench_git: Entity<WorkbenchGitPane>,
    workbench_client: Option<desk_protocol::DeskClient>,
    inspector_visible: bool,
    browser_project: Option<String>,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

impl DiffPane {
    pub fn new(
        cx: &mut Context<Self>,
        initial_scope: DiffScopeChoice,
        runtime: Arc<tokio::runtime::Runtime>,
        callbacks: DiffPaneCallbacks,
    ) -> Self {
        let browser = cx.new(|cx| QaBrowserPanel::new(callbacks.on_browser_request.clone(), cx));
        let on_refresh_cb = callbacks.on_refresh_all.clone();
        let scope_for_cb = initial_scope;
        let workbench_git = cx.new(|cx| {
            WorkbenchGitPane::new(
                cx,
                runtime,
                WorkbenchGitCallbacks {
                    on_git_mutated: Some(Arc::new(move || {
                        on_refresh_cb(scope_for_cb, None);
                    })),
                },
            )
        });
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            session_id: None,
            displayed_session_id: None,
            active_tab: InspectorTab::Files,
            repo_label: None,
            session_branch: None,
            worktree_path: None,
            scope: initial_scope,
            selected_turn_id: None,
            turns: Vec::new(),
            files: Vec::new(),
            rows: Vec::new(),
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
            loaded_file: None,
            file_loading: false,
            file_error: None,
            md_preview: true,
            only_changed: false,
            follow_changes: true,
            expanded_dirs: HashSet::new(),
            seen_root_dirs: HashSet::new(),
            known_changed_paths: HashSet::new(),
            highlighted_changed_paths: HashSet::new(),
            changed_baseline_initialized: false,
            filter_composer: ComposerBuffer::new(),
            filter_focused: false,
            cursor_blink: CursorBlink::default(),
            filter_bounds: None,
            filter_caret_x: None,
            files_scroll: UniformListScrollHandle::new(),
            lines_scroll: UniformListScrollHandle::new(),
            tree_scroll: UniformListScrollHandle::new(),
            viewer_lines_scroll: UniformListScrollHandle::new(),
            viewer_md_scroll: ScrollHandle::new(),
            callbacks,
            browser,
            workbench_git,
            workbench_client: None,
            inspector_visible: false,
            browser_project: None,
            layout_probe: None,
        }
    }

    pub fn begin_session_load(&mut self, sid: &str) {
        let changed = self.session_id.as_deref() != Some(sid);
        self.session_id = Some(sid.to_string());
        if changed {
            self.displayed_session_id = None;
            self.files.clear();
            self.rows.clear();
            self.turns.clear();
            self.line_count = 0;
            self.selected_file_index = 0;
            self.selected_turn_id = None;
            self.file_list = None;
            self.files_error = None;
            self.git_status = None;
            self.git_status_error = None;
            self.selected_file_path = None;
            self.loaded_file = None;
            self.file_loading = false;
            self.file_error = None;
            self.md_preview = true;
            self.expanded_dirs.clear();
            self.seen_root_dirs.clear();
            self.known_changed_paths.clear();
            self.highlighted_changed_paths.clear();
            self.changed_baseline_initialized = false;
        }
        self.loading = true;
        self.files_loading = true;
        self.error_message = None;
        self.files_error = None;
    }

    pub fn clear_session(&mut self) {
        self.session_id = None;
        self.displayed_session_id = None;
        self.repo_label = None;
        self.session_branch = None;
        self.worktree_path = None;
        self.files.clear();
        self.rows.clear();
        self.turns.clear();
        self.line_count = 0;
        self.selected_file_index = 0;
        self.selected_turn_id = None;
        self.loading = false;
        self.error_message = None;
        self.file_list = None;
        self.files_loading = false;
        self.files_error = None;
        self.git_status = None;
        self.git_status_error = None;
        self.selected_file_path = None;
        self.loaded_file = None;
        self.file_loading = false;
        self.file_error = None;
        self.md_preview = true;
        self.expanded_dirs.clear();
        self.seen_root_dirs.clear();
        self.known_changed_paths.clear();
        self.highlighted_changed_paths.clear();
        self.changed_baseline_initialized = false;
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
        self.worktree_path = worktree_path;
    }

    pub fn apply_file_list(&mut self, list: SessionFileListResponse) {
        for entry in &list.entries {
            if entry.kind == "dir" {
                let norm = normalize_path(&entry.path);
                if !norm.is_empty() && !norm.contains('/') && self.seen_root_dirs.insert(norm.clone())
                {
                    self.expanded_dirs.insert(norm);
                }
            }
        }
        self.file_list = Some(list);
        self.files_loading = false;
        self.files_error = None;
    }

    pub fn apply_git_status(&mut self, status: SessionGitStatusResponse) {
        self.git_status = Some(status);
        self.git_status_error = None;
        self.reconcile_follow_changes();
    }

    pub fn apply_file_content(&mut self, path: &str, content: SessionFileContentResponse) {
        if self.selected_file_path.as_deref() != Some(path) {
            return;
        }
        self.loaded_file = Some(content);
        self.file_loading = false;
        self.file_error = None;
    }

    pub fn apply_file_error(&mut self, path: &str, error: String) {
        if self.selected_file_path.as_deref() != Some(path) {
            return;
        }
        self.file_loading = false;
        self.file_error = Some(error);
    }

    pub fn apply_result(&mut self, sid: String, result: DiffResult) {
        let rows = flatten_diff(&result);
        let mut first_row_by_file = vec![0usize; result.files.len()];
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

        self.files = result
            .files
            .into_iter()
            .enumerate()
            .map(|(ix, f)| DiffFileEntry {
                path: f.path,
                previous_path: f.previous_path,
                change: f.change,
                additions: f.additions,
                deletions: f.deletions,
                binary: f.binary,
                first_row_index: first_row_by_file.get(ix).copied().unwrap_or(0),
            })
            .collect();
        self.turns = result.turns;
        self.rows = rows;
        self.line_count = diff_lines;
        self.displayed_session_id = Some(sid);
        self.selected_file_index = 0;
        self.loading = false;
        self.error_message = None;
        self.reconcile_follow_changes();
    }

    pub fn changed_files(&self) -> Vec<ChangedFileSummary> {
        let git_files = self
            .git_status
            .as_ref()
            .map(|g| g.files.as_slice())
            .unwrap_or(&[]);
        merge_changed_files(&self.files, git_files)
    }

    pub fn tree_rows(&self) -> Vec<TreeRow> {
        let entries = self
            .file_list
            .as_ref()
            .map(|l| l.entries.as_slice())
            .unwrap_or(&[]);
        let changed = self.changed_files();
        build_tree_rows(
            entries,
            &changed,
            &self.expanded_dirs,
            self.filter_composer.text(),
            self.only_changed,
        )
    }

    pub fn select_file(&mut self, file_ix: usize, cx: &mut Context<Self>) {
        self.selected_file_index = file_ix;
        if let Some(file) = self.files.get(file_ix) {
            self.lines_scroll
                .scroll_to_item_strict(file.first_row_index, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        let norm = normalize_path(&path);
        if norm.is_empty() {
            return;
        }
        self.set_tab(InspectorTab::Files, cx);
        self.selected_file_path = Some(norm.clone());
        self.loaded_file = None;
        self.file_loading = true;
        self.file_error = None;
        self.md_preview = is_markdown_path(&norm);
        if let Some(sid) = self.session_id.clone() {
            (self.callbacks.on_read_file)(sid, norm);
        }
        cx.notify();
    }

    pub fn close_file(&mut self, cx: &mut Context<Self>) {
        self.selected_file_path = None;
        self.loaded_file = None;
        self.file_loading = false;
        self.file_error = None;
        cx.notify();
    }

    pub fn toggle_md_preview(&mut self, preview: bool, cx: &mut Context<Self>) {
        self.md_preview = preview;
        cx.notify();
    }

    pub fn toggle_dir(&mut self, path: &str, cx: &mut Context<Self>) {
        let norm = normalize_path(path);
        if !self.expanded_dirs.remove(&norm) {
            self.expanded_dirs.insert(norm);
        }
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: InspectorTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.sync_browser(cx);
        self.sync_workbench_git(cx);
        cx.notify();
    }

    pub fn open_browser_url(&mut self, url: String, cx: &mut Context<Self>) {
        if !crate::backend::is_allowed_local_browser_url(&url) {
            return;
        }
        self.active_tab = InspectorTab::Browser;
        self.sync_browser(cx);
        self.browser.update(cx, |browser, cx| {
            browser.open_loopback_url(url, cx);
        });
        cx.notify();
    }

    pub fn set_workbench_client(
        &mut self,
        client: Option<desk_protocol::DeskClient>,
        cx: &mut Context<Self>,
    ) {
        self.workbench_client = client;
        self.sync_workbench_git(cx);
    }

    pub fn set_inspector_context(&mut self, visible: bool, project: Option<&str>, cx: &mut Context<Self>) {
        self.inspector_visible = visible;
        if self.browser_project.as_deref() != project {
            self.browser_project = project.map(str::to_owned);
        }
        self.sync_browser(cx);
        self.sync_workbench_git(cx);
    }

    pub fn apply_browser_update(&mut self, id: u64, result: Result<BrowserUpdate, String>, cx: &mut Context<Self>) {
        self.browser.update(cx, |browser, cx| browser.apply_update(id, result, cx));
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

    fn sync_workbench_git(&self, cx: &mut Context<Self>) {
        let theme = self.theme_mode;
        let client = self.workbench_client.clone();
        let project = self.browser_project.clone();
        let session = self.session_id.clone();
        let git_status = self.git_status.clone();
        self.workbench_git.update(cx, |wb, cx| {
            wb.set_theme(theme, cx);
            wb.set_context(client, project, session, git_status, cx);
        });
    }

    pub fn total_stats(&self) -> (u64, u64) {
        self.files
            .iter()
            .fold((0, 0), |(a, d), f| (a + f.additions, d + f.deletions))
    }

    pub fn pipe_inspector_refresh(&self) -> (DiffScopeChoice, Option<String>, Option<String>) {
        (
            self.scope,
            self.selected_turn_id.clone(),
            self.selected_file_path.clone(),
        )
    }

    pub fn trigger_refresh_all(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.files_loading = true;
        self.error_message = None;
        self.files_error = None;
        (self.callbacks.on_refresh_all)(self.scope, self.selected_turn_id.clone());
        if let (Some(sid), Some(path)) = (self.session_id.clone(), self.selected_file_path.clone()) {
            self.file_loading = true;
            self.file_error = None;
            (self.callbacks.on_read_file)(sid, path);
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
            for path in &newly_added {
                expand_ancestors(&mut self.expanded_dirs, path);
            }
            if let Some(first_new) = newly_added.first() {
                if let Some(file_ix) = self
                    .files
                    .iter()
                    .position(|f| normalize_path(&f.path) == *first_new)
                {
                    self.selected_file_index = file_ix;
                    self.files_scroll
                        .scroll_to_item_strict(file_ix, ScrollStrategy::Center);
                    if let Some(file) = self.files.get(file_ix) {
                        self.lines_scroll
                            .scroll_to_item_strict(file.first_row_index, ScrollStrategy::Top);
                    }
                }
                let rows = self.tree_rows();
                if let Some(tree_ix) = rows.iter().position(|r| !r.is_dir && r.path == *first_new) {
                    self.tree_scroll
                        .scroll_to_item_strict(tree_ix, ScrollStrategy::Center);
                }
            }
        }
        self.known_changed_paths = current_paths;
    }

    fn switch_scope(
        &mut self,
        scope: DiffScopeChoice,
        turn_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.scope = scope;
        self.selected_turn_id = turn_id.clone();
        self.loading = true;
        self.error_message = None;
        (self.callbacks.on_reload)(scope, turn_id);
        cx.notify();
    }

    fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_focused = true;
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.filter_composer = ComposerBuffer::new();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) || !self.filter_focused {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                if self.filter_composer.is_composing() {
                    return;
                }
                self.filter_composer.unmark_text();
                if !self.filter_composer.text().is_empty() {
                    self.filter_composer = ComposerBuffer::new();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                } else {
                    self.filter_focused = false;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.filter_composer.is_composing() {
                    return;
                }
                if self.filter_composer.backspace() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.filter_composer.is_composing() {
                    return;
                }
                if self.filter_composer.delete() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.filter_composer.is_composing() {
                    return;
                }
                self.filter_composer.move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.filter_composer.is_composing() {
                    return;
                }
                self.filter_composer.move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.filter_composer.is_composing() {
                    return;
                }
                self.filter_composer.move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.filter_composer.is_composing() {
                    return;
                }
                self.filter_composer.move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &DiffFilterPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_focused
            && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
        {
            self.filter_composer
                .replace_text_in_range(None, &text.replace('\n', " "));
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn resolved_repo_label(&self) -> String {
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
        "작업 공간".to_string()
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

    fn resolved_subtitle(&self, branch: Option<&str>) -> String {
        if let Some(wt) = self
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let label = branch
                .or_else(|| path_basename(wt))
                .unwrap_or("worktree");
            return format!("worktree · {label}");
        }
        "worktree 없이 저장소에서 바로 작업 중".to_string()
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
        self.filter_composer
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.filter_composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.filter_composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.filter_composer.unmark_text();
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
        if !self.filter_focused {
            return;
        }
        self.filter_composer
            .replace_text_in_range(range_utf16, &text.replace('\n', " "));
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
        if !self.filter_focused {
            return;
        }
        self.filter_composer.replace_and_mark_text_in_range(
            range_utf16,
            &new_text.replace('\n', " "),
            new_selected_range,
        );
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
        let x = self.filter_caret_x.unwrap_or_else(|| base.left() + px(4.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(4.0)),
            size(px(12.0), px(18.0)),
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
        style.size.height = px(24.0).into();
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
            "파일 찾기".into()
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
                        thickness: px(2.0),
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
        let shaped = window
            .text_system()
            .shape_line(display, px(12.0), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(2.0) + shaped.x_for_index(cursor_utf8);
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
            let origin = gpui::point(bounds.left() + px(2.0), bounds.top() + px(4.0));
            let _ = line.paint(origin, px(16.0), window, cx);
            if self.caret_visible {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(cx_pos, origin.y), size(px(1.5), px(14.0))),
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

fn normalize_path(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_string()
}

fn path_basename(path: &str) -> Option<&str> {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
}

fn expand_ancestors(expanded_dirs: &mut HashSet<String>, path: &str) {
    let norm = normalize_path(path);
    let mut current = norm.as_str();
    while let Some((parent, _)) = current.rsplit_once('/') {
        if !parent.is_empty() {
            expanded_dirs.insert(parent.to_string());
        }
        current = parent;
    }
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

pub fn merge_changed_files(
    diff_files: &[DiffFileEntry],
    git_files: &[SessionGitStatusFile],
) -> Vec<ChangedFileSummary> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for f in diff_files {
        let norm = normalize_path(&f.path);
        if norm.is_empty() || !seen.insert(norm.clone()) {
            continue;
        }
        out.push(ChangedFileSummary {
            path: norm,
            change: f.change,
            additions: f.additions,
            deletions: f.deletions,
        });
    }
    for gf in git_files {
        let norm = normalize_path(&gf.path);
        if norm.is_empty() || !seen.insert(norm.clone()) {
            continue;
        }
        out.push(ChangedFileSummary {
            path: norm,
            change: git_status_to_diff_change(&gf.status),
            additions: 0,
            deletions: 0,
        });
    }
    out
}

#[derive(Clone)]
struct TreeNodeMeta {
    path: String,
    name: String,
    is_dir: bool,
    dirty: bool,
    change: Option<DiffChange>,
    size_bytes: Option<u64>,
    children: Vec<String>,
}

pub fn build_tree_rows(
    entries: &[SessionFileEntry],
    changed: &[ChangedFileSummary],
    expanded_dirs: &HashSet<String>,
    search_query: &str,
    only_changed: bool,
) -> Vec<TreeRow> {
    let mut changed_map: HashMap<String, DiffChange> = HashMap::new();
    let mut dirty_dirs: HashSet<String> = HashSet::new();
    for c in changed {
        let norm = normalize_path(&c.path);
        if norm.is_empty() {
            continue;
        }
        changed_map.insert(norm.clone(), c.change);
        let mut cursor = norm.as_str();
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
        let norm = normalize_path(&entry.path);
        if norm.is_empty() {
            continue;
        }
        let is_dir = entry.kind == "dir";
        if let Some((parent, _)) = norm.rsplit_once('/')
            && !parent.is_empty()
        {
            ensure_dir_chain(parent, &mut nodes, &mut roots);
        }
        if is_dir {
            ensure_dir_chain(&norm, &mut nodes, &mut roots);
            continue;
        }
        let (_, name) = split_file_path(&norm);
        let change = changed_map.get(&norm).copied();
        let dirty = change.is_some();
        if let Some(existing) = nodes.get_mut(&norm) {
            existing.size_bytes = entry.size_bytes;
            existing.change = change;
            existing.dirty = dirty;
        } else {
            nodes.insert(
                norm.clone(),
                TreeNodeMeta {
                    path: norm.clone(),
                    name: name.to_string(),
                    is_dir: false,
                    dirty,
                    change,
                    size_bytes: entry.size_bytes,
                    children: Vec::new(),
                },
            );
            if let Some((parent, _)) = norm.rsplit_once('/') {
                if !parent.is_empty()
                    && let Some(p_node) = nodes.get_mut(parent)
                    && !p_node.children.contains(&norm)
                {
                    p_node.children.push(norm.clone());
                }
            } else if !roots.contains(&norm) {
                roots.push(norm);
            }
        }
    }

    for (path, change) in &changed_map {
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
                    .child(self.browser.clone()),
                _ => div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_6()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .text_center()
                    .child("파일을 찾아보려면 프로젝트를 선택하세요."),
            };
            return div()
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
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .bg(rgb(palette.sunk))
                .border_l_1()
                .border_color(panel_border(palette, is_focused))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .px_2()
                        .py_1p5()
                        .bg(rgb(palette.s1))
                        .child(self.render_primary_tabs(0, palette, cx)),
                )
                .child(content);
        }
        let changed_files = self.changed_files();
        let changed_count = changed_files.len();
        let (total_add, total_del) = self.total_stats();
        let file_count = self.files.len();
        let row_count = self.rows.len();
        let (active_bg, active_fg) = primary_action_style(palette, true);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let visible_error = self
            .error_message
            .as_deref()
            .filter(|err| !is_benign_empty_diff_error(err));

        let repo_label = self.resolved_repo_label();
        let branch = self.resolved_branch();
        let subtitle = self.resolved_subtitle(branch.as_deref());
        let git_counts = self
            .git_status
            .as_ref()
            .filter(|g| g.branch.is_some() || g.ahead > 0 || g.behind > 0)
            .map(|g| (g.ahead, g.behind));

        let header_top = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .overflow_hidden()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(repo_label),
                    )
                    .when_some(branch, |d, b| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py(px(1.5))
                                .rounded(px(radius::PILL))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg2))
                                .whitespace_nowrap()
                                .child(b),
                        )
                    })
                    .when_some(git_counts, |d, (ahead, behind)| {
                        let has_drift = ahead > 0 || behind > 0;
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py(px(1.5))
                                .rounded(px(radius::PILL))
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
                                .whitespace_nowrap()
                                .child(format!("↑{ahead} ↓{behind}")),
                        )
                    }),
            )
            .child(
                div()
                    .id("workspace-refresh-btn")
                    .size(px(24.0))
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

        let primary_tabs = self.render_primary_tabs(changed_count, palette, cx);

        let header = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .py_2p5()
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(header_top)
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .truncate()
                    .child(subtitle),
            )
            .child(primary_tabs);

        let mut root = div()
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
                    this.filter_focused = false;
                    this.focus_handle.focus(window);
                    cx.notify();
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(panel_border(palette, is_focused))
            .child(header);

        if let Some(err) = visible_error {
            root = root.child(
                div()
                    .px_3()
                    .py_1p5()
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        match self.active_tab {
            InspectorTab::Files => {
                if self.selected_file_path.is_some() {
                    root.child(self.render_file_viewer(palette, cx))
                } else {
                    root.child(self.render_files_explorer(window, palette, &changed_files, cx))
                }
            }
            InspectorTab::Browser => root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(self.browser.clone()),
            ),
            InspectorTab::Workbench => root.child(self.workbench_git.clone()),
            InspectorTab::Changes => {
                root.child(self.render_changes_tab(
                    palette,
                    active_bg,
                    active_fg,
                    total_add,
                    total_del,
                    file_count,
                    row_count,
                    cx,
                ))
            }
        }
    }
}

impl DiffPane {
    fn render_primary_tabs(
        &self,
        changed_count: usize,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let tabs = [
            (InspectorTab::Files, "inspector-tab-files", "폴더"),
            (InspectorTab::Changes, "inspector-tab-changes", "변경"),
            (InspectorTab::Browser, "inspector-tab-browser", "브라우저"),
            (InspectorTab::Workbench, "inspector-tab-workbench", "Git · 터미널"),
        ].map(|(tab, id, label)| {
            let selected = self.active_tab == tab;
            div().id(id)
                .flex_1()
                .min_w_0()
                .h(px(26.0))
                .px_1()
                .rounded(px(radius::SM))
                .overflow_hidden()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .cursor_pointer()
                .text_size(px(type_scale::XS2))
                .whitespace_nowrap()
                .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .bg(if selected { rgb(palette.s2) } else { crate::theme::transparent() })
                .text_color(rgb(if selected { palette.fg } else { palette.fg3 }))
                .when(!selected, |button| button.hover(|style| style.bg(rgb(palette.s1)).text_color(rgb(palette.fg2))))
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                .child(label)
                .when(tab == InspectorTab::Changes && changed_count > 0, |button| {
                    button.child(
                        div()
                            .px_1p5()
                            .py(px(0.5))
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
                })
        });
        div().flex().items_center().gap_1().p(px(2.0))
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
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let query = self.filter_composer.text().to_string();
        let has_query = !query.trim().is_empty();
        let is_focused = self.focus_handle.is_focused(window);
        let filter_active = is_focused && self.filter_focused;
        let filter_caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            filter_active && window.is_window_active(),
            cx,
        );

        let search_box = div()
            .id("workspace-file-filter-box")
            .h(px(30.0))
            .w_full()
            .flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1))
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
                13.0,
                Hsla::from(rgb(palette.fg4)),
            ))
            .child(div().flex_1().min_w_0().overflow_hidden().child(FileFilterHook {
                pane: cx.entity().clone(),
                palette,
                text: query,
                selected: self.filter_composer.selected_range(),
                marked: self.filter_composer.marked_range(),
                focused: filter_active,
                caret_visible: filter_caret_visible,
            }))
            .when(has_query, |d| {
                d.child(
                    div()
                        .id("workspace-file-filter-clear")
                        .size(px(18.0))
                        .rounded_sm()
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

        let toolbar_pills = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("workspace-only-changed-pill")
                            .px_2()
                            .py(px(3.0))
                            .rounded(px(radius::PILL))
                            .cursor_pointer()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(if only_changed_active {
                                palette.tint_bg(palette.needs)
                            } else {
                                rgb(palette.s1)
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
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.only_changed = !this.only_changed;
                                cx.notify();
                            }))
                            .child("변경만"),
                    )
                    .child(
                        div()
                            .id("workspace-follow-changes-pill")
                            .px_2()
                            .py(px(3.0))
                            .rounded(px(radius::PILL))
                            .cursor_pointer()
                            .text_size(px(type_scale::XS2))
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
                            .child("따라가기"),
                    ),
            );

        let toolbar = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgba(palette.line))
            .bg(rgb(palette.s1))
            .child(search_box)
            .child(toolbar_pills);

        let mut container = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(toolbar);

        if let Some(err) = &self.files_error {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            container = container.child(
                div()
                    .px_3()
                    .py_1p5()
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        if !changed_files.is_empty() {
            container = container.child(self.render_changed_summary_card(palette, changed_files, cx));
        }

        let tree_rows = self.tree_rows();
        let tree_count = tree_rows.len();

        if self.files_loading && self.file_list.is_none() && tree_count == 0 {
            return container.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("파일 목록 불러오는 중…"),
            );
        }

        if tree_count == 0 {
            let empty_msg = if self.only_changed || has_query {
                "일치하는 파일이 없습니다"
            } else {
                "표시할 파일이 없습니다"
            };
            return container.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_6()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child(empty_msg),
            );
        }

        let highlighted = self.highlighted_changed_paths.clone();
        container.child(
            div().flex_1().min_h_0().w_full().py_1().child(
                uniform_list(
                    "workspace-file-tree",
                    tree_count,
                    cx.processor(
                        move |_this: &mut Self, range: Range<usize>, _window, cx| {
                            let mut items = Vec::with_capacity(range.len());
                            for ix in range {
                                let Some(row) = tree_rows.get(ix) else {
                                    continue;
                                };
                                let is_highlighted = highlighted.contains(&row.path);
                                items.push(render_tree_row(ix, row, is_highlighted, palette, cx));
                            }
                            items
                        },
                    ),
                )
                .track_scroll(self.tree_scroll.clone())
                .pb(px(24.0))
                .size_full(),
            ),
        )
    }

    fn render_changed_summary_card(
        &self,
        palette: &'static ThemePalette,
        changed_files: &[ChangedFileSummary],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let total = changed_files.len();
        let extra = total.saturating_sub(5);
        let mut list = div().flex().flex_col().gap(px(2.0));

        for (ix, file) in changed_files.iter().take(5).enumerate() {
            let tone_hex = change_tone_hex(file.change, palette);
            let (dir, name) = split_file_path(&file.path);
            let path_for_click = file.path.clone();
            let is_highlighted = self.highlighted_changed_paths.contains(&file.path);

            list = list.child(
                div()
                    .id(("summary-changed-file", ix))
                    .w_full()
                    .h(px(26.0))
                    .px_2()
                    .rounded(px(radius::SM))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .bg(if is_highlighted {
                        palette.tint_bg(palette.needs)
                    } else {
                        crate::theme::transparent()
                    })
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_file(path_for_click.clone(), cx);
                    }))
                    .child(
                        div()
                            .size(px(16.0))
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
                            .child(change_badge(file.change)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .overflow_hidden()
                            .child(
                                div()
                                    .min_w(px(64.0))
                                    .max_w_full()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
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
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg4))
                                        .child(dir_path.to_string()),
                                )
                            }),
                    ),
            );
        }

        let mut card = div()
            .flex_shrink_0()
            .mx_2p5()
            .mt_2()
            .mb_1()
            .p_2()
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("이 에이전트가 고친 파일"),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py(px(1.0))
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
            .child(list);

        if extra > 0 {
            card = card.child(
                div()
                    .id("summary-see-all-changes")
                    .w_full()
                    .px_2()
                    .py_1()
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
                    .child(format!("+{extra}개 더 · 변경 탭에서 보기")),
            );
        }

        card
    }

    fn render_file_viewer(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let selected_path = self.selected_file_path.as_deref().unwrap_or("");
        let is_md = is_markdown_path(selected_path);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut bar = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("file-viewer-back")
                            .flex_shrink_0()
                            .px_2()
                            .py(px(3.0))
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
                            .child("← 목록"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(selected_path.to_string()),
                    ),
            );

        if is_md {
            bar = bar.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .id("md-toggle-preview")
                            .px_2()
                            .py(px(2.0))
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
                            .child("미리보기"),
                    )
                    .child(
                        div()
                            .id("md-toggle-code")
                            .px_2()
                            .py(px(2.0))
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
                            .child("코드"),
                    ),
            );
        }

        let mut root = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(bar);

        if let Some(err) = &self.file_error {
            return root.child(
                div()
                    .m_3()
                    .p_3()
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        if self.file_loading && self.loaded_file.is_none() {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("파일 불러오는 중…"),
            );
        }

        let Some(file) = &self.loaded_file else {
            return root;
        };

        if file.binary {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .px_6()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("바이너리 파일"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.fg3))
                            .child(format!("{} ({} bytes)", file.path, file.size_bytes)),
                    ),
            );
        }

        if file.content.is_empty() {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_6()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("빈 파일입니다"),
            );
        }

        if file.truncated {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .bg(palette.tint_bg(palette.needs))
                    .border_b_1()
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.needs))
                    .child("파일이 커서 앞부분만 표시합니다."),
            );
        }

        if is_md && self.md_preview {
            return root.child(render_markdown_preview(
                &file.content,
                palette,
                &self.viewer_md_scroll,
            ));
        }

        let lines: Vec<String> = file.content.lines().map(str::to_string).collect();
        let line_count = lines.len();
        root.child(
            div().flex_1().min_h_0().w_full().child(
                uniform_list(
                    "file-viewer-lines",
                    line_count,
                    cx.processor(move |_this: &mut Self, range: Range<usize>, _window, _cx| {
                        let mut out = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some(line) = lines.get(ix) else {
                                continue;
                            };
                            out.push(render_code_line_row(ix, line, palette));
                        }
                        out
                    }),
                )
                .track_scroll(self.viewer_lines_scroll.clone())
                .pb(px(36.0))
                .size_full(),
            ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_changes_tab(
        &self,
        palette: &'static ThemePalette,
        active_bg: Rgba,
        active_fg: Rgba,
        total_add: u64,
        total_del: u64,
        file_count: usize,
        row_count: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let selected_file = self.selected_file_index;

        let scope_btn = |id: &'static str,
                         label: &'static str,
                         active: bool,
                         target_scope: DiffScopeChoice,
                         turn_id: Option<String>| {
            div()
                .id(id)
                .px_2p5()
                .py_0p5()
                .rounded_md()
                .cursor_pointer()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .bg(if active { active_bg } else { crate::theme::transparent() })
                .text_color(if active { active_fg } else { rgb(palette.fg3) })
                .hover(|s| {
                    if active {
                        s
                    } else {
                        s.bg(rgb(palette.s2)).text_color(rgb(palette.fg))
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.switch_scope(target_scope, turn_id.clone(), cx);
                }))
                .child(label)
        };

        let mut scope_header = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .py_2()
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .overflow_hidden()
                            .when(file_count > 0, |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_color(rgb(palette.fg3))
                                        .whitespace_nowrap()
                                        .child(format!("{file_count}개 파일")),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(rgba(palette.diff_add_bg))
                                        .font_family(MONO_FONT_FAMILY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.diff_add))
                                        .whitespace_nowrap()
                                        .child(format!("+{total_add}")),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(rgba(palette.diff_del_bg))
                                        .font_family(MONO_FONT_FAMILY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.diff_del))
                                        .whitespace_nowrap()
                                        .child(format!("−{total_del}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .p_0p5()
                            .rounded_lg()
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .child(scope_btn(
                                "scope-session",
                                "세션",
                                self.scope == DiffScopeChoice::Session,
                                DiffScopeChoice::Session,
                                None,
                            ))
                            .child(scope_btn(
                                "scope-uncommitted",
                                "미커밋",
                                self.scope == DiffScopeChoice::Uncommitted,
                                DiffScopeChoice::Uncommitted,
                                None,
                            )),
                    ),
            );

        if !self.turns.is_empty() {
            let mut turn_bar = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .overflow_hidden()
                .text_xs();
            for turn in &self.turns {
                let tid = turn.id.clone();
                let active = self.scope == DiffScopeChoice::Turn
                    && self.selected_turn_id.as_deref() == Some(tid.as_str());
                turn_bar = turn_bar.child(
                    div()
                        .id(("diff-turn", turn.index as usize))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .cursor_pointer()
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
            scope_header = scope_header.child(turn_bar);
        }

        let mut root = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(scope_header);

        if self.loading && row_count == 0 {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .px_6()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .child("변경 내역 불러오는 중…"),
                    ),
            );
        }

        if file_count == 0 {
            return root.child(render_empty_diff(palette));
        }

        let files_panel_height = ((file_count.min(5) as f32) * 30.0).max(30.0);

        root = root.child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .size_full()
                .overflow_hidden()
                .child(
                    div()
                        .h(px(files_panel_height))
                        .flex_shrink_0()
                        .border_b_1()
                        .border_color(rgba(palette.line2))
                        .bg(rgb(palette.s1))
                        .child(
                            uniform_list(
                                "diff-files-list",
                                file_count,
                                cx.processor(
                                    move |this: &mut Self,
                                          range: Range<usize>,
                                          _window,
                                          cx| {
                                        let mut items = Vec::with_capacity(range.len());
                                        for ix in range {
                                            let Some(file) = this.files.get(ix) else {
                                                continue;
                                            };
                                            items.push(render_file_row(
                                                ix,
                                                file,
                                                ix == selected_file,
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
                )
                .child(
                    div().flex_1().min_h_0().size_full().child(
                        uniform_list(
                            "diff-lines-list",
                            row_count,
                            cx.processor(
                                move |this: &mut Self,
                                      range: Range<usize>,
                                      _window,
                                      _cx| {
                                    let mut items = Vec::with_capacity(range.len());
                                    for ix in range {
                                        let Some(row) = this.rows.get(ix) else {
                                            continue;
                                        };
                                        items.push(render_virtual_row(ix, row, palette));
                                    }
                                    items
                                },
                            ),
                        )
                        .track_scroll(self.lines_scroll.clone())
                        .pb(px(36.0))
                        .size_full(),
                    ),
                ),
        );
        root
    }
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
        .pr_2()
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .bg(if is_highlighted {
            palette.tint_bg(palette.needs)
        } else {
            crate::theme::transparent()
        })
        .hover(|s| s.bg(rgb(palette.s2)))
        .on_click(cx.listener(move |this, _, _, cx| {
            if is_dir {
                this.toggle_dir(&path_for_click, cx);
            } else {
                this.open_file(path_for_click.clone(), cx);
            }
        }));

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
                        .size(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(palette.needs)),
                )
            });
    } else {
        inner = inner
            .child(div().w(px(11.0)).flex_shrink_0())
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
                        .px_1()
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

    div().h(px(26.0)).w_full().px(px(4.0)).child(inner)
}

fn render_code_line_row(ix: usize, line: &str, palette: &'static ThemePalette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("viewer-line", ix))
        .h(px(20.0))
        .w_full()
        .flex()
        .items_center()
        .font_family(MONO_FONT_FAMILY)
        .text_xs()
        .child(
            div()
                .w(px(44.0))
                .flex_shrink_0()
                .h_full()
                .pr_2()
                .flex()
                .items_center()
                .justify_end()
                .border_r_1()
                .border_color(rgba(palette.line))
                .bg(rgb(palette.s1))
                .text_color(rgb(palette.fg4))
                .child(format!("{}", ix + 1)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl_2p5()
                .pr_2()
                .text_color(rgb(palette.fg2))
                .whitespace_nowrap()
                .child(line.to_string()),
        )
}

fn render_markdown_preview(
    content: &str,
    palette: &'static ThemePalette,
    scroll_handle: &ScrollHandle,
) -> gpui::Stateful<gpui::Div> {
    let blocks = parse_message_blocks(content);
    let mut body = div().w_full().flex().flex_col().gap_2p5().p_3().pb(px(36.0));
    let code_bg = palette.tint_bg(palette.ember);

    for (b_ix, block) in blocks.into_iter().enumerate() {
        match block {
            MessageBlock::Prose(prose) => {
                for (l_ix, line) in prose.lines().enumerate() {
                    let trimmed = line.trim_start();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(h3) = trimmed.strip_prefix("### ") {
                        body = body.child(
                            div()
                                .id(("md-h3", b_ix * 1000 + l_ix))
                                .text_size(px(13.5))
                                .line_height(px(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(render_inline_markdown(h3, palette, rgb(palette.fg), code_bg)),
                        );
                    } else if let Some(h2) = trimmed.strip_prefix("## ") {
                        body = body.child(
                            div()
                                .id(("md-h2", b_ix * 1000 + l_ix))
                                .pt_1()
                                .text_size(px(15.0))
                                .line_height(px(22.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(render_inline_markdown(h2, palette, rgb(palette.fg), code_bg)),
                        );
                    } else if let Some(h1) = trimmed.strip_prefix("# ") {
                        body = body.child(
                            div()
                                .id(("md-h1", b_ix * 1000 + l_ix))
                                .pt_1()
                                .pb_1()
                                .border_b_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(16.5))
                                .line_height(px(24.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(render_inline_markdown(h1, palette, rgb(palette.fg), code_bg)),
                        );
                    } else if let Some(quote) = trimmed.strip_prefix("> ") {
                        body = body.child(
                            div()
                                .pl_2p5()
                                .border_l_2()
                                .border_color(rgba(palette.line2))
                                .text_size(px(13.0))
                                .line_height(px(20.0))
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
                                .gap_1p5()
                                .pl_1()
                                .text_size(px(13.0))
                                .line_height(px(20.0))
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
                                .text_size(px(13.0))
                                .line_height(px(20.0))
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
                                    .px_2p5()
                                    .py_1()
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
                                .p_2p5()
                                .font_family(MONO_FONT_FAMILY)
                                .text_xs()
                                .line_height(px(18.0))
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

fn render_empty_diff(palette: &'static ThemePalette) -> gpui::Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .px_6()
        .child(
            div()
                .size(px(36.0))
                .rounded_full()
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_center()
                .font_family(MONO_FONT_FAMILY)
                .text_sm()
                .text_color(rgb(palette.fg4))
                .child("±"),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child("변경된 파일이 없습니다"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child("에이전트가 파일을 수정하거나 체크포인트가 생성되면 여기에 표시됩니다."),
        )
}

fn render_file_row(
    ix: usize,
    file: &DiffFileEntry,
    is_sel: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<DiffPane>,
) -> gpui::Div {
    let tone_hex = change_tone_hex(file.change, palette);
    let (dir, name) = split_file_path(&file.path);

    div()
        .h(px(30.0))
        .w_full()
        .px(px(4.0))
        .py(px(1.5))
        .border_b_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .id(("diff-file", ix))
                .h_full()
                .w_full()
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2()
                .text_xs()
                .cursor_pointer()
                .bg(if is_sel {
                    rgb(palette.s2)
                } else {
                    crate::theme::transparent()
                })
                .hover(|s| s.bg(rgb(palette.s2)))
                .active(|s| s.bg(rgb(palette.s3)))
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.select_file(ix, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .overflow_hidden()
                        .child(
                            div()
                                .size(px(18.0))
                                .flex_shrink_0()
                                .rounded_sm()
                                .bg(palette.tint_bg(tone_hex))
                                .border_1()
                                .border_color(palette.tint_border(tone_hex))
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(MONO_FONT_FAMILY)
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
                                .gap_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(
                                    div()
                                        .min_w(px(64.0))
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
                        .gap_1p5()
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

fn render_virtual_row(
    ix: usize,
    row: &VirtualDiffRow,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    match row {
        VirtualDiffRow::FileHeader {
            path,
            previous_path,
            change,
            additions,
            deletions,
            ..
        } => {
            let tone_hex = change_tone_hex(*change, palette);
            let display_path = match previous_path {
                Some(prev) => format!("{prev} → {path}"),
                None => path.clone(),
            };
            div()
                .id(("diff-row", ix))
                .h(px(22.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2p5()
                .bg(rgb(palette.s1))
                .border_t_1()
                .border_b_1()
                .border_color(rgba(palette.line2))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(MONO_FONT_FAMILY)
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(tone_hex))
                                .child(change_badge(*change)),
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
                        .gap_1p5()
                        .font_family(MONO_FONT_FAMILY)
                        .child(
                            div()
                                .text_color(rgb(palette.diff_add))
                                .child(format!("+{additions}")),
                        )
                        .child(
                            div()
                                .text_color(rgb(palette.diff_del))
                                .child(format!("−{deletions}")),
                        ),
                )
        }
        VirtualDiffRow::BinaryNotice { path, .. } => div()
            .id(("diff-row", ix))
            .h(px(22.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .px_3()
            .bg(rgb(palette.s1))
            .text_xs()
            .text_color(rgb(palette.fg3))
            .child(format!("바이너리 파일: {path}")),
        VirtualDiffRow::HunkHeader { header, .. } => div()
            .id(("diff-row", ix))
            .h(px(22.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .px_2p5()
            .bg(rgba(palette.diff_hunk_bg))
            .border_b_1()
            .border_color(rgba(palette.line))
            .text_xs()
            .font_family(MONO_FONT_FAMILY)
            .text_color(rgb(palette.running))
            .whitespace_nowrap()
            .child(header.clone()),
        VirtualDiffRow::Line {
            kind,
            old_line,
            new_line,
            content,
            ..
        } => {
            let (bg, fg, sign_fg, prefix): (Rgba, Rgba, Rgba, &str) = match kind {
                ProtoLineKind::Addition => (
                    rgba(palette.diff_add_bg),
                    rgb(palette.diff_add),
                    rgb(palette.diff_add),
                    "+",
                ),
                ProtoLineKind::Deletion => (
                    rgba(palette.diff_del_bg),
                    rgb(palette.diff_del),
                    rgb(palette.diff_del),
                    "−",
                ),
                ProtoLineKind::NoNewlineMeta => {
                    (rgb(palette.s1), rgb(palette.fg3), rgb(palette.fg4), "\\")
                }
                ProtoLineKind::Context => {
                    (rgb(palette.sunk), rgb(palette.fg2), rgb(palette.fg4), " ")
                }
            };
            let old_num = old_line
                .map(|n| format!("{n:>4}"))
                .unwrap_or_else(|| "    ".to_string());
            let new_num = new_line
                .map(|n| format!("{n:>4}"))
                .unwrap_or_else(|| "    ".to_string());

            div()
                .id(("diff-row", ix))
                .h(px(22.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .bg(bg)
                .text_xs()
                .font_family(MONO_FONT_FAMILY)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .h_full()
                        .px_2()
                        .border_r_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg4))
                        .child(old_num)
                        .child(new_num),
                )
                .child(
                    div()
                        .w(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(sign_fg)
                        .child(prefix),
                )
                .child(
                    div()
                        .flex_1()
                        .pr_2()
                        .text_color(fg)
                        .whitespace_nowrap()
                        .child(content.clone()),
                )
        }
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
            change: DiffChange::Modify,
            additions: 4,
            deletions: 1,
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
            change: DiffChange::Add,
            additions: 12,
            deletions: 0,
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
            },
            SessionGitStatusFile {
                path: "notes.md".to_string(),
                status: "??".to_string(),
            },
            SessionGitStatusFile {
                path: "old.txt".to_string(),
                status: "D".to_string(),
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
        assert_eq!(InspectorTab::Workbench.body(empty), InspectorBody::Browser);
        assert_eq!(InspectorTab::Workbench.body(!empty), InspectorBody::Browser);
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
}
