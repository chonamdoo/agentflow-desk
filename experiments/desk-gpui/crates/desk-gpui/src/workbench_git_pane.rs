use crate::theme::{border, component_size, dim};
use crate::ui_components::{
    render_fill_column, render_fill_column_compact, render_mono_caption, render_wrap_row_tight,
};
use desk_ui_kit::lang_format;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::pty::{PtyClient, PtyEvent};
use desk_protocol::types::SessionGitStatusResponse;
use desk_protocol::{
    DeskClient, GitCommitRequest, GitPushRequest, GithubConnectionStatus, GithubIssueRecord,
    GithubPrRecord, GithubSyncStatusRecord, UpsertGithubIssueRequest,
};
use gpui::{
    App, Bounds, ContentMask, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled,
    StyledText, TextRun, UTF16Selection, UnderlineStyle, Window, div, prelude::*, px, rgb, rgba,
    size,
};
use tokio::runtime::Runtime;

use crate::composer::ComposerBuffer;
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, danger_pill_colors, opacity,
    panel_border, primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::nara::{NaraDisplayLang, PartState, nara_view_with_slots};
use crate::ui_components::{ChildLayoutProbe, probe_div_children, render_block_scroll_viewport};

fn evaluate_github_response_guard(
    current_gen: u64,
    req_gen: u64,
    current_pid: Option<&str>,
    expected_pid: Option<&str>,
) -> (bool, bool) {
    if current_gen != req_gen {
        return (false, false);
    }
    if current_pid != expected_pid {
        return (true, false);
    }
    (true, true)
}

fn evaluate_mutation_response_guard(
    current_gen: u64,
    req_gen: u64,
    current_pid: Option<&str>,
    expected_pid: Option<&str>,
    current_sid: Option<&str>,
    expected_sid: Option<&str>,
) -> (bool, bool) {
    if current_gen != req_gen {
        return (false, false);
    }
    if current_pid != expected_pid || current_sid != expected_sid {
        return (true, false);
    }
    (true, true)
}

const MAX_TERMINAL_LINES: usize = 500;
const MAX_TERMINAL_LINE_BYTES: usize = 4096;
const MAX_TERMINAL_SCROLLBACK_BYTES: usize = 256 * 1024;
const MAX_GITHUB_LIST_ITEMS: usize = 200;
const MAX_CSI_PARAM_BYTES: usize = 64;
const ANSI_BASE_COLORS: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkbenchSectionTab {
    #[default]
    GitAndGithub,
    Terminal,
}

impl WorkbenchSectionTab {
    pub const ALL: [Self; 2] = [Self::GitAndGithub, Self::Terminal];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::GitAndGithub => "Git · GitHub",
            Self::Terminal => lang.text("터미널", "Terminal"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WbField {
    CommitMsg,
    IssueTitle,
    TerminalLine,
}

fn set_composer(buf: &mut ComposerBuffer, value: &str) {
    *buf = ComposerBuffer::new();
    if !value.is_empty() {
        buf.replace_text_in_range(None, value);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerminalStyle {
    pub fg: Option<u8>,
    pub bg: Option<u8>,
}

impl TerminalStyle {
    fn is_default(self) -> bool {
        self.fg.is_none() && self.bg.is_none()
    }

    fn apply_sgr(&mut self, params: &str) {
        if params
            .bytes()
            .any(|b| !(b.is_ascii_digit() || b == b';' || b == b':'))
        {
            return;
        }
        let groups: Vec<Vec<Option<u32>>> = params
            .split(';')
            .map(|group| group.split(':').map(parse_sgr_number).collect())
            .collect();
        let mut i = 0;
        while i < groups.len() {
            let group = &groups[i];
            i += 1;
            let Some(code) = sgr_value(group) else {
                continue;
            };
            if group.len() > 1 {
                if matches!(code, 38 | 48 | 58) {
                    self.apply_extended_color(code, &group[1..]);
                }
                continue;
            }
            match code {
                0 => *self = Self::default(),
                30..=37 => self.fg = ansi_index(code - 30),
                90..=97 => self.fg = ansi_index(code - 90 + 8),
                39 => self.fg = None,
                40..=47 => self.bg = ansi_index(code - 40),
                100..=107 => self.bg = ansi_index(code - 100 + 8),
                49 => self.bg = None,
                38 | 48 | 58 => {
                    let arity = match groups.get(i).map(Vec::as_slice).and_then(sgr_value) {
                        Some(5) => 2,
                        Some(2) => 4,
                        _ => 1,
                    };
                    let end = (i + arity).min(groups.len());
                    let args: Vec<Option<u32>> = groups[i..end]
                        .iter()
                        .map(Vec::as_slice)
                        .map(sgr_value)
                        .collect();
                    i = end;
                    self.apply_extended_color(code, &args);
                }
                _ => {}
            }
        }
    }

    fn apply_extended_color(&mut self, code: u32, args: &[Option<u32>]) {
        let Some(color) = extended_color(args) else {
            return;
        };
        match code {
            38 => self.fg = color,
            48 => self.bg = color,
            _ => {}
        }
    }
}

fn extended_color(args: &[Option<u32>]) -> Option<Option<u8>> {
    let is_channel = |v: &Option<u32>| v.is_some_and(|n| n <= 255);
    match args {
        [Some(5), Some(n)] if *n <= 255 => Some(ansi_index(*n)),
        [Some(2), rest @ ..]
            if matches!(rest.len(), 3 | 4) && rest[rest.len() - 3..].iter().all(is_channel) =>
        {
            Some(None)
        }
        _ => None,
    }
}

fn parse_sgr_number(part: &str) -> Option<u32> {
    if part.is_empty() {
        Some(0)
    } else {
        part.parse::<u32>().ok()
    }
}

fn sgr_value(group: &[Option<u32>]) -> Option<u32> {
    group.first().copied().flatten()
}

fn ansi_index(n: u32) -> Option<u8> {
    u8::try_from(n)
        .ok()
        .filter(|v| u32::from(*v) < ANSI_BASE_COLORS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpan {
    pub range: Range<usize>,
    pub style: TerminalStyle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalLine {
    pub text: String,
    pub spans: Vec<TerminalSpan>,
}

impl TerminalLine {
    fn push_char(&mut self, c: char, style: TerminalStyle) {
        let start = self.text.len();
        self.text.push(c);
        let end = self.text.len();
        if style.is_default() {
            return;
        }
        match self.spans.last_mut() {
            Some(last) if last.style == style && last.range.end == start => last.range.end = end,
            _ => self.spans.push(TerminalSpan {
                range: start..end,
                style,
            }),
        }
    }

    fn pop_char(&mut self) {
        if self.text.pop().is_some() {
            let len = self.text.len();
            while let Some(last) = self.spans.last_mut() {
                if last.range.start >= len {
                    self.spans.pop();
                } else {
                    last.range.end = last.range.end.min(len);
                    break;
                }
            }
        }
    }

    fn clear(&mut self) {
        self.text.clear();
        self.spans.clear();
    }

    fn shrink_to_fit(&mut self) {
        self.text.shrink_to_fit();
        self.spans.shrink_to_fit();
    }

    fn retained_bytes(&self) -> usize {
        self.text.capacity().saturating_add(
            self.spans
                .capacity()
                .saturating_mul(std::mem::size_of::<TerminalSpan>()),
        )
    }

    pub fn highlights(&self, palette: &ThemePalette) -> Vec<(Range<usize>, HighlightStyle)> {
        self.spans
            .iter()
            .map(|span| {
                let (fg, bg) = palette.terminal_run_colors(span.style.fg, span.style.bg);
                (
                    span.range.clone(),
                    HighlightStyle {
                        color: Some(rgb(fg).into()),
                        background_color: bg.map(|hex| rgb(hex).into()),
                        ..Default::default()
                    },
                )
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct TerminalScreenBuffer {
    lines: VecDeque<TerminalLine>,
    current_line: TerminalLine,
    total_bytes: usize,
    escape_state: EscapeParseState,
    pending_cr: bool,
    style: TerminalStyle,
    csi_params: String,
    csi_overflow: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscapeParseState {
    Normal,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

impl Default for TerminalScreenBuffer {
    fn default() -> Self {
        Self {
            lines: VecDeque::new(),
            current_line: TerminalLine::default(),
            total_bytes: 0,
            escape_state: EscapeParseState::Normal,
            pending_cr: false,
            style: TerminalStyle::default(),
            csi_params: String::new(),
            csi_overflow: false,
        }
    }
}

impl TerminalScreenBuffer {
    pub fn push_output(&mut self, chunk: &str) {
        for ch in chunk.chars() {
            match self.escape_state {
                EscapeParseState::Normal => match ch {
                    '\u{001b}' => self.escape_state = EscapeParseState::Esc,
                    '\r' => {
                        self.pending_cr = true;
                    }
                    '\n' => {
                        self.pending_cr = false;
                        self.commit_current_line();
                    }
                    '\u{0008}' => {
                        if !self.pending_cr {
                            self.current_line.pop_char();
                        }
                    }
                    c if c.is_control() && c != '\t' => {}
                    c => {
                        if std::mem::take(&mut self.pending_cr) {
                            self.current_line.clear();
                        }
                        if self.current_line.text.len() + c.len_utf8() <= MAX_TERMINAL_LINE_BYTES {
                            self.current_line.push_char(c, self.style);
                        }
                    }
                },
                EscapeParseState::Esc => match ch {
                    '[' => {
                        self.csi_params.clear();
                        self.csi_overflow = false;
                        self.escape_state = EscapeParseState::Csi;
                    }
                    ']' => self.escape_state = EscapeParseState::Osc,
                    _ => self.escape_state = EscapeParseState::Normal,
                },
                EscapeParseState::Csi => {
                    if ('@'..='~').contains(&ch) {
                        if ch == 'm' && !self.csi_overflow {
                            self.style.apply_sgr(&self.csi_params);
                        }
                        self.csi_params.clear();
                        self.escape_state = EscapeParseState::Normal;
                    } else if self.csi_params.len() + ch.len_utf8() <= MAX_CSI_PARAM_BYTES {
                        self.csi_params.push(ch);
                    } else {
                        self.csi_overflow = true;
                    }
                }
                EscapeParseState::Osc => match ch {
                    '\u{0007}' => self.escape_state = EscapeParseState::Normal,
                    '\u{001b}' => self.escape_state = EscapeParseState::OscEsc,
                    _ => {}
                },
                EscapeParseState::OscEsc => {
                    self.escape_state = EscapeParseState::Normal;
                }
            }
        }
    }

    fn commit_current_line(&mut self) {
        let mut finished = std::mem::take(&mut self.current_line);
        finished.shrink_to_fit();
        self.total_bytes = self.total_bytes.saturating_add(finished.retained_bytes());
        self.lines.push_back(finished);
        while self.lines.len() > MAX_TERMINAL_LINES
            || self.total_bytes > MAX_TERMINAL_SCROLLBACK_BYTES
        {
            if let Some(removed) = self.lines.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(removed.retained_bytes());
            } else {
                break;
            }
        }
    }

    pub fn visible_styled_lines(&self, max_lines: usize) -> Vec<TerminalLine> {
        let mut out: Vec<TerminalLine> = self
            .lines
            .iter()
            .rev()
            .take(max_lines.saturating_sub(1))
            .cloned()
            .collect();
        out.reverse();
        if !self.current_line.text.is_empty() || out.is_empty() {
            out.push(self.current_line.clone());
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn visible_lines(&self, max_lines: usize) -> Vec<String> {
        self.visible_styled_lines(max_lines)
            .into_iter()
            .map(|line| line.text)
            .collect()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.current_line.clear();
        self.total_bytes = 0;
        self.escape_state = EscapeParseState::Normal;
        self.pending_cr = false;
        self.style = TerminalStyle::default();
        self.csi_params.clear();
        self.csi_overflow = false;
    }

    #[cfg(test)]
    pub(crate) fn buffer_stats(&self) -> (usize, usize, usize) {
        (
            self.lines.len(),
            self.total_bytes,
            self.current_line.text.len(),
        )
    }
}

/// Converts a GPUI keystroke into raw PTY bytes when direct terminal focus is active.
pub fn keystroke_to_pty_input(key: &str, key_char: Option<&str>, ctrl: bool) -> Option<String> {
    if ctrl {
        return match key {
            "c" => Some("\u{0003}".to_string()),
            "d" => Some("\u{0004}".to_string()),
            "l" => Some("\u{000c}".to_string()),
            "z" => Some("\u{001a}".to_string()),
            _ => None,
        };
    }
    match key {
        "enter" => Some("\r".to_string()),
        "backspace" => Some("\u{007f}".to_string()),
        "tab" => Some("\t".to_string()),
        "escape" => Some("\u{001b}".to_string()),
        "up" => Some("\u{001b}[A".to_string()),
        "down" => Some("\u{001b}[B".to_string()),
        "right" => Some("\u{001b}[C".to_string()),
        "left" => Some("\u{001b}[D".to_string()),
        _ => key_char.map(ToString::to_string),
    }
}

/// Maps a GitHub PR state or review decision to a Korean label and [`StatusTone`].
pub fn github_pr_badge(
    state: &str,
    review_decision: &str,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    if state.eq_ignore_ascii_case("merged") {
        return (lang.text("병합됨", "Merged"), StatusTone::Merged);
    }
    if state.eq_ignore_ascii_case("closed") {
        return (lang.text("닫힘", "Closed"), StatusTone::Idle);
    }
    if state.eq_ignore_ascii_case("draft") {
        return (lang.text("초안", "Draft"), StatusTone::Idle);
    }
    match review_decision.trim().to_ascii_uppercase().as_str() {
        "APPROVED" => (lang.text("승인됨", "Approved"), StatusTone::Done),
        "CHANGES_REQUESTED" => (
            lang.text("수정 요청", "Changes requested"),
            StatusTone::Failed,
        ),
        _ => (lang.text("열림", "Open"), StatusTone::Running),
    }
}

/// Callbacks connecting [`WorkbenchGitPane`] actions back to host diff/status refresh.
#[derive(Clone, Default)]
pub struct WorkbenchGitCallbacks {
    pub on_git_mutated: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Native GPUI Workbench pane for Git Commit/Push, GitHub Issues/PRs, and `/ws/pty` Terminal.
pub struct WorkbenchGitPane {
    pub focus_handle: FocusHandle,
    pub display_lang: NaraDisplayLang,
    theme_mode: ThemeMode,
    runtime: Arc<Runtime>,
    client: Option<DeskClient>,
    project_id: Option<String>,
    session_id: Option<String>,
    git_status: Option<SessionGitStatusResponse>,
    active_tab: WorkbenchSectionTab,
    github_conn: Option<GithubConnectionStatus>,
    issues_sync: Option<GithubSyncStatusRecord>,
    prs_sync: Option<GithubSyncStatusRecord>,
    issues_error: Option<String>,
    prs_error: Option<String>,
    github_request_gen: u64,
    mutation_request_gen: u64,
    issues: Vec<GithubIssueRecord>,
    prs: Vec<GithubPrRecord>,
    force_with_lease: bool,
    capabilities: Option<desk_protocol::Capabilities>,
    af_gc_reason: Option<String>,
    af_gc_run_id: Option<String>,
    busy: bool,
    error_message: Option<String>,
    status_message: Option<String>,
    pty_client: Option<PtyClient>,
    pty_id: Option<String>,
    pty_pid: Option<u32>,
    pty_connected: bool,
    pty_direct_focus: bool,
    pty_gen: u64,
    terminal_buf: TerminalScreenBuffer,
    commit_composer: ComposerBuffer,
    issue_title_composer: ComposerBuffer,
    terminal_line_composer: ComposerBuffer,
    active_field: Option<WbField>,
    field_bounds: [Option<Bounds<Pixels>>; 3],
    field_caret_x: [Option<Pixels>; 3],
    main_scroll: ScrollHandle,
    terminal_scroll: ScrollHandle,
    github_dirty: bool,
    github_loading: bool,
    callbacks: WorkbenchGitCallbacks,
    pub(crate) layout_probe: Option<ChildLayoutProbe>,
}

fn format_af_gc_outcome(
    res: Result<desk_protocol::AfOperationResult, String>,
    lang: NaraDisplayLang,
) -> Result<&'static str, String> {
    match res {
        Ok(op) if op.code == 0 && !op.timed_out => Ok(lang.text(
            "워크트리 정리(GC)를 완료했습니다.",
            "Worktree cleanup (GC) completed.",
        )),
        Ok(op) if op.timed_out => Err(lang
            .text(
                "워크트리 정리(GC) 시간이 초과되었습니다.",
                "Worktree cleanup (GC) timed out.",
            )
            .to_string()),
        Ok(op) => Err(if !op.stderr.trim().is_empty() {
            op.stderr.trim().to_string()
        } else if !op.stdout.trim().is_empty() {
            op.stdout.trim().to_string()
        } else {
            lang_format!(
                lang,
                "워크트리 정리에 실패했습니다 (종료 코드 {}).",
                "Worktree cleanup failed (exit code {}).",
                op.code
            )
        }),
        Err(err) => Err(err),
    }
}

impl WorkbenchGitPane {
    /// Creates a new [`WorkbenchGitPane`] bound to the shared Tokio runtime.
    pub fn new(
        cx: &mut Context<Self>,
        runtime: Arc<Runtime>,
        callbacks: WorkbenchGitCallbacks,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            display_lang: NaraDisplayLang::Ko,
            theme_mode: ThemeMode::Dark,
            runtime,
            client: None,
            project_id: None,
            session_id: None,
            git_status: None,
            active_tab: WorkbenchSectionTab::GitAndGithub,
            github_conn: None,
            issues_sync: None,
            prs_sync: None,
            issues_error: None,
            prs_error: None,
            github_request_gen: 0,
            mutation_request_gen: 0,
            issues: Vec::new(),
            prs: Vec::new(),
            force_with_lease: false,
            capabilities: None,
            af_gc_reason: None,
            af_gc_run_id: None,
            busy: false,
            error_message: None,
            status_message: None,
            pty_client: None,
            pty_id: None,
            pty_pid: None,
            pty_connected: false,
            pty_direct_focus: false,
            pty_gen: 0,
            terminal_buf: TerminalScreenBuffer::default(),
            commit_composer: ComposerBuffer::new(),
            issue_title_composer: ComposerBuffer::new(),
            terminal_line_composer: ComposerBuffer::new(),
            active_field: None,
            field_bounds: [None, None, None],
            field_caret_x: [None, None, None],
            main_scroll: ScrollHandle::new(),
            terminal_scroll: ScrollHandle::new(),
            github_dirty: false,
            github_loading: false,
            callbacks,
            layout_probe: None,
        }
    }

    fn probe_children(&self, tag: &'static str, el: gpui::Div) -> gpui::Div {
        probe_div_children(self.layout_probe.as_ref(), tag, el)
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_af_gc_capability(
        &mut self,
        capabilities: Option<desk_protocol::Capabilities>,
        reason: Option<String>,
        run_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.capabilities != capabilities
            || self.af_gc_reason != reason
            || self.af_gc_run_id != run_id
        {
            self.capabilities = capabilities;
            self.af_gc_reason = reason;
            self.af_gc_run_id = run_id;
            cx.notify();
        }
    }

    fn run_af_gc(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        if !desk_protocol::is_capability_available(
            self.capabilities.as_ref(),
            desk_protocol::CapabilityId::AfGcRun,
        ) {
            let reason = self.af_gc_reason.as_deref().unwrap_or(lang.text(
                "이 서버에서 af gc 기능을 사용할 수 없습니다.",
                "af gc is unavailable on this server.",
            ));
            self.error_message = Some(reason.to_string());
            cx.notify();
            return;
        }
        let (Some(client), Some(pid), Some(run_id)) = (
            self.client.clone(),
            self.project_id.clone(),
            self.af_gc_run_id.clone(),
        ) else {
            self.error_message = Some(
                lang.text(
                    "정리할 af 실행 정보를 찾을 수 없습니다.",
                    "No af run is available to clean up.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let (req_gen, expected_pid, expected_sid) = self.begin_mutation(cx);
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .post_af_gc(&pid, &run_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if !apply {
                        cx.notify();
                        return;
                    }
                    match format_af_gc_outcome(res, lang) {
                        Ok(msg) => {
                            pane.error_message = None;
                            pane.status_message = Some(msg.to_string());
                        }
                        Err(err) => {
                            pane.error_message = Some(lang_format!(
                                lang,
                                "워크트리 정리 실패: {err}",
                                "Worktree cleanup failed: {err}"
                            ));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn set_tab(&mut self, tab: WorkbenchSectionTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            if tab == WorkbenchSectionTab::GitAndGithub && self.github_dirty && !self.github_loading
            {
                self.reload_github(cx);
            } else {
                cx.notify();
            }
        }
    }

    pub fn set_context(
        &mut self,
        client: Option<DeskClient>,
        project_id: Option<String>,
        session_id: Option<String>,
        git_status: Option<SessionGitStatusResponse>,
        cx: &mut Context<Self>,
    ) {
        let project_changed = self.project_id != project_id;
        let session_changed = self.session_id != session_id;
        let connection_changed = match (&self.client, &client) {
            (Some(old), Some(new)) => !old.gate().same_connection(new.gate()),
            (None, None) => false,
            _ => true,
        };
        self.client = client;
        self.project_id = project_id;
        self.session_id = session_id;
        self.git_status = git_status;
        if session_changed || project_changed || connection_changed {
            self.mutation_request_gen = self.mutation_request_gen.wrapping_add(1);
            self.busy = false;
            self.reset_terminal();
            self.error_message = None;
            self.status_message = None;
        }
        if project_changed {
            self.github_request_gen = self.github_request_gen.wrapping_add(1);
            self.github_loading = false;
            self.issues.clear();
            self.prs.clear();
            self.issues_sync = None;
            self.prs_sync = None;
            self.issues_error = None;
            self.prs_error = None;
            self.github_dirty = self.project_id.is_some();
        } else if connection_changed && self.client.is_some() && self.project_id.is_some() {
            self.github_request_gen = self.github_request_gen.wrapping_add(1);
            self.github_loading = false;
            self.issues_sync = None;
            self.prs_sync = None;
            self.issues_error = None;
            self.prs_error = None;
            self.github_dirty = true;
        }
        cx.notify();
    }

    /// Seeds fixture state for deterministic tests and layout measurement.
    #[allow(dead_code)]
    pub fn seed_fixtures(
        &mut self,
        git_status: Option<SessionGitStatusResponse>,
        issues: Vec<GithubIssueRecord>,
        prs: Vec<GithubPrRecord>,
        terminal_lines: &[&str],
    ) {
        self.git_status = git_status;
        self.issues = issues;
        self.prs = prs;
        self.terminal_buf.clear();
        for line in terminal_lines {
            self.terminal_buf.push_output(line);
            self.terminal_buf.push_output("\n");
        }
    }

    pub fn reload_github(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let pid = self.project_id.clone();
        self.github_request_gen = self.github_request_gen.wrapping_add(1);
        let req_gen = self.github_request_gen;
        let expected_pid = pid.clone();
        self.github_dirty = false;
        self.github_loading = true;
        self.error_message = None;
        self.issues_error = None;
        self.prs_error = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let conn = client.get_github_connection_status().await;
            let project_data = match pid.as_deref() {
                Some(project_id) => Some((
                    client.list_project_github_issues_response(project_id).await,
                    client.list_project_github_prs_response(project_id).await,
                )),
                None => None,
            };
            let _ = tx.send((conn, project_data)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((conn, project_data)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_loading, apply) = evaluate_github_response_guard(
                        pane.github_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                    );
                    if !clear_loading {
                        return;
                    }
                    pane.github_loading = false;
                    if !apply {
                        cx.notify();
                        return;
                    }
                    if let Ok(c) = conn {
                        pane.github_conn = Some(c);
                    }
                    if let Some((issues_res, prs_res)) = project_data {
                        match issues_res {
                            Ok(mut resp) => {
                                if let Some(c) = resp.connection {
                                    pane.github_conn = Some(c);
                                }
                                if resp.sync.is_some() {
                                    pane.issues_sync = resp.sync;
                                }
                                resp.issues.truncate(MAX_GITHUB_LIST_ITEMS);
                                pane.issues = resp.issues;
                                pane.issues_error = None;
                            }
                            Err(err) => {
                                pane.issues_error = Some(err.to_string());
                            }
                        }
                        match prs_res {
                            Ok(mut resp) => {
                                if let Some(c) = resp.connection {
                                    pane.github_conn = Some(c);
                                }
                                if resp.sync.is_some() {
                                    pane.prs_sync = resp.sync;
                                }
                                resp.prs.truncate(MAX_GITHUB_LIST_ITEMS);
                                pane.prs = resp.prs;
                                pane.prs_error = None;
                            }
                            Err(err) => {
                                pane.prs_error = Some(err.to_string());
                            }
                        }
                        pane.error_message =
                            pane.issues_error.clone().or_else(|| pane.prs_error.clone());
                    }
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |pane, _| {
                    if pane.github_request_gen == req_gen {
                        pane.github_loading = false;
                    }
                });
            }
        })
        .detach();
    }

    fn field_index(field: WbField) -> usize {
        match field {
            WbField::CommitMsg => 0,
            WbField::IssueTitle => 1,
            WbField::TerminalLine => 2,
        }
    }

    fn composer_for(&self, field: WbField) -> &ComposerBuffer {
        match field {
            WbField::CommitMsg => &self.commit_composer,
            WbField::IssueTitle => &self.issue_title_composer,
            WbField::TerminalLine => &self.terminal_line_composer,
        }
    }

    fn composer_for_mut(&mut self, field: WbField) -> &mut ComposerBuffer {
        match field {
            WbField::CommitMsg => &mut self.commit_composer,
            WbField::IssueTitle => &mut self.issue_title_composer,
            WbField::TerminalLine => &mut self.terminal_line_composer,
        }
    }

    fn focus_field(&mut self, field: WbField, window: &mut Window, cx: &mut Context<Self>) {
        self.active_field = Some(field);
        self.pty_direct_focus = false;
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn begin_mutation(&mut self, cx: &mut Context<Self>) -> (u64, Option<String>, Option<String>) {
        self.mutation_request_gen = self.mutation_request_gen.wrapping_add(1);
        let req_gen = self.mutation_request_gen;
        let expected_pid = self.project_id.clone();
        let expected_sid = self.session_id.clone();
        self.busy = true;
        self.error_message = None;
        cx.notify();
        (req_gen, expected_pid, expected_sid)
    }

    fn git_commit(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let Some(sid) = self.session_id.clone() else {
            self.error_message = Some(
                lang.text("활성 세션이 없습니다.", "There is no active session.")
                    .to_string(),
            );
            cx.notify();
            return;
        };
        let message = self.commit_composer.text().trim().to_string();
        if message.is_empty() {
            self.error_message = Some(
                lang.text("커밋 메시지를 입력해 주세요.", "Enter a commit message.")
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let (req_gen, expected_pid, expected_sid) = self.begin_mutation(cx);
        let req = GitCommitRequest {
            message,
            paths: Vec::new(),
            stage_all: Some(true),
        };
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .git_commit_session(&sid, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if !apply {
                        cx.notify();
                        return;
                    }
                    match res {
                        Ok(r) => {
                            let short: String = r.sha.chars().take(7).collect();
                            set_composer(&mut pane.commit_composer, "");
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "커밋 완료 ({short})",
                                "Committed ({short})"
                            ));
                            if let Some(cb) = &pane.callbacks.on_git_mutated {
                                cb();
                            }
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if apply {
                        pane.error_message = Some(
                            pane.display_lang
                                .text(
                                    "요청 결과를 받지 못했습니다.",
                                    "No result was received for the request.",
                                )
                                .to_string(),
                        );
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn git_push(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let Some(sid) = self.session_id.clone() else {
            self.error_message = Some(
                lang.text("활성 세션이 없습니다.", "There is no active session.")
                    .to_string(),
            );
            cx.notify();
            return;
        };
        let branch = self.git_status.as_ref().and_then(|g| g.branch.clone());
        let req = GitPushRequest {
            remote: Some("origin".to_string()),
            branch,
            force_with_lease: Some(self.force_with_lease),
        };
        let (req_gen, expected_pid, expected_sid) = self.begin_mutation(cx);
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .git_push_session(&sid, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if !apply {
                        cx.notify();
                        return;
                    }
                    match res {
                        Ok(r) => {
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "푸시 완료 ({}{})",
                                "Pushed ({}{})",
                                r.remote,
                                r.branch
                                    .as_deref()
                                    .map(|b| format!("/{b}"))
                                    .unwrap_or_default()
                            ));
                            if let Some(cb) = &pane.callbacks.on_git_mutated {
                                cb();
                            }
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if apply {
                        pane.error_message = Some(
                            pane.display_lang
                                .text(
                                    "요청 결과를 받지 못했습니다.",
                                    "No result was received for the request.",
                                )
                                .to_string(),
                        );
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn sync_github(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let Some(pid) = self.project_id.clone() else {
            self.error_message = Some(
                lang.text("프로젝트를 먼저 선택해 주세요.", "Select a project first.")
                    .to_string(),
            );
            cx.notify();
            return;
        };
        let (req_gen, expected_pid, expected_sid) = self.begin_mutation(cx);
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .sync_project_github(&pid)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if !apply {
                        cx.notify();
                        return;
                    }
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            pane.status_message = Some(
                                pane.display_lang
                                    .text(
                                        "GitHub 이슈/PR 동기화 완료",
                                        "GitHub issues and PRs synced",
                                    )
                                    .to_string(),
                            );
                            pane.reload_github(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if apply {
                        pane.error_message = Some(
                            pane.display_lang
                                .text(
                                    "요청 결과를 받지 못했습니다.",
                                    "No result was received for the request.",
                                )
                                .to_string(),
                        );
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn create_issue(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let Some(pid) = self.project_id.clone() else {
            self.error_message = Some(
                lang.text("프로젝트를 먼저 선택해 주세요.", "Select a project first.")
                    .to_string(),
            );
            cx.notify();
            return;
        };
        let title = self.issue_title_composer.text().trim().to_string();
        if title.is_empty() {
            self.error_message = Some(
                lang.text("이슈 제목을 입력해 주세요.", "Enter an issue title.")
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let req = UpsertGithubIssueRequest {
            title,
            body: None,
            labels: Vec::new(),
            number: None,
        };
        let (req_gen, expected_pid, expected_sid) = self.begin_mutation(cx);
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .upsert_project_github_issue(&pid, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if !apply {
                        cx.notify();
                        return;
                    }
                    match res {
                        Ok(issue) => {
                            pane.error_message = None;
                            set_composer(&mut pane.issue_title_composer, "");
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "이슈 생성됨 (#{})",
                                "Issue created (#{})",
                                issue.number
                            ));
                            pane.reload_github(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if apply {
                        pane.error_message = Some(
                            pane.display_lang
                                .text(
                                    "요청 결과를 받지 못했습니다.",
                                    "No result was received for the request.",
                                )
                                .to_string(),
                        );
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn merge_pr(&mut self, number: i64, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let matched = self.prs.iter().find(|pr| pr.number == number);
        let pr_id = matched
            .and_then(|pr| pr.id.clone())
            .unwrap_or_else(|| number.to_string());
        let head_sha = matched.and_then(|pr| pr.head_sha.clone());
        let pid = self.project_id.clone();
        let (req_gen, expected_pid, expected_sid) = self.begin_mutation(cx);
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .merge_github_pr_with_sha(&pr_id, pid.as_deref(), None, head_sha.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if !apply {
                        cx.notify();
                        return;
                    }
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "PR #{number} 병합 완료",
                                "PR #{number} merged"
                            ));
                            pane.reload_github(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |pane, cx| {
                    let (clear_busy, apply) = evaluate_mutation_response_guard(
                        pane.mutation_request_gen,
                        req_gen,
                        pane.project_id.as_deref(),
                        expected_pid.as_deref(),
                        pane.session_id.as_deref(),
                        expected_sid.as_deref(),
                    );
                    if !clear_busy {
                        return;
                    }
                    pane.busy = false;
                    if apply {
                        pane.error_message = Some(
                            pane.display_lang
                                .text(
                                    "요청 결과를 받지 못했습니다.",
                                    "No result was received for the request.",
                                )
                                .to_string(),
                        );
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn reset_terminal(&mut self) {
        self.pty_gen = self.pty_gen.wrapping_add(1).max(1);
        self.pty_client = None;
        self.pty_connected = false;
        self.pty_id = None;
        self.pty_pid = None;
        self.pty_direct_focus = false;
        self.terminal_buf.clear();
        self.terminal_line_composer = ComposerBuffer::new();
        if self.active_field == Some(WbField::TerminalLine) {
            self.active_field = None;
        }
    }

    fn open_or_attach_pty(&mut self, force_new: bool, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(client) = self.client.clone() else {
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        self.pty_client = None;
        self.pty_connected = false;
        self.pty_gen = self.pty_gen.wrapping_add(1).max(1);
        let expected_gen = self.pty_gen;
        let attach_id = if force_new { None } else { self.pty_id.clone() };
        let session_id = self.session_id.clone();

        let (conn_tx, conn_rx) = async_channel::bounded(1);
        let (ev_tx, ev_rx) = async_channel::unbounded::<PtyEvent>();
        self.runtime.spawn(async move {
            let res = match attach_id.as_deref() {
                Some(pid) => PtyClient::attach_existing(&client, pid, 100, 28).await,
                None => PtyClient::open_new(&client, session_id.as_deref(), 100, 28).await,
            };
            match res {
                Ok((pty, mut rx)) => {
                    let _ = conn_tx.send(Ok(pty)).await;
                    while let Some(ev) = rx.recv().await {
                        if ev_tx.send(ev).await.is_err() {
                            break;
                        }
                    }
                }
                Err(err) => {
                    let _ = conn_tx.send(Err(err.to_string())).await;
                }
            }
        });

        cx.spawn(async move |this, cx| {
            if let Ok(res) = conn_rx.recv().await {
                let alive = this
                    .update(cx, |pane, cx| {
                        if pane.pty_gen != expected_gen {
                            return false;
                        }
                        match res {
                            Ok(pty) => {
                                let info = pty.info().clone();
                                pane.pty_id = Some(info.pty_id.clone());
                                pane.pty_pid = Some(info.pid);
                                pane.pty_connected = true;
                                pane.pty_client = Some(pty);
                                pane.status_message = Some(lang_format!(
                                    pane.display_lang,
                                    "터미널 연결됨 ({}, pid {})",
                                    "Terminal connected ({}, pid {})",
                                    info.pty_id,
                                    info.pid
                                ));
                                cx.notify();
                                true
                            }
                            Err(err) => {
                                pane.error_message = Some(err);
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                if !alive {
                    return;
                }
                while let Ok(ev) = ev_rx.recv().await {
                    let keep = this
                        .update(cx, |pane, cx| {
                            if pane.pty_gen != expected_gen {
                                return false;
                            }
                            pane.apply_pty_event(ev);
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn apply_pty_event(&mut self, ev: PtyEvent) {
        let lang = self.display_lang;
        match ev {
            PtyEvent::Opened { pty_id, pid, .. } => {
                self.pty_id = Some(pty_id);
                self.pty_pid = Some(pid);
                self.pty_connected = true;
            }
            PtyEvent::Output { data, .. } => {
                self.terminal_buf.push_output(&data);
            }
            PtyEvent::Exited { exit_code, .. } => {
                self.pty_connected = false;
                self.pty_client = None;
                self.terminal_buf.push_output(&lang_format!(
                    lang,
                    "\r\n[프로세스 종료: {}]\r\n",
                    "\r\n[Process exited: {}]\r\n",
                    exit_code
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "unknown".to_string())
                ));
            }
            PtyEvent::Error { message } => {
                self.error_message = Some(message);
            }
            PtyEvent::Closed => {
                self.pty_connected = false;
                self.pty_client = None;
            }
            PtyEvent::ScrollbackBoundary { .. } | PtyEvent::Ready { .. } => {}
        }
    }

    fn detach_pty(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        self.pty_gen = self.pty_gen.wrapping_add(1).max(1);
        self.pty_client = None;
        self.pty_connected = false;
        self.status_message = Some(
            lang.text(
                "터미널 연결을 분리했습니다 (세션 유지).",
                "Terminal detached (session kept).",
            )
            .to_string(),
        );
        cx.notify();
    }

    fn kill_pty(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if let Some(pty) = &self.pty_client {
            if let Err(err) = pty.kill() {
                self.error_message = Some(err.to_string());
            } else {
                self.status_message = Some(
                    lang.text("터미널 프로세스를 종료했습니다.", "Terminal process ended.")
                        .to_string(),
                );
            }
        }
        self.pty_gen = self.pty_gen.wrapping_add(1).max(1);
        self.pty_client = None;
        self.pty_id = None;
        self.pty_pid = None;
        self.pty_connected = false;
        cx.notify();
    }

    fn send_terminal_command_line(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let cmd = self.terminal_line_composer.text().to_string();
        let Some(pty) = &self.pty_client else {
            self.error_message = Some(
                lang.text("먼저 터미널을 연결해 주세요.", "Connect a terminal first.")
                    .to_string(),
            );
            cx.notify();
            return;
        };
        if let Err(err) = pty.send_input(format!("{cmd}\r")) {
            self.error_message = Some(err.to_string());
        } else {
            set_composer(&mut self.terminal_line_composer, "");
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.pty_direct_focus
            && let Some(pty) = &self.pty_client
            && let Some(bytes) = keystroke_to_pty_input(
                event.keystroke.key.as_str(),
                event.keystroke.key_char.as_deref(),
                event.keystroke.modifiers.control,
            )
        {
            if let Err(err) = pty.send_input(bytes) {
                self.error_message = Some(err.to_string());
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        let Some(field) = self.active_field else {
            return;
        };
        let ks = &event.keystroke;
        if ks.modifiers.platform || ks.modifiers.control {
            if ks.key.as_str() == "v"
                && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            {
                self.composer_for_mut(field)
                    .replace_text_in_range(None, &text);
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if ks.key.as_str() == "enter" && field == WbField::TerminalLine {
            self.send_terminal_command_line(cx);
            cx.stop_propagation();
            return;
        }
        let buf = self.composer_for_mut(field);
        if buf.is_composing() {
            return;
        }
        match ks.key.as_str() {
            "backspace" => {
                buf.backspace();
                cx.stop_propagation();
                cx.notify();
            }
            "delete" => {
                buf.delete();
                cx.stop_propagation();
                cx.notify();
            }
            "left" => {
                buf.move_left();
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                buf.move_right();
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                buf.move_home();
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                buf.move_end();
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn render_input_box(
        &self,
        id: &'static str,
        field: WbField,
        placeholder: &'static str,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let focused = self.active_field == Some(field) && self.focus_handle.is_focused(window);
        let buf = self.composer_for(field);
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .h(px(component_size::COMPACT_FIELD_HEIGHT))
            .px(px(space::legacy::PX9))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border(px(border::FOCUS))
            .border_color(if focused {
                rgb(palette.ring)
            } else {
                panel_border(palette, false)
            })
            .overflow_hidden()
            .flex()
            .items_center()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_field(field, window, cx);
                }),
            )
            .child(WbFieldHook {
                pane: cx.entity().clone(),
                field,
                palette,
                placeholder,
                text: buf.text().to_string(),
                selected: buf.selected_range(),
                marked: buf.marked_range(),
                focused,
                caret_visible: focused,
            })
    }

    fn render_git_and_github_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let branch = self
            .git_status
            .as_ref()
            .and_then(|g| g.branch.as_deref())
            .unwrap_or("detached");
        let ahead = self.git_status.as_ref().map(|g| g.ahead).unwrap_or(0);
        let behind = self.git_status.as_ref().map(|g| g.behind).unwrap_or(0);
        let changed = self.git_status.as_ref().map(|g| g.files.len()).unwrap_or(0);
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let gh_connected = self.github_conn.as_ref().is_some_and(|c| c.connected);

        let af_gc_available = desk_protocol::is_capability_available(
            self.capabilities.as_ref(),
            desk_protocol::CapabilityId::AfGcRun,
        );
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        self.probe_children(
                            "wb-git-hdr",
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .min_w(px(space::S9U + space::S9U))
                                        .max_w_full()
                                        .flex_1()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(
                                            div()
                                                .min_w(px(space::S9U))
                                                .max_w_full()
                                                .font_family(MONO_FONT_FAMILY)
                                                .text_size(px(type_scale::XS2))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg))
                                                .truncate()
                                                .child(branch.to_string()),
                                        )
                                        .child(render_mono_caption(palette).child(lang_format!(
                                            lang,
                                            "↑{ahead} ↓{behind} · 변경 {changed}",
                                            "↑{ahead} ↓{behind} · {changed} changed"
                                        ))),
                                )
                                .child(
                                    div()
                                        .id("wb-force-lease-toggle")
                                        .flex_shrink_0()
                                        .px(px(space::S2U))
                                        .py(px(space::legacy::PX2_5))
                                        .rounded(px(radius::PILL))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(if self.force_with_lease {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line)
                                        })
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(if self.force_with_lease {
                                            palette.needs
                                        } else {
                                            palette.fg3
                                        }))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.force_with_lease = !this.force_with_lease;
                                            cx.notify();
                                        }))
                                        .child(if self.force_with_lease {
                                            lang.text(
                                                "force-with-lease: 켜짐",
                                                "force-with-lease: on",
                                            )
                                        } else {
                                            "force-with-lease"
                                        }),
                                ),
                        ),
                    )
                    .child(self.render_input_box(
                        "wb-commit-msg",
                        WbField::CommitMsg,
                        lang.text("커밋 메시지 입력", "Commit message"),
                        window,
                        palette,
                        cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id("wb-git-commit-btn")
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .when(self.busy, |d| d.opacity(opacity::MUTED).cursor_default())
                                    .when(!self.busy, |d| d.cursor_pointer())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.busy {
                                            return;
                                        }
                                        this.git_commit(cx);
                                    }))
                                    .child(lang.text("커밋 (Stage All)", "Commit (Stage All)")),
                            )
                            .child(
                                div()
                                    .id("wb-git-push-btn")
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .whitespace_nowrap()
                                    .when(self.busy, |d| d.opacity(opacity::MUTED).cursor_default())
                                    .when(!self.busy, |d| {
                                        d.hover(|s| s.bg(rgb(palette.s3))).cursor_pointer()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.busy {
                                            return;
                                        }
                                        this.git_push(cx);
                                    }))
                                    .child(lang.text("원격 푸시", "Push")),
                            ),
                    ),
            );

        col = col.child(
            div()
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(lang.text("GitHub 저장소", "GitHub repository")),
                        )
                        .child(
                            status_pill(
                                palette,
                                "•",
                                if gh_connected {
                                    lang.text("연결됨", "Connected")
                                } else {
                                    lang.text("오프라인·로컬", "Offline · local")
                                },
                                if gh_connected {
                                    StatusTone::Done
                                } else {
                                    StatusTone::Idle
                                },
                            )
                            .flex_shrink_0(),
                        ),
                )
                .child(
                    div()
                        .id("wb-gh-sync-btn")
                        .px(px(space::legacy::PX9))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .whitespace_nowrap()
                        .when(self.busy, |d| d.opacity(opacity::MUTED).cursor_default())
                        .when(!self.busy, |d| d.cursor_pointer())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.busy {
                                return;
                            }
                            this.sync_github(cx);
                        }))
                        .child(icon_svg(
                            IconName::Refresh,
                            11.5,
                            Hsla::from(rgb(palette.fg2)),
                        ))
                        .child(lang.text("동기화", "Sync")),
                ),
        );

        col = col.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child(format!("Pull Requests ({})", self.prs.len())),
                )
                .child(
                    div()
                        .id("wb-af-gc-btn")
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(if af_gc_available && self.af_gc_run_id.is_some() {
                            palette.fg2
                        } else {
                            palette.fg4
                        }))
                        .when(
                            af_gc_available && self.af_gc_run_id.is_some() && !self.busy,
                            |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_af_gc(cx);
                                    }))
                            },
                        )
                        .child(lang.text("워크트리 정리 (GC)", "Cleanup worktree (GC)")),
                )
                .when_some(
                    self.prs_sync
                        .as_ref()
                        .and_then(|s| s.last_sync_at.as_deref()),
                    |d, ts| {
                        d.child(render_mono_caption(palette).child(lang_format!(
                            lang,
                            "최근 동기화: {ts}",
                            "Last synced: {ts}"
                        )))
                    },
                ),
        );
        if !af_gc_available {
            let reason = self.af_gc_reason.as_deref().unwrap_or(lang.text(
                "이 서버에서 af gc 기능을 사용할 수 없습니다.",
                "af gc is unavailable on this server.",
            ));
            col = col.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .child(reason.to_string()),
            );
        } else if self.af_gc_run_id.is_none() {
            col = col.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .child(lang.text(
                        "정리할 af 실행 정보를 찾을 수 없습니다.",
                        "No af run is available to clean up.",
                    )),
            );
        }
        if let Some(ref err) = self.prs_error {
            col = col.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.needs))
                    .child(lang_format!(
                        lang,
                        "PR 조회 오류: {err}",
                        "Couldn't load PRs: {err}"
                    )),
            );
        }
        if self.prs.is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .p(px(space::S3_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("열려 있는 PR이 없습니다.", "No open PRs.")),
            );
        } else {
            for (ix, pr) in self.prs.iter().enumerate() {
                let (label, tone) = github_pr_badge(&pr.state, &pr.review_decision, lang);
                let num = pr.number;
                let can_merge = pr.state.eq_ignore_ascii_case("open");
                col = col.child(
                    div()
                        .id(("wb-pr-row", ix))
                        .w_full()
                        .p(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1_5U))
                        .child(
                            render_fill_column_compact()
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(
                                            status_pill(palette, "•", label, tone).flex_shrink_0(),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(type_scale::XS2))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(format!("#{num} {}", pr.title)),
                                        ),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("{} → {}", pr.head_branch, pr.base_branch)),
                                ),
                        )
                        .when(can_merge, |d| {
                            d.child(
                                div()
                                    .id(("wb-pr-merge", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(palette.tint_bg(palette.merged))
                                    .border_1()
                                    .border_color(palette.tint_border(palette.merged))
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.merged))
                                    .whitespace_nowrap()
                                    .when(self.busy, |d| d.opacity(opacity::MUTED).cursor_default())
                                    .when(!self.busy, |d| d.cursor_pointer())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.busy {
                                            return;
                                        }
                                        this.merge_pr(num, cx);
                                    }))
                                    .child(lang.text("병합", "Merge")),
                            )
                        }),
                );
            }
        }

        col = col
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child(lang_format!(
                                lang,
                                "이슈 ({})",
                                "Issues ({})",
                                self.issues.len()
                            )),
                    )
                    .when_some(
                        self.issues_sync
                            .as_ref()
                            .and_then(|s| s.last_sync_at.as_deref()),
                        |d, ts| {
                            d.child(render_mono_caption(palette).child(lang_format!(
                                lang,
                                "최근 동기화: {ts}",
                                "Last synced: {ts}"
                            )))
                        },
                    ),
            )
            .when_some(self.issues_error.as_deref(), |d, err| {
                d.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.needs))
                        .child(lang_format!(
                            lang,
                            "이슈 조회 오류: {err}",
                            "Couldn't load issues: {err}"
                        )),
                )
            })
            .child(
                render_wrap_row_tight()
                    .child(div().min_w(px(dim::legacy::D160)).flex_1().child(
                        self.render_input_box(
                            "wb-issue-title",
                            WbField::IssueTitle,
                            lang.text("새 이슈 제목 입력", "New issue title"),
                            window,
                            palette,
                            cx,
                        ),
                    ))
                    .child(
                        div()
                            .id("wb-issue-create-btn")
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .when(self.busy, |d| d.opacity(opacity::MUTED).cursor_default())
                            .when(!self.busy, |d| d.cursor_pointer())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.busy {
                                    return;
                                }
                                this.create_issue(cx);
                            }))
                            .child(lang.text("+ 이슈 등록", "+ Create issue")),
                    ),
            );

        for (ix, issue) in self.issues.iter().enumerate() {
            let open = issue.state.eq_ignore_ascii_case("open");
            col = col.child(
                div()
                    .id(("wb-issue-row", ix))
                    .w_full()
                    .p(px(space::legacy::PX9))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        status_pill(
                            palette,
                            "•",
                            if open {
                                lang.text("열림", "Open")
                            } else {
                                lang.text("닫힘", "Closed")
                            },
                            if open {
                                StatusTone::Done
                            } else {
                                StatusTone::Idle
                            },
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(format!("#{} {}", issue.number, issue.title)),
                    ),
            );
        }

        col
    }

    fn render_terminal_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let visible_lines = self.terminal_buf.visible_styled_lines(120);

        let mut term_lines_col = div()
            .w_full()
            .p(px(space::S2_5U))
            .flex()
            .flex_col()
            .gap(px(space::S0_5U));
        for line in visible_lines {
            let highlights = line.highlights(palette);
            let text = if line.text.is_empty() {
                " ".to_string()
            } else {
                line.text
            };
            term_lines_col = term_lines_col.child(
                div()
                    .w_full()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::legacy::LH_16))
                    .text_color(rgb(palette.fg2))
                    .child(StyledText::new(text).with_highlights(highlights)),
            );
        }

        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                status_pill(
                                    palette,
                                    "●",
                                    if self.pty_connected {
                                        lang.text("PTY 연결됨", "PTY connected")
                                    } else {
                                        lang.text("대기 중", "Waiting")
                                    },
                                    if self.pty_connected {
                                        StatusTone::Running
                                    } else {
                                        StatusTone::Idle
                                    },
                                )
                                .flex_shrink_0(),
                            )
                            .when_some(self.pty_id.as_ref(), |d, pid| {
                                d.child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!(
                                            "{pid}{}",
                                            self.pty_pid
                                                .map(|p| format!(" (pid {p})"))
                                                .unwrap_or_default()
                                        )),
                                )
                            }),
                    )
                    .child(
                        self.probe_children(
                            "wb-pty-actions",
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::legacy::PX5))
                                .child(
                                    div()
                                        .id("wb-pty-new-btn")
                                        .flex_shrink_0()
                                        .px(px(space::legacy::PX9))
                                        .py(px(space::legacy::PX4_5))
                                        .rounded(px(radius::SM))
                                        .bg(cta_bg)
                                        .text_color(cta_fg)
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_or_attach_pty(true, cx);
                                        }))
                                        .child(lang.text("+ 새 터미널", "+ New terminal")),
                                )
                                .child(
                                    div()
                                        .id("wb-pty-clear-btn")
                                        .flex_shrink_0()
                                        .px(px(space::S2U))
                                        .py(px(space::legacy::PX4_5))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_color(rgb(palette.fg2))
                                        .text_size(px(type_scale::XS2))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.terminal_buf.clear();
                                            cx.notify();
                                        }))
                                        .child(lang.text("지우기", "Clear")),
                                )
                                .when(self.pty_id.is_some() && !self.pty_connected, |d| {
                                    d.child(
                                        div()
                                            .id("wb-pty-attach-btn")
                                            .flex_shrink_0()
                                            .px(px(space::S2_5U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_or_attach_pty(false, cx);
                                            }))
                                            .child(lang.text("다시 연결", "Reconnect")),
                                    )
                                })
                                .when(self.pty_connected, |d| {
                                    d.child(
                                        div()
                                            .id("wb-pty-detach-btn")
                                            .flex_shrink_0()
                                            .px(px(space::S2U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.detach_pty(cx);
                                            }))
                                            .child(lang.text("분리", "Detach")),
                                    )
                                    .child(
                                        div()
                                            .id("wb-pty-kill-btn")
                                            .flex_shrink_0()
                                            .px(px(space::S2U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .bg(danger_bg)
                                            .border_1()
                                            .border_color(danger_border)
                                            .text_size(px(type_scale::XS2))
                                            .text_color(danger_fg)
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.kill_pty(cx);
                                            }))
                                            .child(lang.text("종료", "End")),
                                    )
                                }),
                        ),
                    ),
            )
            .child(
                nara_view_with_slots(
                    lang.text("터미널 출력", "Terminal output").to_string(),
                    if self.pty_connected {
                        PartState::Running
                    } else {
                        PartState::Idle
                    },
                    lang,
                    self.pty_direct_focus,
                    None,
                    div()
                        .id("wb-pty-surface")
                        .flex_1()
                        .min_w_0()
                        .min_h(px(dim::legacy::D180))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border(px(border::HAIRLINE))
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.active_field = None;
                                this.pty_direct_focus = true;
                                this.focus_handle.focus(window);
                                cx.notify();
                            }),
                        )
                        .child(render_block_scroll_viewport(
                            "wb-pty-scroll",
                            &self.terminal_scroll,
                            term_lines_col,
                        ))
                        .into_any_element(),
                    palette,
                )
                .flex_1()
                .min_h_0()
                .overflow_hidden(),
            )
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(div().min_w(px(dim::legacy::D160)).flex_1().child(
                        self.render_input_box(
                            "wb-pty-cmd-input",
                            WbField::TerminalLine,
                            lang.text("명령어 입력 후 Enter (또는 위 터미널 클릭해 직접 키 입력)", "Type a command and press Enter (or click the terminal above to type directly)"),
                            window,
                            palette,
                            cx,
                        ),
                    ))
                    .child(
                        div()
                            .id("wb-pty-send-btn")
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_terminal_command_line(cx);
                            }))
                            .child(lang.text("전송", "Send")),
                    ),
            )
    }
}

impl Focusable for WorkbenchGitPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for WorkbenchGitPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.active_field?;
        self.composer_for_mut(field)
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.active_field?;
        Some(UTF16Selection {
            range: self.composer_for(field).selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let field = self.active_field?;
        self.composer_for(field).marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.active_field {
            self.composer_for_mut(field).unmark_text();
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
        let Some(field) = self.active_field else {
            return;
        };
        self.composer_for_mut(field)
            .replace_text_in_range(range_utf16, &text.replace('\n', " "));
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
        let Some(field) = self.active_field else {
            return;
        };
        self.composer_for_mut(field).replace_and_mark_text_in_range(
            range_utf16,
            &new_text.replace('\n', " "),
            new_selected_range,
        );
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let ix = self.active_field.map(Self::field_index).unwrap_or(0);
        let base = self.field_bounds[ix].unwrap_or(element_bounds);
        let x = self.field_caret_x[ix].unwrap_or_else(|| base.left() + px(space::S1U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S1U)),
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

impl Render for WorkbenchGitPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.display_lang;
        if self.github_dirty
            && self.active_tab == WorkbenchSectionTab::GitAndGithub
            && !self.github_loading
            && self.client.is_some()
        {
            self.reload_github(cx);
        }
        let palette = ThemePalette::for_mode(self.theme_mode);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut tab_row = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S2_5U))
            .py(px(space::S2U))
            .border_b_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for (ix, tab) in WorkbenchSectionTab::ALL.into_iter().enumerate() {
            let active = self.active_tab == tab;
            tab_row = tab_row.child(
                div()
                    .id(("wb-subtab", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.s1)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_tab(tab, cx);
                    }))
                    .child(tab.label(lang)),
            );
        }

        let mut root = div()
            .id("workbench-git-pane")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.probe_children("wb-tabs", tab_row));

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        } else if let Some(msg) = &self.status_message {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .bg(palette.tint_bg(palette.done))
                    .border_b_1()
                    .border_color(palette.tint_border(palette.done))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.done))
                    .child(msg.clone()),
            );
        }

        match self.active_tab {
            WorkbenchSectionTab::GitAndGithub => {
                let body = div()
                    .w_full()
                    .p(px(space::S2_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(self.render_git_and_github_tab(window, palette, cx));
                root.child(render_fill_column().child(render_block_scroll_viewport(
                    "workbench-git-scroll",
                    &self.main_scroll,
                    body,
                )))
            }
            WorkbenchSectionTab::Terminal => {
                let body = div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .p(px(space::S2_5U))
                    .flex()
                    .flex_col()
                    .child(self.render_terminal_tab(window, palette, cx));
                root.child(body)
            }
        }
    }
}

struct WbFieldHook {
    pane: Entity<WorkbenchGitPane>,
    field: WbField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

impl IntoElement for WbFieldHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for WbFieldHook {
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
            self.text.replace('\n', " ").into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(type_scale::FONT_SANS);
        let mut runs = Vec::new();
        if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
            if m_start > 0 {
                runs.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                runs.push(TextRun {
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
                runs.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
        } else {
            runs.push(TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        let shaped =
            window
                .text_system()
                .shape_line(display, px(type_scale::legacy::T12), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + shaped.x_for_index(cursor_utf8);
        let ix = WorkbenchGitPane::field_index(self.field);
        self.pane.update(cx, |pane, _| {
            pane.field_bounds[ix] = Some(bounds);
            pane.field_caret_x[ix] = Some(caret_x);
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
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(line) = prepaint.take() {
                let origin = gpui::point(bounds.left(), bounds.top() + px(space::S0_5U));
                let _ = line.paint(origin, px(type_scale::legacy::LH_16), window, cx);
                if self.caret_visible {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let caret_x = bounds.left() + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(caret_x, bounds.top() + px(space::S0_5U)),
                            size(px(space::legacy::PX1_5), px(space::S4U)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            }
        });
    }
}

#[cfg(all(unix, feature = "test-support"))]
impl WorkbenchGitPane {
    pub(crate) fn open_test_terminal(&mut self, cx: &mut Context<Self>) {
        self.set_tab(WorkbenchSectionTab::Terminal, cx);
        self.open_or_attach_pty(true, cx);
    }

    pub(crate) fn test_terminal_connected(&self) -> bool {
        self.pty_connected && self.pty_client.is_some()
    }

    pub(crate) fn send_test_command(&mut self, command: &str, cx: &mut Context<Self>) {
        set_composer(&mut self.terminal_line_composer, command);
        self.send_terminal_command_line(cx);
    }

    #[cfg(feature = "gallery-observe")]
    pub(crate) fn commit_message_text(&self) -> &str {
        self.commit_composer.text()
    }

    #[cfg(feature = "gallery-observe")]
    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    #[cfg(feature = "gallery-observe")]
    pub(crate) fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    pub(crate) fn assert_terminal_reset(&self) {
        assert!(!self.pty_connected, "old terminal still connected");
        assert!(self.pty_client.is_none());
        assert!(self.pty_id.is_none());
        assert!(self.pty_pid.is_none());
        assert!(!self.pty_direct_focus);
        assert!(self.terminal_line_composer.text().is_empty());
        assert!(
            self.terminal_buf
                .visible_styled_lines(10)
                .iter()
                .all(|l| l.text.is_empty())
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_buffer_strips_ansi_csi_and_handles_carriage_return() {
        let mut buf = TerminalScreenBuffer::default();
        buf.push_output("\u{001b}[32mok\u{001b}[0m\r\nprogress 10%\rprogress 100%\nnext");
        let lines = buf.visible_lines(10);
        assert_eq!(lines, vec!["ok", "progress 100%", "next"]);
    }

    fn styled(fg: Option<u8>, bg: Option<u8>) -> TerminalStyle {
        TerminalStyle { fg, bg }
    }

    #[test]
    fn terminal_buffer_keeps_sgr_16_color_spans_with_stripped_text() {
        let mut buf = TerminalScreenBuffer::default();
        buf.push_output(
            "\u{001b}[31mred\u{001b}[0m plain \u{001b}[97;40mhi\u{001b}[39;49m end\n\u{001b}[1;92mok\u{001b}[m",
        );
        let lines = buf.visible_styled_lines(10);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "red plain hi end");
        assert_eq!(
            lines[0].spans,
            vec![
                TerminalSpan {
                    range: 0..3,
                    style: styled(Some(1), None),
                },
                TerminalSpan {
                    range: 10..12,
                    style: styled(Some(15), Some(0)),
                },
            ]
        );
        assert_eq!(lines[1].text, "ok");
        assert_eq!(
            lines[1].spans,
            vec![TerminalSpan {
                range: 0..2,
                style: styled(Some(10), None),
            }]
        );
    }

    #[test]
    fn terminal_sgr_maps_every_standard_and_bright_code_to_ansi_16_index() {
        for (offset, base_fg, base_bg) in [(0u8, 30u32, 40u32), (8, 90, 100)] {
            for n in 0..8u8 {
                let mut style = TerminalStyle::default();
                let params = format!("{};{}", base_fg + u32::from(n), base_bg + u32::from(n));
                style.apply_sgr(&params);
                assert_eq!(style, styled(Some(offset + n), Some(offset + n)));
            }
        }
        let mut style = TerminalStyle::default();
        style.apply_sgr("38;5;12;48;5;3");
        assert_eq!(style, styled(Some(12), Some(3)));
        style.apply_sgr("?25");
        assert_eq!(style, styled(Some(12), Some(3)));
        style.apply_sgr("38;5;200;48;2;1;2;3");
        assert_eq!(style, TerminalStyle::default());
        style.apply_sgr("38;5;12;48;5;3");
        style.apply_sgr("39");
        assert_eq!(style, styled(None, Some(3)));
        style.apply_sgr("");
        assert_eq!(style, TerminalStyle::default());
    }

    #[test]
    fn terminal_extended_sgr_colors_are_parsed_atomically_and_never_leak_as_ansi_codes() {
        let green_both = vec![TerminalSpan {
            range: 0..2,
            style: styled(Some(2), None),
        }];
        let green_first = vec![TerminalSpan {
            range: 0..1,
            style: styled(Some(2), None),
        }];
        for (seq, expected) in [
            ("\u{001b}[32mA\u{001b}[48:2::0:0:31mB", &green_both),
            ("\u{001b}[32mA\u{001b}[58;5;31mB", &green_both),
            ("\u{001b}[32mA\u{001b}[38:2:0:0:0:31mB", &green_first),
            ("\u{001b}[32mA\u{001b}[48;2;0;0;31mB", &green_both),
            ("\u{001b}[32mA\u{001b}[38:5:196mB", &green_first),
            ("\u{001b}[32mA\u{001b}[38;5;196mB", &green_first),
            ("\u{001b}[32mA\u{001b}[58:5:41mB", &green_both),
            ("\u{001b}[32mA\u{001b}[58:2::1:2:3mB", &green_both),
            ("\u{001b}[32mA\u{001b}[4:0mB", &green_both),
            ("\u{001b}[32mA\u{001b}[4:3mB", &green_both),
            ("\u{001b}[32mA\u{001b}[38:5:300mB", &green_both),
            ("\u{001b}[32mA\u{001b}[38:2:1:2mB", &green_both),
            ("\u{001b}[32mA\u{001b}[38;2;1;2;999mB", &green_both),
        ] {
            let mut buf = TerminalScreenBuffer::default();
            buf.push_output(seq);
            let line = buf.visible_styled_lines(1).remove(0);
            assert_eq!(line.text, "AB", "{seq:?}");
            assert_eq!(&line.spans, expected, "{seq:?}");
        }

        let mut style = TerminalStyle::default();
        style.apply_sgr("38:5:12;48:5:3");
        assert_eq!(style, styled(Some(12), Some(3)));
        style.apply_sgr("4:0");
        assert_eq!(style, styled(Some(12), Some(3)));
        style.apply_sgr("58:5:1;58;5;2;95");
        assert_eq!(style, styled(Some(13), Some(3)));
        style.apply_sgr("38:2::1:2:3;41");
        assert_eq!(style, styled(None, Some(1)));
        style.apply_sgr("94;48:5:17");
        assert_eq!(style, styled(Some(12), None));
        style.apply_sgr("103;38;2;10;20;30");
        assert_eq!(style, styled(None, Some(11)));
        style.apply_sgr("48;5;7");
        assert_eq!(style, styled(None, Some(7)));
    }

    #[test]
    fn terminal_backspace_trims_only_trailing_spans_in_order() {
        let mut buf = TerminalScreenBuffer::default();
        buf.push_output("\u{001b}[31mab\u{001b}[32mc\u{001b}[33md\u{0008}\u{0008}\u{0008}");
        let line = buf.visible_styled_lines(1).remove(0);
        assert_eq!(line.text, "a");
        assert_eq!(
            line.spans,
            vec![TerminalSpan {
                range: 0..1,
                style: styled(Some(1), None),
            }]
        );
    }

    #[test]
    fn terminal_spans_follow_carriage_return_backspace_and_line_cap() {
        let mut buf = TerminalScreenBuffer::default();
        buf.push_output("\u{001b}[32mold\r\u{001b}[0mnew\n");
        buf.push_output("\u{001b}[33mab\u{0008}\u{0008}\u{0008}\u{001b}[0mc\n");
        buf.push_output("\u{001b}[");
        buf.push_output(&"1;".repeat(MAX_CSI_PARAM_BYTES));
        buf.push_output("31mx\n");
        let lines = buf.visible_styled_lines(10);
        assert_eq!(lines[0].text, "new");
        assert!(lines[0].spans.is_empty());
        assert_eq!(lines[1].text, "c");
        assert!(lines[1].spans.is_empty());
        assert_eq!(lines[2].text, "x");
        assert!(lines[2].spans.is_empty());

        let mut big = TerminalScreenBuffer::default();
        big.push_output("\u{001b}[34m");
        big.push_output(&"y".repeat(MAX_TERMINAL_LINE_BYTES + 10));
        let line = big.visible_styled_lines(1).remove(0);
        assert_eq!(line.text.len(), MAX_TERMINAL_LINE_BYTES);
        assert_eq!(line.spans.len(), 1);
        assert_eq!(line.spans[0].range, 0..MAX_TERMINAL_LINE_BYTES);
    }

    #[test]
    fn terminal_highlights_use_theme_ansi_16_and_meet_min_contrast_in_both_themes() {
        for palette in [&crate::theme::DARK_PALETTE, &crate::theme::LIGHT_PALETTE] {
            let mut raw_used = 0;
            for fg in 0..16u8 {
                for bg in std::iter::once(None).chain((0..16u8).map(Some)) {
                    let line = TerminalLine {
                        text: "ab".into(),
                        spans: vec![TerminalSpan {
                            range: 0..2,
                            style: styled(Some(fg), bg),
                        }],
                    };
                    let highlights = line.highlights(palette);
                    assert_eq!(highlights.len(), 1);
                    let (range, style) = &highlights[0];
                    assert_eq!(*range, 0..2);
                    let surface = bg
                        .map(|i| palette.ansi_16[usize::from(i)])
                        .unwrap_or(palette.sunk);
                    let raw = palette.ansi_16[usize::from(fg)];
                    let (fg_hex, bg_hex) = palette.terminal_run_colors(Some(fg), bg);
                    assert_eq!(style.color, Some(rgb(fg_hex).into()));
                    assert_eq!(
                        style.background_color,
                        bg.map(|i| rgb(palette.ansi_16[usize::from(i)]).into())
                    );
                    assert_eq!(bg_hex, bg.map(|i| palette.ansi_16[usize::from(i)]));
                    let ratio = crate::theme::wcag_contrast_ratio(fg_hex, surface);
                    assert!(
                        ratio >= crate::theme::TERMINAL_MIN_CONTRAST,
                        "mode={:?} fg={fg} bg={bg:?} ratio={ratio:.2}",
                        palette.mode
                    );
                    if crate::theme::wcag_contrast_ratio(raw, surface)
                        >= crate::theme::TERMINAL_MIN_CONTRAST
                    {
                        assert_eq!(fg_hex, raw);
                        raw_used += 1;
                    }
                }
            }
            assert!(raw_used > 0);
        }

        let light = &crate::theme::LIGHT_PALETTE;
        let (fg_hex, bg_hex) = light.terminal_run_colors(Some(15), Some(0));
        assert_eq!(bg_hex, Some(light.ansi_16[0]));
        assert_ne!(fg_hex, light.ansi_16[15]);
        assert!(
            crate::theme::wcag_contrast_ratio(fg_hex, light.ansi_16[0])
                >= crate::theme::TERMINAL_MIN_CONTRAST
        );
    }

    #[test]
    fn terminal_background_only_runs_keep_default_text_readable_in_both_themes() {
        let light = crate::theme::LIGHT_PALETTE;
        let control_surface = light
            .ansi_16
            .iter()
            .copied()
            .chain([light.bg, light.sunk, light.fg])
            .max_by(|a, b| {
                crate::theme::wcag_contrast_ratio(light.fg2, *a)
                    .total_cmp(&crate::theme::wcag_contrast_ratio(light.fg2, *b))
            })
            .unwrap_or(light.bg);
        assert!(
            crate::theme::wcag_contrast_ratio(light.fg2, control_surface)
                >= crate::theme::TERMINAL_MIN_CONTRAST
        );
        let mut control = light;
        control.ansi_16[0] = control_surface;

        for palette in [
            &crate::theme::DARK_PALETTE,
            &crate::theme::LIGHT_PALETTE,
            &control,
        ] {
            let expected_preserved = palette
                .ansi_16
                .iter()
                .filter(|surface| {
                    crate::theme::wcag_contrast_ratio(palette.fg2, **surface)
                        >= crate::theme::TERMINAL_MIN_CONTRAST
                })
                .count();
            let expected_corrected = palette.ansi_16.len() - expected_preserved;
            let mut raw_used = 0;
            let mut corrected = 0;
            for bg in 0..16u8 {
                let line = TerminalLine {
                    text: "ab".into(),
                    spans: vec![TerminalSpan {
                        range: 0..2,
                        style: styled(None, Some(bg)),
                    }],
                };
                let highlights = line.highlights(palette);
                assert_eq!(highlights.len(), 1);
                let (range, style) = &highlights[0];
                assert_eq!(*range, 0..2);
                let surface = palette.ansi_16[usize::from(bg)];
                let (fg_hex, bg_hex) = palette.terminal_run_colors(None, Some(bg));
                assert_eq!(bg_hex, Some(surface));
                assert_eq!(style.color, Some(rgb(fg_hex).into()));
                assert_eq!(style.background_color, Some(rgb(surface).into()));
                let ratio = crate::theme::wcag_contrast_ratio(fg_hex, surface);
                assert!(
                    ratio >= crate::theme::TERMINAL_MIN_CONTRAST,
                    "mode={:?} bg={bg} ratio={ratio:.2}",
                    palette.mode
                );
                if crate::theme::wcag_contrast_ratio(palette.fg2, surface)
                    >= crate::theme::TERMINAL_MIN_CONTRAST
                {
                    assert_eq!(fg_hex, palette.fg2, "mode={:?} bg={bg}", palette.mode);
                    raw_used += 1;
                } else {
                    assert_ne!(fg_hex, palette.fg2, "mode={:?} bg={bg}", palette.mode);
                    corrected += 1;
                }
            }
            assert_eq!(raw_used + corrected, 16);
            assert_eq!(raw_used, expected_preserved, "mode={:?}", palette.mode);
            assert_eq!(corrected, expected_corrected, "mode={:?}", palette.mode);
        }

        let (fg_hex, bg_hex) = control.terminal_run_colors(None, Some(0));
        assert_eq!(bg_hex, Some(control_surface));
        assert_eq!(fg_hex, control.fg2);
    }

    #[test]
    fn keystroke_maps_ctrl_and_navigation_keys_to_pty_sequences() {
        assert_eq!(
            keystroke_to_pty_input("c", None, true).as_deref(),
            Some("\u{0003}")
        );
        assert_eq!(
            keystroke_to_pty_input("enter", None, false).as_deref(),
            Some("\r")
        );
        assert_eq!(
            keystroke_to_pty_input("up", None, false).as_deref(),
            Some("\u{001b}[A")
        );
        assert_eq!(
            keystroke_to_pty_input("a", Some("a"), false).as_deref(),
            Some("a")
        );
    }

    #[test]
    fn github_pr_badge_reflects_state_and_review_decision() {
        assert_eq!(
            github_pr_badge("merged", "", NaraDisplayLang::Ko).1,
            StatusTone::Merged
        );
        assert_eq!(
            github_pr_badge("draft", "", NaraDisplayLang::Ko).1,
            StatusTone::Idle
        );
        assert_eq!(
            github_pr_badge("open", "APPROVED", NaraDisplayLang::Ko).1,
            StatusTone::Done
        );
        assert_eq!(
            github_pr_badge("open", "CHANGES_REQUESTED", NaraDisplayLang::Ko).1,
            StatusTone::Failed
        );
    }

    #[test]
    fn github_project_switch_mid_load_clears_loading_and_ignores_stale_gen() {
        let github_request_gen = 2u64;
        let active_project = Some("proj-b");
        assert_eq!(
            evaluate_github_response_guard(github_request_gen, 1, active_project, Some("proj-a")),
            (false, false)
        );
        assert_eq!(
            evaluate_github_response_guard(
                github_request_gen,
                github_request_gen,
                active_project,
                Some("proj-a")
            ),
            (true, false)
        );
        assert_eq!(
            evaluate_github_response_guard(
                github_request_gen,
                github_request_gen,
                active_project,
                Some("proj-b")
            ),
            (true, true)
        );
    }

    #[test]
    fn mutation_guard_rejects_stale_gen_and_switched_session_or_project() {
        assert_eq!(
            evaluate_mutation_response_guard(
                2,
                1,
                Some("proj-a"),
                Some("proj-a"),
                Some("sess-a"),
                Some("sess-a"),
            ),
            (false, false)
        );
        assert_eq!(
            evaluate_mutation_response_guard(
                2,
                2,
                Some("proj-b"),
                Some("proj-a"),
                Some("sess-a"),
                Some("sess-a"),
            ),
            (true, false)
        );
        assert_eq!(
            evaluate_mutation_response_guard(
                2,
                2,
                Some("proj-a"),
                Some("proj-a"),
                Some("sess-b"),
                Some("sess-a"),
            ),
            (true, false)
        );
        assert_eq!(
            evaluate_mutation_response_guard(
                2,
                2,
                Some("proj-a"),
                Some("proj-a"),
                Some("sess-a"),
                Some("sess-a"),
            ),
            (true, true)
        );
    }

    #[test]
    fn terminal_scrollback_buffer_caps_lines_bytes_and_long_single_line() {
        let mut buf = TerminalScreenBuffer::default();
        for idx in 0..700 {
            buf.push_output(&format!("line-{idx:04}\n"));
        }
        let (line_count, total_bytes, _) = buf.buffer_stats();
        assert_eq!(line_count, MAX_TERMINAL_LINES);
        assert!(total_bytes <= MAX_TERMINAL_SCROLLBACK_BYTES);
        let visible = buf.visible_lines(5);
        assert_eq!(visible[0], "line-0696");

        let mut big = TerminalScreenBuffer::default();
        let big_line = "x".repeat(MAX_TERMINAL_LINE_BYTES * 3);
        big.push_output(&big_line);
        let (_, _, cur_len) = big.buffer_stats();
        assert_eq!(cur_len, MAX_TERMINAL_LINE_BYTES);

        let mut byte_capped = TerminalScreenBuffer::default();
        let chunk = format!("{}\n", "a".repeat(2048));
        for _ in 0..200 {
            byte_capped.push_output(&chunk);
        }
        let (capped_lines, capped_bytes, _) = byte_capped.buffer_stats();
        assert!(capped_lines <= MAX_TERMINAL_LINES);
        assert!(capped_bytes <= MAX_TERMINAL_SCROLLBACK_BYTES);
    }

    #[test]
    fn terminal_scrollback_accounts_allocated_capacity_after_colored_backspaces() {
        let mut buf = TerminalScreenBuffer::default();
        let colored = "\u{001b}[31ma\u{001b}[32mb".repeat(MAX_TERMINAL_LINE_BYTES / 2);
        let erase = "\u{0008}".repeat(MAX_TERMINAL_LINE_BYTES - 1);
        for _ in 0..MAX_TERMINAL_LINES {
            buf.push_output(&colored);
            buf.push_output(&erase);
            buf.push_output("\u{001b}[0m\n");
        }
        let allocated = buf.lines.iter().fold(0usize, |acc, line| {
            acc.saturating_add(line.text.capacity()).saturating_add(
                line.spans
                    .capacity()
                    .saturating_mul(std::mem::size_of::<TerminalSpan>()),
            )
        });
        let (line_count, total_bytes, _) = buf.buffer_stats();
        assert!(line_count > 0);
        assert_eq!(total_bytes, allocated);
        assert!(allocated <= MAX_TERMINAL_SCROLLBACK_BYTES);
        for line in &buf.lines {
            assert_eq!(line.text, "a");
            assert_eq!(
                line.spans,
                vec![TerminalSpan {
                    range: 0..1,
                    style: styled(Some(1), None),
                }]
            );
        }
    }

    #[test]
    fn af_gc_outcome_checks_exit_code_timeout_and_stderr() {
        let ok = desk_protocol::AfOperationResult {
            code: 0,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            ..Default::default()
        };
        assert!(format_af_gc_outcome(Ok(ok), NaraDisplayLang::En).is_ok());

        let nonzero = desk_protocol::AfOperationResult {
            code: 1,
            stdout: String::new(),
            stderr: "worktree still dirty".to_string(),
            timed_out: false,
            ..Default::default()
        };
        assert_eq!(
            format_af_gc_outcome(Ok(nonzero), NaraDisplayLang::En).unwrap_err(),
            "worktree still dirty"
        );

        let nonzero_no_stderr = desk_protocol::AfOperationResult {
            code: 2,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            ..Default::default()
        };
        assert!(
            format_af_gc_outcome(Ok(nonzero_no_stderr), NaraDisplayLang::En)
                .unwrap_err()
                .contains("exit code 2")
        );

        let timed_out = desk_protocol::AfOperationResult {
            code: 0,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            ..Default::default()
        };
        assert!(
            format_af_gc_outcome(Ok(timed_out), NaraDisplayLang::En)
                .unwrap_err()
                .contains("timed out")
        );
    }
}
