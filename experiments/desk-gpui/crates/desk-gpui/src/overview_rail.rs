use super::{CenterMode, DeskApp, ProjectTab};
use crate::composer::{
    ComposerBuffer, SingleLineInputContent, SingleLineInputStyle, paint_single_line_input,
    request_single_line_input_layout, shape_single_line_input,
};
use crate::diff_pane::{ChangedFileSummary, InspectorTab};
use crate::icons::{IconName, icon_svg};
use crate::media_preview::ActiveRightPanel;
use crate::remote_access::host_place_label;
use crate::session_html_view::{HtmlResultCardActions, HtmlResultCardIds, render_html_result_card};
use crate::task_pane::render_primary_sidebar_row;
use crate::theme::{
    StatusTone, ThemePalette, component_size, nara_layout, radius, space, target_switcher,
    type_scale,
};
use crate::ui_components::file_viewer::{
    FileViewerCallbacks, FileViewerFindInput, FileViewerLoadState, FileViewerState, FileViewerTab,
    MAX_EXPORT_BYTES, MAX_HEX_PREVIEW_BYTES, decode_raster_preview_bytes, decode_safe_svg_preview,
    format_hex_dump, is_executable_file, render_file_viewer,
};
use crate::ui_components::nara::{
    NaraAutonomyLevel, NaraDisplayLang, NaraFlowStep, PartState, RunningServerActions,
    RunningServerItem, UiCopyKey, nara_flow, nara_rstack, nara_running_servers_section_interactive,
    nara_thread_dock, running_server_open_url,
};
use crate::ui_components::render_toolbar_icon_button;
use crate::workbench_git_pane::WorkbenchSectionTab;
use crate::workflow_progress::WorkflowDrawer;
use desk_protocol::bot_pages::{HTML_PREVIEW_SCHEMA, HtmlResultPreview};
use desk_protocol::client::is_valid_artifact_id;
use desk_protocol::file_viewer::{
    FileMetaResponse, FileViewerClientError, MAX_IMAGE_PREVIEW_BYTES, MAX_SVG_PREVIEW_BYTES,
    MAX_TEXT_PREVIEW_BYTES, ViewerKind, is_executable_artifact_name,
};
use desk_protocol::{
    ArtifactHtmlPreviewResponse, SessionArtifactRecord, SessionFlowResponse, SessionFlowStep,
    SessionGithubResponse, SessionWorkItem, is_attributed_html_turn_artifact, sha256_hex,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, IntoElement,
    KeyDownEvent, MouseButton, Pixels, Point, Render, ScrollHandle, ShapedLine, Stateful,
    UTF16Selection, Window, div, prelude::*, px, rgb, rgba, size,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

pub(super) type HostRowAnchor = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(crate) struct ScheduleDraftTextInput {
    pub(crate) focus_handle: FocusHandle,
    id: &'static str,
    composer: ComposerBuffer,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    bounds: Option<Bounds<Pixels>>,
    caret_x: Option<Pixels>,
}

impl ScheduleDraftTextInput {
    pub(crate) fn new(
        id: &'static str,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            id,
            composer: ComposerBuffer::new(),
            palette,
            placeholder: "",
            bounds: None,
            caret_x: None,
        }
    }

    pub(crate) fn set_appearance(
        &mut self,
        palette: &'static ThemePalette,
        placeholder: &'static str,
    ) {
        self.palette = palette;
        self.placeholder = placeholder;
    }

    pub(crate) fn text(&self) -> &str {
        self.composer.text()
    }

    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.composer.text().is_empty() || self.composer.is_composing() {
            self.composer = ComposerBuffer::new();
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        if primary && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let single = text.replace(['\r', '\n'], " ");
                self.composer.replace_text_in_range(None, &single);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("a") {
            self.composer.select_all();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("c") {
            cx.write_to_clipboard(ClipboardItem::new_string(self.composer.text().to_string()));
            cx.stop_propagation();
            return;
        }
        if self.composer.is_composing() {
            return;
        }

        match key {
            "backspace" => {
                self.composer.backspace();
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                self.composer.delete();
                cx.notify();
                cx.stop_propagation();
            }
            "left" => {
                self.composer.move_left();
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.composer.move_right();
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.composer.move_home();
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.composer.move_end();
                cx.notify();
                cx.stop_propagation();
            }
            "escape" => {
                window.blur();
            }
            _ => {
                if let Some(ch) = &event.keystroke.key_char
                    && !mods.control
                    && !mods.platform
                    && !mods.alt
                    && !ch.chars().all(|c| c.is_control())
                {
                    let clean = ch.replace(['\r', '\n'], " ");
                    self.composer.replace_text_in_range(None, &clean);
                    cx.notify();
                    cx.stop_propagation();
                }
            }
        }
    }
}

impl Focusable for ScheduleDraftTextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for ScheduleDraftTextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.composer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], " ");
        self.composer.replace_text_in_range(range_utf16, &single);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], " ");
        self.composer.replace_and_mark_text_in_range(
            range_utf16,
            &single,
            new_selected_range_utf16,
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
        let base = self.bounds.unwrap_or(element_bounds);
        let x = self.caret_x.unwrap_or_else(|| base.left());
        Some(Bounds::new(
            Point::new(x, base.top() + px(space::S1U)),
            size(px(space::S0_5U), px(space::S4U)),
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

struct ScheduleDraftInputElement {
    entity: Entity<ScheduleDraftTextInput>,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_focused: bool,
}

impl IntoElement for ScheduleDraftInputElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl ScheduleDraftInputElement {
    fn style() -> SingleLineInputStyle {
        SingleLineInputStyle {
            height: component_size::CONTROL_SM,
            font_size: type_scale::XS2,
            line_height: type_scale::LH_XS2,
            pad_x: nara_layout::ZERO_PX,
            pad_y: space::S1U,
            caret_height: type_scale::LH_XS2,
        }
    }
}

impl Element for ScheduleDraftInputElement {
    type RequestLayoutState = ();
    type PrepaintState = (ShapedLine, Pixels);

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
        (
            request_single_line_input_layout(component_size::CONTROL_SM, window, cx),
            (),
        )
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
        let (shaped, caret_x) = shape_single_line_input(
            bounds,
            SingleLineInputContent {
                palette: self.palette,
                placeholder: self.placeholder,
                text: &self.text,
                masked: false,
                selected: &self.selected,
                marked: self.marked.as_ref(),
            },
            Self::style(),
            window,
        );
        self.entity.update(cx, |input, _| {
            input.bounds = Some(bounds);
            input.caret_x = Some(caret_x);
        });
        (shaped, caret_x)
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
        let focus_handle = self.entity.read(cx).focus_handle.clone();
        if self.is_focused {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.entity.clone()),
                cx,
            );
        }
        paint_single_line_input(
            bounds,
            prepaint.0.clone(),
            &self.text,
            false,
            self.selected.end,
            self.is_focused,
            self.palette,
            Self::style(),
            window,
            cx,
        );
    }
}

impl Render for ScheduleDraftTextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let is_focused = self.focus_handle.is_focused(window);
        let element = ScheduleDraftInputElement {
            entity: cx.entity(),
            palette,
            placeholder: self.placeholder,
            text: self.composer.text().to_string(),
            selected: self.composer.selected_range(),
            marked: self.composer.marked_range(),
            is_focused,
        };
        div()
            .id(self.id)
            .tab_index(0)
            .w_full()
            .h(px(component_size::CONTROL_SM))
            .flex()
            .items_center()
            .px(px(space::S2U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s1))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(if is_focused {
                palette.active_border()
            } else {
                rgba(palette.line).into()
            })
            .cursor_text()
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .child(div().flex_1().min_w_0().child(element))
    }
}

#[derive(Debug, Clone)]
pub(super) struct PendingScheduleDraftSubmit {
    pub(super) submit_gen: u64,
    pub(super) schedule_text: String,
    pub(super) prompt_md: String,
}

#[derive(Debug, Clone, Default)]
pub(super) struct OverviewSessionData {
    pub(super) session_id: Option<String>,
    pub(super) request_seq: u64,
    pub(super) flow_steps: Vec<SessionFlowStep>,
    pub(super) artifacts: Vec<SessionArtifactRecord>,
    pub(super) github: Option<SessionGithubResponse>,
    pub(super) schedules: Option<desk_protocol::SessionScheduleListResponse>,
    pub(super) schedules_loaded: bool,
    pub(super) schedule_load_error: Option<String>,
    pub(super) schedules_expanded: bool,
    pub(super) schedule_error: Option<String>,
    pub(super) schedule_action_seq: u64,
    pub(super) schedule_draft_form_open: bool,
    pub(super) schedule_draft_submit_seq: u64,
    pub(super) pending_schedule_draft_submit: Option<PendingScheduleDraftSubmit>,
    pub(super) agents_scope: desk_protocol::SessionAgentsScope,
    pub(super) agents_expanded: bool,
    pub(super) agents_loaded: bool,
    pub(super) agents_loading: bool,
    pub(super) agents: Option<desk_protocol::SessionAgentsResponse>,
    pub(super) agents_loading_more: bool,
    pub(super) agents_error: Option<String>,
    pub(super) agents_notice: Option<String>,
    pub(super) agents_hard_stopped: bool,
    pub(super) agents_hide_row: bool,
    pub(super) agents_page_seq: u64,
    pub(super) agents_ws_gen: u64,
    pub(super) agents_ws_revision: Option<String>,
    pub(super) agents_needs_resync: bool,
    pub(super) selected_agent_preview: Option<desk_protocol::SessionAgentItem>,
    pub(super) selected_agent_expanded: bool,
    pub(super) agent_steer_logs: std::collections::HashMap<String, Vec<String>>,
    pub(super) diff_additions: u64,
    pub(super) diff_deletions: u64,
    pub(super) diff_stats_measured: bool,
}

impl OverviewSessionData {
    pub(super) fn reset_for_session(&mut self, session_id: Option<String>) -> u64 {
        self.request_seq = self.request_seq.wrapping_add(1);
        self.session_id = session_id;
        self.flow_steps.clear();
        self.artifacts.clear();
        self.github = None;
        self.schedules = None;
        self.schedules_loaded = false;
        self.schedule_load_error = None;
        self.schedules_expanded = false;
        self.schedule_error = None;
        self.schedule_draft_form_open = false;
        self.pending_schedule_draft_submit = None;
        self.agents_scope = desk_protocol::SessionAgentsScope::Active;
        self.agents_expanded = false;
        self.agents_loaded = false;
        self.agents_loading = false;
        self.agents = None;
        self.agents_loading_more = false;
        self.agents_error = None;
        self.agents_notice = None;
        self.agents_hard_stopped = false;
        self.agents_hide_row = false;
        self.agents_page_seq = self.agents_page_seq.wrapping_add(1);
        self.agents_ws_gen = self.agents_ws_gen.wrapping_add(1);
        self.selected_agent_expanded = false;
        self.agent_steer_logs.clear();
        self.agents_ws_revision = None;
        self.agents_needs_resync = false;
        self.selected_agent_preview = None;
        self.diff_additions = 0;
        self.diff_deletions = 0;
        self.diff_stats_measured = false;
        self.request_seq
    }

    pub(super) fn is_schedule_draft_submitting(&self) -> bool {
        self.pending_schedule_draft_submit.is_some()
    }

    pub(super) fn begin_refresh_for_session(&mut self, session_id: &str) -> u64 {
        if self.session_id.as_deref() == Some(session_id) {
            self.request_seq = self.request_seq.wrapping_add(1);
            self.schedule_load_error = None;
            self.request_seq
        } else {
            self.reset_for_session(Some(session_id.to_string()))
        }
    }

    pub(super) fn set_diff_stats(&mut self, additions: u64, deletions: u64, stats_measured: bool) {
        self.diff_additions = additions;
        self.diff_deletions = deletions;
        self.diff_stats_measured = stats_measured;
    }

    pub(super) fn clear_diff_stats(&mut self) {
        self.diff_additions = 0;
        self.diff_deletions = 0;
        self.diff_stats_measured = false;
    }

    pub(super) fn accept_fetched(
        &mut self,
        session_id: &str,
        request_seq: u64,
        flow: Option<Option<SessionFlowResponse>>,
        artifacts: Option<Vec<SessionArtifactRecord>>,
        github: Option<SessionGithubResponse>,
    ) -> bool {
        if self.session_id.as_deref() != Some(session_id) || self.request_seq != request_seq {
            return false;
        }
        if let Some(flow_result) = flow {
            match flow_result {
                Some(flow) => self.flow_steps = flow.steps,
                None => self.flow_steps.clear(),
            }
        }
        if let Some(artifacts) = artifacts {
            self.artifacts = artifacts;
        }
        if let Some(github) = github {
            self.github = Some(github);
        }
        true
    }

    pub(super) fn accept_schedules(
        &mut self,
        session_id: &str,
        request_seq: u64,
        schedules: Option<Result<desk_protocol::SessionScheduleListResponse, String>>,
    ) -> bool {
        if self.session_id.as_deref() != Some(session_id) || self.request_seq != request_seq {
            return false;
        }
        self.schedules_loaded = true;
        match schedules {
            Some(Ok(list)) => {
                self.schedules = Some(list);
                self.schedule_load_error = None;
            }
            Some(Err(err)) => {
                self.schedules = None;
                self.schedule_load_error = Some(err);
            }
            None => {
                self.schedules = None;
                self.schedule_load_error = None;
            }
        }
        true
    }

    pub(super) fn invalidate_agents_requests(&mut self) {
        if self.agents_loading || self.agents_loading_more {
            self.agents_needs_resync = true;
        }
        self.agents_page_seq = self.agents_page_seq.wrapping_add(1);
        self.agents_loading = false;
        self.agents_loading_more = false;
    }

    pub(super) fn invalidate_agents_for_unavailable(&mut self) {
        self.invalidate_agents_requests();
        self.agents_expanded = false;
        self.agents_loaded = false;
        self.agents = None;
        self.agents_error = None;
        self.agents_notice = None;
        self.agents_hard_stopped = false;
        self.agents_hide_row = false;
        self.agents_ws_gen = self.agents_ws_gen.wrapping_add(1);
        self.selected_agent_expanded = false;
        self.agent_steer_logs.clear();
        self.agents_ws_revision = None;
        self.agents_needs_resync = false;
        self.selected_agent_preview = None;
    }

    pub(super) fn has_unapplied_agents_revision(&self) -> bool {
        self.agents_needs_resync
            || self.agents_ws_revision.as_deref().is_some_and(|ws_rev| {
                self.agents
                    .as_ref()
                    .is_none_or(|resp| resp.revision != ws_rev)
            })
    }

    pub(super) fn record_agents_ws_revision(&mut self, session_id: &str, revision: &str) -> bool {
        if self.session_id.as_deref() != Some(session_id) || self.agents_hard_stopped {
            return false;
        }
        if !self.agents_loading
            && !self.agents_loading_more
            && self
                .agents
                .as_ref()
                .is_some_and(|resp| resp.revision == revision)
        {
            return false;
        }
        self.agents_ws_gen = self.agents_ws_gen.wrapping_add(1);
        self.selected_agent_expanded = false;
        self.agent_steer_logs.clear();
        self.agents_ws_revision = Some(revision.to_string());
        self.agents_needs_resync = true;
        true
    }

    pub(super) fn should_resync_agents_after_fetch(
        &self,
        start_ws_gen: u64,
        received_revision: &str,
    ) -> bool {
        self.agents_ws_gen > start_ws_gen
            && self.agents_ws_revision.as_deref() != Some(received_revision)
    }

    fn sync_selected_agent_preview(&mut self) {
        let Some(prev_key) = self
            .selected_agent_preview
            .as_ref()
            .map(|item| item.key.clone())
        else {
            return;
        };
        self.selected_agent_preview = self
            .agents
            .as_ref()
            .and_then(|resp| resp.items.iter().find(|it| it.key == prev_key).cloned());
    }

    pub(super) fn apply_agents_hard_stop(&mut self, is_capability_unavailable: bool, msg: String) {
        self.agents_hard_stopped = true;
        self.invalidate_agents_requests();
        self.agents = None;
        self.agents_loaded = false;
        self.agents_needs_resync = false;
        self.selected_agent_preview = None;
        if is_capability_unavailable {
            self.agents_hide_row = true;
            self.agents_expanded = false;
            self.agents_error = None;
        } else {
            self.agents_hide_row = false;
            self.agents_error = Some(msg);
        }
    }

    pub(super) fn accept_agents_page(
        &mut self,
        session_id: &str,
        page_seq: u64,
        append: bool,
        expected_revision: Option<&str>,
        resp: desk_protocol::SessionAgentsResponse,
    ) -> AgentsPageAcceptOutcome {
        if self.session_id.as_deref() != Some(session_id)
            || self.agents_page_seq != page_seq
            || self.agents_hard_stopped
        {
            return AgentsPageAcceptOutcome::Ignored;
        }
        if append && expected_revision.is_some_and(|expected| expected != resp.revision.as_str()) {
            self.agents_loading = false;
            self.agents_loading_more = false;
            return AgentsPageAcceptOutcome::RevisionChanged;
        }
        self.agents_loading = false;
        self.agents_loading_more = false;
        self.agents_error = None;
        self.agents_loaded = true;
        self.agents_needs_resync = false;
        if append
            && let Some(existing) = self.agents.as_mut()
            && existing.scope == resp.scope
        {
            for item in resp.items {
                if !existing.items.iter().any(|cur| cur.key == item.key) {
                    existing.items.push(item);
                }
            }
            existing.revision = resp.revision;
            existing.observation = resp.observation;
            existing.unobserved = resp.unobserved;
            existing.counts = resp.counts;
            existing.task_counts = resp.task_counts;
            existing.next_cursor = resp.next_cursor;
        } else {
            self.agents = Some(resp);
        }
        self.sync_selected_agent_preview();
        AgentsPageAcceptOutcome::Accepted
    }

    pub(super) fn next_schedule_request_id(&mut self, prefix: &str) -> String {
        self.schedule_action_seq = self.schedule_action_seq.wrapping_add(1);
        format!(
            "gpui-{prefix}-{}-{}",
            chrono::Utc::now().timestamp_millis(),
            self.schedule_action_seq
        )
    }
}

pub(super) fn sum_changed_file_line_counts(files: &[ChangedFileSummary]) -> (u64, u64, bool) {
    if files.is_empty() {
        return (0, 0, false);
    }
    let mut add = 0u64;
    let mut del = 0u64;
    let mut all_measured = true;
    for file in files {
        if file.stats_measured {
            add = add.saturating_add(file.additions);
            del = del.saturating_add(file.deletions);
        } else {
            all_measured = false;
        }
    }
    (add, del, all_measured)
}

pub(super) fn format_diff_overview_badge(
    file_count: usize,
    additions: u64,
    deletions: u64,
    stats_measured: bool,
) -> String {
    if stats_measured {
        format!("+{additions} \u{2212}{deletions}")
    } else {
        file_count.min(99).to_string()
    }
}

pub(crate) fn summarize_work_items_progress(items: &[SessionWorkItem]) -> Option<(usize, usize)> {
    let active: Vec<&SessionWorkItem> = items
        .iter()
        .filter(|item| item.status != "dropped_by_user")
        .collect();
    if active.is_empty() {
        return None;
    }
    let done = active
        .iter()
        .filter(|item| item.status == "verified_done")
        .count();
    Some((done, active.len()))
}

pub(super) fn overview_conversation_session_id<'a>(
    center_mode: CenterMode,
    active_session_id: Option<&'a str>,
) -> Option<&'a str> {
    if holds_conversation(center_mode) {
        active_session_id
    } else {
        None
    }
}

pub(super) fn format_work_items_progress_badge(done: usize, total: usize) -> String {
    format!("{done}/{total}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AgentsPageAcceptOutcome {
    Ignored,
    RevisionChanged,
    Accepted,
}

pub fn format_agent_parent_label(
    parent_key: Option<&str>,
    parent_title: Option<&str>,
    lang: NaraDisplayLang,
) -> Option<String> {
    let clean_key = parent_key.map(str::trim).filter(|s| !s.is_empty())?;
    if let Some(title) = parent_title.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(if lang == NaraDisplayLang::En {
            format!("Parent · {title}")
        } else {
            format!("상위 · {title}")
        });
    }
    let lower = clean_key.to_ascii_lowercase();
    Some(
        if lower.starts_with("task:") {
            lang.text("상위 작업 소속", "Under task")
        } else if lower.starts_with("thread:") || lower.starts_with("teammate:") {
            lang.text("상위 팀원 소속", "Under teammate")
        } else {
            lang.text("상위 에이전트 소속", "Under parent agent")
        }
        .to_string(),
    )
}

pub fn format_agent_time_range(
    started_at: Option<&str>,
    ended_at: Option<&str>,
    lang: NaraDisplayLang,
) -> Option<String> {
    let start = started_at
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Local));
    let end = ended_at
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Local));
    match (start, end) {
        (Some(s), Some(e)) => {
            let s_text = s.format("%m/%d %H:%M").to_string();
            let e_text = if s.date_naive() == e.date_naive() {
                e.format("%H:%M").to_string()
            } else {
                e.format("%m/%d %H:%M").to_string()
            };
            Some(if lang == NaraDisplayLang::En {
                format!("Started {s_text} · Ended {e_text}")
            } else {
                format!("시작 {s_text} · 종료 {e_text}")
            })
        }
        (Some(s), None) => {
            let s_text = s.format("%m/%d %H:%M").to_string();
            Some(if lang == NaraDisplayLang::En {
                format!("Started {s_text}")
            } else {
                format!("시작 {s_text}")
            })
        }
        (None, Some(e)) => {
            let e_text = e.format("%m/%d %H:%M").to_string();
            Some(if lang == NaraDisplayLang::En {
                format!("Ended {e_text}")
            } else {
                format!("종료 {e_text}")
            })
        }
        (None, None) => None,
    }
}

pub struct SessionAgentsPanelView<'a> {
    pub scope: desk_protocol::SessionAgentsScope,
    pub response: Option<&'a desk_protocol::SessionAgentsResponse>,
    pub loading: bool,
    pub loading_more: bool,
    pub error: Option<&'a str>,
    pub notice: Option<&'a str>,
    pub selected_preview: Option<&'a desk_protocol::SessionAgentItem>,
    pub lang: NaraDisplayLang,
    pub palette: &'static ThemePalette,
}

#[derive(Default)]
pub struct SessionAgentsPanelActions {
    pub on_select_scope:
        Option<Arc<dyn Fn(desk_protocol::SessionAgentsScope, &mut Window, &mut App) + Send + Sync>>,
    pub on_refresh: Option<Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>>,
    pub on_retry: Option<Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>>,
    pub on_load_more: Option<Arc<dyn Fn(String, &mut Window, &mut App) + Send + Sync>>,
    pub on_open_item:
        Option<Arc<dyn Fn(desk_protocol::SessionAgentItem, &mut Window, &mut App) + Send + Sync>>,
    pub on_close_preview: Option<Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>>,
}

pub struct SessionAgentLiveDetail<'a> {
    pub controllable: bool,
    pub stop_child_thread_id: Option<&'a str>,
    pub read_only: bool,
    pub expanded: bool,
    pub live_logs: &'a [String],
    pub sent_commands: &'a [String],
}

#[derive(Default)]
pub struct SessionAgentLiveDetailActions {
    pub on_stop: Option<Arc<dyn Fn(String, &mut Window, &mut App) + Send + Sync>>,
    pub on_toggle_expand: Option<Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>>,
    pub on_close_panel: Option<Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>>,
    pub on_send_steer: Option<Arc<dyn Fn(String, String, &mut Window, &mut App) + Send + Sync>>,
}

fn format_agent_elapsed_short(started_at: Option<&str>, lang: NaraDisplayLang) -> Option<String> {
    let raw = started_at.map(str::trim).filter(|s| !s.is_empty())?;
    let start = chrono::DateTime::parse_from_rfc3339(raw).ok()?;
    let secs = (chrono::Utc::now().timestamp() - start.timestamp()).max(0);
    let mins = secs / 60;
    let rem = secs % 60;
    Some(match lang {
        NaraDisplayLang::Ko => {
            if mins > 0 {
                format!("실행 중 · {mins}분 {rem}초")
            } else {
                format!("실행 중 · {rem}초")
            }
        }
        NaraDisplayLang::En => {
            if mins > 0 {
                format!("Running · {mins}m {rem}s")
            } else {
                format!("Running · {rem}s")
            }
        }
    })
}

pub fn render_session_agents_panel_body(
    view: SessionAgentsPanelView<'_>,
    actions: SessionAgentsPanelActions,
) -> Stateful<Div> {
    render_session_agents_panel_body_live(
        view,
        SessionAgentLiveDetail {
            controllable: false,
            stop_child_thread_id: None,
            read_only: true,
            expanded: false,
            live_logs: &[],
            sent_commands: &[],
        },
        actions,
        SessionAgentLiveDetailActions::default(),
    )
}

pub fn render_session_agents_panel_body_live(
    view: SessionAgentsPanelView<'_>,
    live_detail: SessionAgentLiveDetail<'_>,
    actions: SessionAgentsPanelActions,
    live_actions: SessionAgentLiveDetailActions,
) -> Stateful<Div> {
    let lang = view.lang;
    let is_en = lang == NaraDisplayLang::En;
    let palette = view.palette;

    if let Some(preview) = view.selected_preview {
        let (status_label, _) = session_agent_status_meta(&preview.status, lang);
        let is_running = matches!(
            preview.status.trim().to_ascii_lowercase().as_str(),
            "running" | "waiting"
        );
        let subtitle = if is_running {
            format_agent_elapsed_short(preview.started_at.as_deref(), lang)
                .unwrap_or_else(|| status_label.to_string())
        } else {
            let time = format_agent_time_range(
                preview.started_at.as_deref(),
                preview.ended_at.as_deref(),
                lang,
            );
            match time {
                Some(t) => format!("{status_label} · {t}"),
                None => status_label.to_string(),
            }
        };
        let can_stop = is_running
            && !live_detail.read_only
            && live_detail.controllable
            && live_detail
                .stop_child_thread_id
                .is_some_and(|id| !id.trim().is_empty());
        let writable = is_running && !live_detail.read_only && live_detail.controllable;
        let bot_face = crate::ui_components::nara::nara_bot_face(
            &preview.key,
            component_size::AVATAR_SM,
            palette,
        );
        let on_back = actions.on_close_preview.clone();
        let on_stop = live_actions.on_stop.clone();
        let stop_child_id = live_detail.stop_child_thread_id.map(ToString::to_string);
        let on_expand = live_actions.on_toggle_expand.clone();
        let on_close = live_actions.on_close_panel.clone();
        let on_steer = live_actions.on_send_steer.clone();
        let steer_key = preview.key.clone();

        let mut header_controls = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S1U));
        if can_stop && let Some(cid) = stop_child_id {
            header_controls = header_controls.child(
                div()
                    .id("overview-agent-detail-stop")
                    .tab_index(0)
                    .size(px(component_size::CONTROL_SM))
                    .rounded(px(radius::SM))
                    .bg(palette.tint_bg(palette.failed))
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(palette.tint_border(palette.failed))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.failed))
                    .when_some(on_stop, |el, cb| {
                        el.cursor_pointer()
                            .on_click(move |_, win, cx| cb(cid.clone(), win, cx))
                    })
                    .child("■"),
            );
        }
        if !live_detail.expanded {
            header_controls = header_controls.child(
                div()
                    .id("overview-agent-detail-expand")
                    .tab_index(0)
                    .size(px(component_size::CONTROL_SM))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .when_some(on_expand, |el, cb| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .on_click(move |_, win, cx| cb(win, cx))
                    })
                    .child("↗"),
            );
        }
        header_controls = header_controls.child(
            div()
                .id("overview-agent-detail-close")
                .tab_index(0)
                .size(px(component_size::CONTROL_SM))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .when_some(
                    on_close.or_else(|| actions.on_close_preview.clone()),
                    |el, cb| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .on_click(move |_, win, cx| cb(win, cx))
                    },
                )
                .child("×"),
        );

        let header = div()
            .w_full()
            .min_w(px(crate::theme::nara_layout::ZERO_PX))
            .pb(px(space::S2U))
            .border_b(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .id("overview-agent-detail-back")
                            .tab_index(0)
                            .size(px(component_size::CONTROL_SM))
                            .flex_shrink_0()
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .when_some(on_back, |el, cb| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .on_click(move |_, win, cx| cb(win, cx))
                            })
                            .child("←"),
                    )
                    .child(div().flex_shrink_0().child(bot_face))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(preview.display_title(is_en)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(subtitle),
                            ),
                    ),
            )
            .child(header_controls);

        let mut log_col = div()
            .id("overview-agent-live-log")
            .w_full()
            .min_w(px(crate::theme::nara_layout::ZERO_PX))
            .p(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U));

        if let Some(detail_line) = preview
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            log_col = log_col.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .child(detail_line.to_string()),
            );
        }
        for line in live_detail.live_logs {
            log_col = log_col.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS3))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(line.clone()),
            );
        }
        for cmd in live_detail.sent_commands {
            log_col = log_col.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS3))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .child(match lang {
                        NaraDisplayLang::Ko => format!("추가 지시 · {cmd}"),
                        NaraDisplayLang::En => format!("Follow-up · {cmd}"),
                    }),
            );
        }
        if preview
            .detail
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty)
            && live_detail.live_logs.is_empty()
            && live_detail.sent_commands.is_empty()
        {
            log_col = log_col.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .child(lang.text(
                        "실시간 작업 기록을 기다리고 있어요.",
                        "Waiting for live activity logs.",
                    )),
            );
        }

        let footer = if writable {
            let prompt_hint = lang.text("추가 지시 보내기", "Send follow-up instruction");
            div()
                .id("overview-agent-steer-input")
                .w_full()
                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                .px(px(space::S2U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s1))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(rgba(palette.line2))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(prompt_hint),
                )
                .child(
                    div()
                        .id("overview-agent-steer-send")
                        .tab_index(0)
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.action_bg))
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.action_fg))
                        .when_some(on_steer, |el, cb| {
                            let key = steer_key.clone();
                            let msg = lang
                                .text("진행 상황을 요약해 주세요", "Summarize current progress")
                                .to_string();
                            el.cursor_pointer().on_click(move |_, win, cx| {
                                cb(key.clone(), msg.clone(), win, cx);
                            })
                        })
                        .child(lang.text("보내기", "Send")),
                )
        } else {
            div()
                .id("overview-agent-readonly-note")
                .w_full()
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg4))
                .child(lang.text(
                    "관찰 전용 · 작업 기록만 볼 수 있어요.",
                    "Read-only · Activity logs only.",
                ))
        };

        return div()
            .id("overview-agent-live-detail")
            .w_full()
            .flex_shrink_0()
            .px(px(space::S2U))
            .pb(px(space::S2U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(header)
            .child(log_col)
            .child(footer);
    }

    let active_scope = view.scope;
    let scoped_response = view.response.filter(|resp| resp.scope == active_scope);
    let on_scope_active = actions.on_select_scope.clone();
    let on_scope_past = actions.on_select_scope.clone();

    let active_tab_label = match scoped_response {
        Some(resp) if !resp.is_counts_unobservable() => {
            if active_scope == desk_protocol::SessionAgentsScope::Active
                && resp.has_more()
                && !resp.items.is_empty()
            {
                format!("{} {}+", lang.text("작업 중", "Active"), resp.items.len())
            } else if let Some(counts) = resp.counts.as_ref() {
                format!("{} {}", lang.text("작업 중", "Active"), counts.active)
            } else {
                lang.text("작업 중", "Active").to_string()
            }
        }
        _ => lang.text("작업 중", "Active").to_string(),
    };
    let past_tab_label = match scoped_response {
        Some(resp) if !resp.is_counts_unobservable() => {
            if active_scope == desk_protocol::SessionAgentsScope::Past
                && resp.has_more()
                && !resp.items.is_empty()
            {
                format!(
                    "{} {}+",
                    lang.text("이전 실행", "Past runs"),
                    resp.items.len()
                )
            } else if let Some(counts) = resp.counts.as_ref() {
                format!("{} {}", lang.text("이전 실행", "Past runs"), counts.past)
            } else {
                lang.text("이전 실행", "Past runs").to_string()
            }
        }
        _ => lang.text("이전 실행", "Past runs").to_string(),
    };

    let mut header_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S1U))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1U))
                .child(
                    div()
                        .id("overview-agents-scope-active")
                        .tab_index(0)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .border(px(crate::theme::border::HAIRLINE))
                        .bg(
                            if active_scope == desk_protocol::SessionAgentsScope::Active {
                                palette.tint_bg(palette.running)
                            } else {
                                rgb(palette.s2).into()
                            },
                        )
                        .border_color(
                            if active_scope == desk_protocol::SessionAgentsScope::Active {
                                palette.tint_border(palette.running)
                            } else {
                                rgba(palette.line).into()
                            },
                        )
                        .text_size(px(type_scale::XS3))
                        .font_weight(
                            if active_scope == desk_protocol::SessionAgentsScope::Active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            },
                        )
                        .text_color(rgb(
                            if active_scope == desk_protocol::SessionAgentsScope::Active {
                                palette.running
                            } else {
                                palette.fg3
                            },
                        ))
                        .when_some(on_scope_active, |el, cb| {
                            el.on_click(move |_, win, cx| {
                                cb(desk_protocol::SessionAgentsScope::Active, win, cx);
                            })
                        })
                        .child(active_tab_label),
                )
                .child(
                    div()
                        .id("overview-agents-scope-past")
                        .tab_index(0)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .border(px(crate::theme::border::HAIRLINE))
                        .bg(if active_scope == desk_protocol::SessionAgentsScope::Past {
                            palette.tint_bg(palette.running)
                        } else {
                            rgb(palette.s2).into()
                        })
                        .border_color(if active_scope == desk_protocol::SessionAgentsScope::Past {
                            palette.tint_border(palette.running)
                        } else {
                            rgba(palette.line).into()
                        })
                        .text_size(px(type_scale::XS3))
                        .font_weight(if active_scope == desk_protocol::SessionAgentsScope::Past {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(rgb(
                            if active_scope == desk_protocol::SessionAgentsScope::Past {
                                palette.running
                            } else {
                                palette.fg3
                            },
                        ))
                        .when_some(on_scope_past, |el, cb| {
                            el.on_click(move |_, win, cx| {
                                cb(desk_protocol::SessionAgentsScope::Past, win, cx);
                            })
                        })
                        .child(past_tab_label),
                ),
        );
    if let Some(on_refresh) = actions.on_refresh {
        let busy = view.loading || view.loading_more;
        header_row = header_row.child(
            div()
                .id("overview-agents-refresh-btn")
                .tab_index(0)
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S1_5U))
                .py(px(space::S0_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if busy { palette.fg4 } else { palette.fg2 }))
                .when(!busy, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .on_click(move |_, win, cx| on_refresh(win, cx))
                })
                .child(lang.text("새로고침", "Refresh")),
        );
    }

    let mut agents_box = div()
        .id("overview-agents-detail")
        .w_full()
        .flex_shrink_0()
        .px(px(space::S2U))
        .pb(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(header_row);

    if let Some(notice) = view.notice.map(str::trim).filter(|s| !s.is_empty()) {
        agents_box = agents_box.child(
            div()
                .id("overview-agents-cursor-notice")
                .w_full()
                .p(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg2))
                .child(notice.to_string()),
        );
    }

    if let Some(err) = view.error.map(str::trim).filter(|s| !s.is_empty()) {
        let on_retry = actions.on_retry.clone();
        agents_box = agents_box.child(
            div()
                .id("overview-agents-error-box")
                .w_full()
                .p(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(palette.tint_bg(palette.failed))
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(palette.tint_border(palette.failed))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.failed))
                        .child(err.to_string()),
                )
                .when_some(on_retry, |el, cb| {
                    el.child(
                        div()
                            .id("overview-agents-retry-btn")
                            .tab_index(0)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .on_click(move |_, win, cx| cb(win, cx))
                            .child(lang.text("다시 시도", "Retry")),
                    )
                }),
        );
    }

    if let Some(resp) = scoped_response {
        if resp.is_counts_unobservable() {
            let reason_line = match resp.observation {
                desk_protocol::SessionAgentsObservation::Unsupported => lang.text(
                    "확인할 수 없음 · 이 제공자는 팀원 목록을 알려 주지 않아 전체 수를 확인할 수 없어요.",
                    "Unconfirmed · This provider does not report teammate activity.",
                ),
                _ => lang.text(
                    "확인할 수 없음 · 지금은 일부 에이전트 기록을 읽을 수 없어요.",
                    "Unconfirmed · Some agent activity cannot be read right now.",
                ),
            };
            agents_box = agents_box.child(
                div()
                    .id("overview-agents-unobservable-notice")
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(palette.tint_bg(palette.needs))
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.needs))
                    .child(reason_line),
            );
        } else if let Some(counts) = resp.counts.as_ref()
            && (counts.failed > 0 || counts.blocked > 0 || counts.unconfirmed > 0)
        {
            let mut alert_parts = Vec::new();
            if counts.blocked > 0 {
                alert_parts.push(if is_en {
                    format!("Blocked {}", counts.blocked)
                } else {
                    format!("막힘 {}", counts.blocked)
                });
            }
            if counts.failed > 0 {
                alert_parts.push(if is_en {
                    format!("Failed {}", counts.failed)
                } else {
                    format!("실패 {}", counts.failed)
                });
            }
            if counts.unconfirmed > 0 {
                alert_parts.push(if is_en {
                    format!("Unconfirmed {}", counts.unconfirmed)
                } else {
                    format!("확인할 수 없음 {}", counts.unconfirmed)
                });
            }
            agents_box = agents_box.child(
                div()
                    .id("overview-agents-summary-counts")
                    .w_full()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg2))
                    .child(alert_parts.join(" · ")),
            );
        }

        if let Some(tc) = resp.task_counts.as_ref() {
            agents_box = agents_box.child(
                div()
                    .id("overview-agents-task-counts")
                    .w_full()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(if is_en {
                        format!(
                            "PM tasks: {} active · {} done · {} failed",
                            tc.active, tc.done, tc.failed
                        )
                    } else {
                        format!(
                            "PM 작업: 진행/대기 {} · 완료 {} · 실패 {}",
                            tc.active, tc.done, tc.failed
                        )
                    }),
            );
        }

        if resp.items.is_empty() {
            agents_box = agents_box.child(
                div()
                    .id("overview-agents-empty")
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg4))
                    .child(if resp.is_counts_unobservable() {
                        lang.text(
                            "표시할 수 있는 에이전트 기록이 없어요.",
                            "No observable agent entries.",
                        )
                    } else if active_scope == desk_protocol::SessionAgentsScope::Active {
                        lang.text("작업 중인 에이전트가 없어요.", "No active agents.")
                    } else {
                        lang.text("이전 실행 기록이 없어요.", "No past agent runs.")
                    }),
            );
        } else {
            let title_by_key: std::collections::HashMap<&str, String> = resp
                .items
                .iter()
                .map(|entry| (entry.key.as_str(), entry.display_title(is_en)))
                .collect();
            for (ix, item) in resp.items.iter().enumerate() {
                let (st_label, st_tone) = session_agent_status_meta(&item.status, lang);
                let st_fg = match st_tone {
                    StatusTone::Done => rgb(palette.done),
                    StatusTone::Failed => rgb(palette.failed),
                    StatusTone::Needs => rgb(palette.needs),
                    StatusTone::Running => rgb(palette.running),
                    _ => rgb(palette.fg3),
                };
                let parent_title = item
                    .parent_key
                    .as_deref()
                    .and_then(|pk| title_by_key.get(pk))
                    .map(String::as_str);
                let parent_label =
                    format_agent_parent_label(item.parent_key.as_deref(), parent_title, lang);
                let time_range = format_agent_time_range(
                    item.started_at.as_deref(),
                    item.ended_at.as_deref(),
                    lang,
                );
                let mut meta_parts = Vec::new();
                meta_parts.push(
                    if item.kind.eq_ignore_ascii_case("task") {
                        lang.text("작업", "Task")
                    } else {
                        lang.text("팀원", "Teammate")
                    }
                    .to_string(),
                );
                if let Some(role) = item
                    .role
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta_parts.push(role.to_string());
                }
                if let Some(model) = item
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta_parts.push(model.to_string());
                } else if let Some(prov) = item
                    .provider
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta_parts.push(prov.to_string());
                }
                if let Some(acct) = item
                    .account_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta_parts.push(acct.to_string());
                }
                if let Some(attempt) = item.attempt {
                    meta_parts.push(if is_en {
                        format!("Attempt {attempt}")
                    } else {
                        format!("시도 {attempt}")
                    });
                }
                if let Some(reason_label) =
                    desk_protocol::format_agent_reason_label(item.reason.as_deref(), is_en)
                {
                    meta_parts.push(reason_label.to_string());
                }
                if !item.unobserved.is_empty() {
                    meta_parts.push(
                        lang.text("팀원 확인할 수 없음", "Teammates unconfirmed")
                            .to_string(),
                    );
                }
                let click_cb = actions.on_open_item.clone();
                let item_for_click = item.clone();
                let title_text = item.display_title(is_en);
                let has_parent = item
                    .parent_key
                    .as_deref()
                    .is_some_and(|pk| !pk.trim().is_empty());
                let mut row = div()
                    .id(("overview-agent-row", ix))
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .when(has_parent, |el| el.ml(px(space::S3U)));
                if let Some(cb) = click_cb {
                    row = row
                        .tab_index(0)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .on_click(move |_, win, cx| cb(item_for_click.clone(), win, cx));
                }
                row = row
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .child(title_text),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(st_fg)
                                            .child(st_label),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg3))
                                            .child("›"),
                                    ),
                            ),
                    )
                    .when(!meta_parts.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .child(meta_parts.join(" · ")),
                        )
                    });
                let _ = (parent_label, time_range);
                if has_parent {
                    agents_box = agents_box.child(div().w_full().pl(px(space::S3U)).child(row));
                } else {
                    agents_box = agents_box.child(row);
                }
            }
        }

        if let Some(preview) = view.selected_preview {
            let (p_status, _) = session_agent_status_meta(&preview.status, lang);
            let p_reason =
                desk_protocol::format_agent_reason_label(preview.reason.as_deref(), is_en);
            let p_time = format_agent_time_range(
                preview.started_at.as_deref(),
                preview.ended_at.as_deref(),
                lang,
            );
            let on_close = actions.on_close_preview.clone();
            agents_box = agents_box.child(
                div()
                    .id("overview-agent-preview-card")
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s1))
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(rgba(palette.line2))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(preview.display_title(is_en)),
                            )
                            .when_some(on_close, |el, cb| {
                                el.child(
                                    div()
                                        .id("overview-agent-preview-close")
                                        .tab_index(0)
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg2))
                                        .on_click(move |_, win, cx| cb(win, cx))
                                        .child(lang.text("닫기", "Close")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(match p_reason {
                                Some(reason) => format!("{p_status} · {reason}"),
                                None => p_status.to_string(),
                            }),
                    )
                    .when_some(p_time, |el, time_line| {
                        el.child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg4))
                                .child(time_line),
                        )
                    })
                    .when_some(
                        preview
                            .detail
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string),
                        |el, detail_line| {
                            el.child(
                                div()
                                    .w_full()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg2))
                                    .child(detail_line),
                            )
                        },
                    ),
            );
        }

        if let Some(next_cur) = resp
            .next_cursor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
        {
            let loading_more = view.loading_more;
            let on_load_more = actions.on_load_more.clone();
            agents_box = agents_box.child(
                div()
                    .id("overview-agents-load-more")
                    .tab_index(0)
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .when(!loading_more, |el| {
                        el.when_some(on_load_more, |btn, cb| {
                            let cur = next_cur.clone();
                            btn.cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_click(move |_, win, cx| cb(cur.clone(), win, cx))
                        })
                    })
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .child(if loading_more {
                        lang.text("불러오는 중…", "Loading…")
                    } else {
                        lang.text("더 보기", "Load more")
                    }),
            );
        }
    } else if view.loading {
        agents_box = agents_box.child(
            div()
                .id("overview-agents-loading")
                .w_full()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg4))
                .child(lang.text("에이전트 목록을 불러오는 중이에요.", "Loading agents...")),
        );
    } else if view.error.is_none() {
        agents_box = agents_box.child(
            div()
                .id("overview-agents-unfetched")
                .w_full()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg4))
                .child(lang.text(
                    "아직 조회하지 않았거나 오프라인 상태예요.",
                    "Not loaded yet or offline.",
                )),
        );
    }

    agents_box
}

pub(crate) fn session_agent_status_meta(
    status: &str,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match status.trim().to_ascii_lowercase().as_str() {
        "running" => (lang.text("진행 중", "Running"), StatusTone::Running),
        "waiting" => (lang.text("대기", "Waiting"), StatusTone::Needs),
        "blocked" => (lang.text("막힘", "Blocked"), StatusTone::Needs),
        "done" => (lang.text("완료", "Done"), StatusTone::Done),
        "failed" => (lang.text("실패", "Failed"), StatusTone::Failed),
        "cancelled" => (lang.text("취소됨", "Cancelled"), StatusTone::Idle),
        _ => (
            lang.text("확인할 수 없음", "Unconfirmed"),
            StatusTone::Needs,
        ),
    }
}

pub(super) const OVERVIEW_FLOW_MAX_VISIBLE_STEPS: usize = 4;

fn flow_step_state(status: &str) -> PartState {
    match status.trim().to_ascii_lowercase().as_str() {
        "waiting_human" | "waiting" | "needs_input" | "blocked" => PartState::Waiting,
        "failed" | "error" => PartState::Failed,
        "done" | "completed" | "merged" => PartState::Done,
        "running" | "in_progress" | "active" => PartState::Running,
        _ => PartState::Empty,
    }
}

fn flow_step_owner_display(step: &SessionFlowStep) -> String {
    let owner = step.owner_name.trim();
    if !owner.is_empty() {
        return owner.to_string();
    }
    step.provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
        .to_string()
}

pub(super) fn map_flow_steps(steps: &[SessionFlowStep]) -> Vec<NaraFlowStep> {
    if steps.len() < 2 {
        return Vec::new();
    }
    steps
        .iter()
        .map(|step| NaraFlowStep {
            label: step.label.clone(),
            owner: flow_step_owner_display(step),
            state: flow_step_state(&step.status),
        })
        .collect()
}

pub(super) fn overview_flow_preview_window(
    steps: &[NaraFlowStep],
    max_visible: usize,
) -> (&[NaraFlowStep], usize) {
    if max_visible == 0 || steps.len() <= max_visible {
        return (steps, 0);
    }
    let focus = steps
        .iter()
        .position(|s| {
            matches!(
                s.state,
                PartState::Waiting | PartState::Failed | PartState::Running
            )
        })
        .unwrap_or_else(|| {
            if steps.iter().all(|s| s.state == PartState::Done) {
                steps.len() - 1
            } else {
                0
            }
        });
    let half = max_visible / 2;
    let start = focus
        .saturating_sub(half)
        .min(steps.len().saturating_sub(max_visible));
    let end = start + max_visible;
    (&steps[start..end], steps.len() - max_visible)
}

fn flow_step_status_label(status: &str, lang: NaraDisplayLang) -> &'static str {
    match flow_step_state(status) {
        PartState::Waiting => lang.text("확인 대기", "Waiting"),
        PartState::Failed => lang.text("실패", "Failed"),
        PartState::Done => lang.text("완료", "Done"),
        PartState::Running => lang.text("진행 중", "Active"),
        _ => lang.text("대기", "Pending"),
    }
}

fn flow_owner_kind_label(owner_kind: &str, lang: NaraDisplayLang) -> Option<&'static str> {
    match owner_kind.trim().to_ascii_lowercase().as_str() {
        "human" => Some(lang.text("사람", "Human")),
        "bot" => Some(lang.text("봇", "Bot")),
        "provider" => Some(lang.text("모델", "Provider")),
        _ => None,
    }
}

fn format_artifact_size(bytes: i64) -> String {
    if bytes <= 0 {
        return String::new();
    }
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn format_schedule_run_ms(ms: i64) -> Option<String> {
    let dt = chrono::DateTime::from_timestamp_millis(ms)?;
    let local = dt.with_timezone(&chrono::Local);
    Some(local.format("%m/%d %H:%M").to_string())
}

fn format_schedule_autonomy_label(raw: &str, lang: NaraDisplayLang) -> String {
    let trimmed = raw.trim();
    match NaraAutonomyLevel::from_wire(trimmed) {
        Some(level) => format!("{} ({trimmed})", level.label(lang)),
        None => trimmed.to_string(),
    }
}

fn format_schedule_question_reason(reason: &str, lang: NaraDisplayLang) -> String {
    match reason.trim() {
        "missing_cycle" => lang
            .text(
                "반복 주기가 필요해요. (예: 매일, 매주 월요일)",
                "Repeat cycle is needed (e.g. daily, every Monday).",
            )
            .to_string(),
        "missing_time" => lang
            .text(
                "실행 시각이 필요해요. (예: 오전 9시)",
                "Run time is needed (e.g. 9:00 AM).",
            )
            .to_string(),
        "missing_weekday" => lang
            .text("실행할 요일을 알려 주세요.", "Specify the day of week.")
            .to_string(),
        "missing_day" => lang
            .text("실행할 날짜를 알려 주세요.", "Specify the day of month.")
            .to_string(),
        "one_time" => lang
            .text(
                "한 번만 실행하는 요청은 반복 예약으로 저장할 수 없어요.",
                "One-time requests cannot be saved as a repeating schedule.",
            )
            .to_string(),
        "unsupported_cycle" => lang
            .text(
                "지원하지 않는 반복 표현이에요. 하나의 주기와 시각으로 적어 주세요.",
                "Unsupported repeat expression. Enter a single cycle and time.",
            )
            .to_string(),
        other => other.to_string(),
    }
}

fn format_schedule_pause_reason(reason: &str, lang: NaraDisplayLang) -> String {
    match reason.trim() {
        "user" => lang
            .text("사용자가 일시정지함", "Paused by user")
            .to_string(),
        "session_archived" => lang
            .text("대화 보관으로 일시정지됨", "Paused: conversation archived")
            .to_string(),
        "project_archived" => lang
            .text("프로젝트 보관으로 일시정지됨", "Paused: project archived")
            .to_string(),
        "host_restored" => lang
            .text("호스트 복원으로 일시정지됨", "Paused: host restored")
            .to_string(),
        other => other.to_string(),
    }
}

fn format_schedule_run_reason(reason: &str, lang: NaraDisplayLang) -> String {
    match reason.trim() {
        "missed" => lang
            .text("놓친 회차로 건너뜀", "Skipped missed occurrence")
            .to_string(),
        "turn_running" => lang
            .text("이미 실행 중인 턴이 있음", "A turn is already running")
            .to_string(),
        "waiting_for_user" => lang
            .text("사용자 응답을 기다리는 중", "Waiting for user response")
            .to_string(),
        "limit_resume_waiting" => lang
            .text(
                "한도 재개 예약이 대기 중",
                "Limit resume reservation waiting",
            )
            .to_string(),
        "messages_waiting" => lang
            .text("대기 중인 메시지가 있음", "Queued messages are waiting")
            .to_string(),
        "workspace_busy" => lang
            .text("작업 폴더가 다른 작업에 사용 중", "Workspace is busy")
            .to_string(),
        "automations_paused" => lang
            .text(
                "전체 자동화가 일시정지됨",
                "Automations are globally paused",
            )
            .to_string(),
        "unavailable" => lang
            .text("실행할 수 없는 상태", "Currently unavailable")
            .to_string(),
        "session_archived" => lang
            .text("보관된 대화", "Conversation archived")
            .to_string(),
        "project_archived" => lang.text("보관된 프로젝트", "Project archived").to_string(),
        "host_restored" => lang
            .text(
                "호스트 복원 후 재개 필요",
                "Resume required after host restore",
            )
            .to_string(),
        "install_origin_unknown" => lang
            .text(
                "설치 출처 확인이 필요함",
                "Installation origin confirmation required",
            )
            .to_string(),
        "pm_conversation" => lang
            .text(
                "PM 대화에서는 실행할 수 없음",
                "Not allowed in PM conversation",
            )
            .to_string(),
        "work_conversation" => lang
            .text(
                "작업에 묶인 대화에서는 실행할 수 없음",
                "Not allowed in work conversation",
            )
            .to_string(),
        "automated_conversation" => lang
            .text(
                "자동화 대화에서는 실행할 수 없음",
                "Not allowed in automated conversation",
            )
            .to_string(),
        "read_only_conversation" => lang
            .text(
                "읽기 전용 대화에서는 실행할 수 없음",
                "Not allowed in read-only conversation",
            )
            .to_string(),
        other => other.to_string(),
    }
}

pub(super) fn format_schedule_run_rejection_notice(
    run: &desk_protocol::SessionScheduleRun,
    lang: NaraDisplayLang,
) -> String {
    let reason = run
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| format_schedule_run_reason(raw, lang));
    match (run.decision.trim(), reason, lang) {
        ("rejected", Some(detail), NaraDisplayLang::Ko) => {
            format!("지금 실행이 거절됐어요: {detail}")
        }
        ("rejected", None, NaraDisplayLang::Ko) => "지금 실행이 거절됐어요.".to_string(),
        ("rejected", Some(detail), NaraDisplayLang::En) => {
            format!("Run now was rejected: {detail}")
        }
        ("rejected", None, NaraDisplayLang::En) => "Run now was rejected.".to_string(),
        ("held" | "skipped", Some(detail), NaraDisplayLang::Ko) => {
            format!("지금 실행이 보류됐어요: {detail}")
        }
        ("held" | "skipped", None, NaraDisplayLang::Ko) => "지금 실행이 보류됐어요.".to_string(),
        ("held" | "skipped", Some(detail), NaraDisplayLang::En) => {
            format!("Run now was held: {detail}")
        }
        ("held" | "skipped", None, NaraDisplayLang::En) => "Run now was held.".to_string(),
        (decision, Some(detail), NaraDisplayLang::Ko) => {
            format!("예약을 실행하지 못했어요 ({decision}): {detail}")
        }
        (decision, None, NaraDisplayLang::Ko) => {
            format!("예약을 실행하지 못했어요 ({decision}).")
        }
        (decision, Some(detail), NaraDisplayLang::En) => {
            format!("Schedule run did not start ({decision}): {detail}")
        }
        (decision, None, NaraDisplayLang::En) => {
            format!("Schedule run did not start ({decision}).")
        }
    }
}

fn format_schedule_run_summary(
    run: &desk_protocol::SessionScheduleRun,
    active: bool,
    lang: NaraDisplayLang,
) -> String {
    let prefix = if active {
        lang.text("진행 중 실행", "Active run")
    } else {
        lang.text("최근 실행", "Last run")
    };
    let status_label = match run.status.trim() {
        "running" => lang.text("실행 중", "Running"),
        "completed" => lang.text("완료", "Completed"),
        "interrupted" => lang.text("중단됨", "Interrupted"),
        "failed" => lang.text("실패", "Failed"),
        "rejected" => lang.text("거절됨", "Rejected"),
        "skipped" => lang.text("건너뜀", "Skipped"),
        "held" => lang.text("보류됨", "Held"),
        other if !other.is_empty() => other,
        _ => match run.decision.trim() {
            "started" => lang.text("시작됨", "Started"),
            "rejected" => lang.text("거절됨", "Rejected"),
            "skipped" => lang.text("건너뜀", "Skipped"),
            "held" => lang.text("보류됨", "Held"),
            other => other,
        },
    };
    let mut parts = vec![format!("{prefix}: {status_label}")];
    if let Some(reason) = run
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format_schedule_run_reason(reason, lang));
    }
    if run.missed_count > 0 {
        parts.push(match lang {
            NaraDisplayLang::Ko => format!("누락 {}회", run.missed_count),
            NaraDisplayLang::En => format!("{} missed", run.missed_count),
        });
    }
    parts.join(" · ")
}

pub(super) fn render_session_flow_detail_drawer(
    steps: &[SessionFlowStep],
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    close: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let mut body = div()
        .p(px(space::S3U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    if steps.is_empty() {
        body = body.child(
            div()
                .text_size(px(type_scale::UI))
                .text_color(rgb(palette.text_secondary))
                .child(lang.text("표시할 진행 단계가 없어요.", "No progress steps to show.")),
        );
    } else {
        for (idx, step) in steps.iter().enumerate() {
            let state = flow_step_state(&step.status);
            let dot_color = match state {
                PartState::Waiting => rgb(palette.needs),
                PartState::Failed => rgb(palette.failed),
                PartState::Done => rgb(palette.done),
                PartState::Running => rgb(palette.fg),
                _ => rgb(palette.s3),
            };
            let owner = flow_step_owner_display(step);
            let owner_kind = flow_owner_kind_label(&step.owner_kind, lang);
            let status_label = flow_step_status_label(&step.status, lang);
            let mut meta_parts: Vec<String> = vec![status_label.to_string()];
            if !owner.is_empty() {
                meta_parts.push(owner);
            }
            if let Some(kind) = owner_kind {
                meta_parts.push(kind.to_string());
            }
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .min_w(px(nara_layout::ZERO_PX))
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .flex()
                    .items_start()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .mt(px(space::S1_5U))
                            .size(px(nara_layout::FLOW_DOT_SIZE_PX))
                            .flex_shrink_0()
                            .rounded(px(radius::PILL))
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .line_height(px(type_scale::LH_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.text_primary))
                                    .child(format!("{}. {}", idx + 1, step.label)),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.text_tertiary))
                                    .child(meta_parts.join(" · ")),
                            ),
                    ),
            );
        }
    }
    div()
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .bg(rgb(palette.surface_card))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.border_subtle))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(format!(
                            "{} ({})",
                            lang.text("진행 상세", "Progress details"),
                            steps.len()
                        )),
                )
                .child(
                    div()
                        .id("close-session-flow-detail")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.text_secondary))
                        .on_click(close)
                        .child(lang.text("닫기", "Close")),
                ),
        )
        .child(
            div()
                .id("session-flow-detail-list")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
}

const MAX_NOTEBOOK_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;
const UNSUPPORTED_HTML_ARTIFACT_MSG: &str = "귀속이 확인되지 않은 HTML 결과는 보안상 열 수 없어요";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionArtifactViewerAction {
    SelectTab(FileViewerTab),
    SetHtmlRaw(bool),
    ToggleExpand,
    Copy,
    PageTable(usize),
    PageCode(usize),
    SetFindQuery { epoch: u64, query: String },
    StepFind { epoch: u64, delta: isize },
    Retry,
    Close,
}

pub(super) enum SessionArtifactFetchResult {
    HtmlPreview {
        expected_item_id: String,
        result: Result<ArtifactHtmlPreviewResponse, Option<u16>>,
    },
    File {
        meta: SessionArtifactRecord,
        content_type: Option<String>,
        bytes: Vec<u8>,
    },
    MetaOnly(SessionArtifactRecord),
    UnsupportedHtml,
    Error(FileViewerClientError),
}

pub(super) struct SessionArtifactViewer {
    pub(super) active_artifact: Option<SessionArtifactRecord>,
    scope_connection_gen: Option<u64>,
    scope_connection_scope: Option<String>,
    scope_session_id: Option<String>,
    pub(super) viewer_state: FileViewerState,
    pub(super) html_preview: Option<HtmlResultPreview>,
    pub(super) html_show_raw: bool,
    pub(super) scroll: ScrollHandle,
    pub(super) focus_handle: FocusHandle,
    pub(super) find_input: Entity<FileViewerFindInput>,
    tracked_viewer_image: Option<Arc<gpui::RenderImage>>,
    retired_viewer_images: Vec<Arc<gpui::RenderImage>>,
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

fn artifact_copyable_text(viewer: &FileViewerState) -> Option<String> {
    if viewer.load_state != FileViewerLoadState::Ready {
        return None;
    }
    let meta = viewer.meta.as_ref()?;
    if is_executable_file(meta) || meta.size_bytes > MAX_EXPORT_BYTES {
        return None;
    }
    match meta.viewer_kind {
        ViewerKind::Image | ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video => None,
        ViewerKind::Binary => (viewer.active_tab == FileViewerTab::Hex)
            .then(|| {
                viewer
                    .raw_bytes
                    .as_deref()
                    .filter(|b| !b.is_empty())
                    .map(|b| format_hex_dump(b, MAX_HEX_PREVIEW_BYTES))
            })
            .flatten(),
        ViewerKind::Html
        | ViewerKind::Svg
        | ViewerKind::Markdown
        | ViewerKind::Csv
        | ViewerKind::Json
        | ViewerKind::Code
        | ViewerKind::Executable => viewer
            .text_content
            .clone()
            .or_else(|| viewer.sanitized_preview.clone()),
    }
}

impl SessionArtifactViewer {
    pub(super) fn new(focus_handle: FocusHandle, find_input: Entity<FileViewerFindInput>) -> Self {
        Self {
            active_artifact: None,
            scope_connection_gen: None,
            scope_connection_scope: None,
            scope_session_id: None,
            viewer_state: FileViewerState::new(false),
            html_preview: None,
            html_show_raw: false,
            scroll: ScrollHandle::new(),
            focus_handle,
            find_input,
            tracked_viewer_image: None,
            retired_viewer_images: Vec::new(),
        }
    }

    pub(super) fn sync_tracked_viewer_image(&mut self) {
        if let Some(retired) = take_replaced_viewer_image(
            &mut self.tracked_viewer_image,
            self.viewer_state.decoded_image.as_ref(),
        ) {
            self.retired_viewer_images.push(retired);
        }
        self.retired_viewer_images
            .extend(self.viewer_state.take_retired_viewer_images());
    }

    pub(super) fn release_retired_viewer_images(&mut self, cx: &mut App) {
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

    pub(super) fn copyable_text(&self) -> Option<String> {
        artifact_copyable_text(&self.viewer_state)
    }

    pub(super) fn prepare_find_input(
        &self,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        action_tx: async_channel::Sender<crate::backend::BackendMsg>,
        cx: &mut App,
    ) {
        let epoch = self.viewer_state.find_epoch;
        let query = self.viewer_state.find_query.clone();
        let tx_change = action_tx.clone();
        let tx_step = action_tx;
        self.find_input.update(cx, |input, _| {
            input.sync_state(
                epoch,
                &query,
                palette,
                lang,
                Arc::new(move |epoch, query| {
                    let _ = tx_change.try_send(
                        crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::SetFindQuery { epoch, query },
                        ),
                    );
                }),
                Arc::new(move |epoch, delta| {
                    let _ =
                        tx_step.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::StepFind { epoch, delta },
                        ));
                }),
            );
        });
    }

    pub(super) fn is_visible(&self) -> bool {
        self.active_artifact.is_some()
            || self.viewer_state.load_state == FileViewerLoadState::Revoked
    }

    pub(super) fn is_attributed_html_ready(&self) -> bool {
        self.viewer_state.load_state == FileViewerLoadState::Ready && self.html_preview.is_some()
    }

    pub(super) fn begin_open(
        &mut self,
        artifact: SessionArtifactRecord,
        conn_gen: u64,
        conn_scope: String,
        session_id: String,
    ) -> Option<u64> {
        if !is_valid_artifact_id(&artifact.id)
            || artifact.session_id.as_deref() != Some(session_id.as_str())
        {
            self.close();
            self.viewer_state.load_state = FileViewerLoadState::Failed(
                "이 결과 파일은 현재 대화에서 열 수 없어요".to_string(),
            );
            self.viewer_state.error_message =
                Some("이 결과 파일은 현재 대화에서 열 수 없어요".to_string());
            self.active_artifact = Some(artifact);
            return None;
        }
        let req_gen = self
            .viewer_state
            .begin_open(format!("artifact:{session_id}"), artifact.id.clone());
        self.viewer_state.status_message = None;
        self.html_preview = None;
        self.html_show_raw = false;
        self.scope_connection_gen = Some(conn_gen);
        self.scope_connection_scope = Some(conn_scope);
        self.scope_session_id = Some(session_id);
        self.active_artifact = Some(artifact);
        self.sync_tracked_viewer_image();
        Some(req_gen)
    }

    pub(super) fn apply_loaded(
        &mut self,
        conn_gen: u64,
        conn_scope: Option<&str>,
        active_session_id: Option<&str>,
        request_gen: u64,
        result: SessionArtifactFetchResult,
    ) -> bool {
        if self.scope_connection_gen != Some(conn_gen)
            || self.scope_connection_scope.as_deref() != conn_scope
            || self.scope_session_id.as_deref() != active_session_id
            || self.viewer_state.request_generation != request_gen
        {
            return false;
        }
        let (Some(active), Some(session_id)) =
            (self.active_artifact.clone(), self.scope_session_id.clone())
        else {
            return false;
        };
        match result {
            SessionArtifactFetchResult::HtmlPreview {
                expected_item_id,
                result,
            } => match result {
                Ok(preview) => {
                    if preview.artifact_id != active.id
                        || preview.session_id != session_id
                        || preview.item_id != expected_item_id
                        || preview.html_preview.schema != HTML_PREVIEW_SCHEMA
                        || preview.raw_source.contains('\0')
                    {
                        self.set_failed("결과 미리보기 응답이 일치하지 않아요".to_string());
                        return true;
                    }
                    let size_bytes = u64::try_from(active.size_bytes.max(0))
                        .unwrap_or(0)
                        .max(preview.raw_source.len() as u64);
                    let etag = artifact_etag_for_viewer(&active, preview.raw_source.as_bytes());
                    self.viewer_state.meta = Some(FileMetaResponse {
                        exists: true,
                        path: active.id.clone(),
                        name: if preview.title.trim().is_empty() {
                            active.name.clone()
                        } else {
                            preview.title
                        },
                        size_bytes,
                        etag: etag.clone(),
                        viewer_kind: ViewerKind::Html,
                        mime_type: "text/html".to_string(),
                        is_executable: false,
                        previewable: true,
                        max_preview_bytes: MAX_TEXT_PREVIEW_BYTES,
                    });
                    self.viewer_state.active_etag = Some(etag);
                    self.viewer_state.text_content = Some(preview.raw_source);
                    self.viewer_state.sanitized_preview = None;
                    self.viewer_state.decoded_image = None;
                    self.viewer_state.raw_bytes = None;
                    self.viewer_state.raw_bytes_is_complete = false;
                    self.viewer_state.active_tab = FileViewerTab::Preview;
                    self.viewer_state.reset_find();
                    self.viewer_state.load_state = FileViewerLoadState::Ready;
                    self.viewer_state.status_message = None;
                    self.viewer_state.error_message = None;
                    self.html_preview = Some(preview.html_preview);
                    self.html_show_raw = false;
                }
                Err(status) if is_artifact_access_denied_status(status) => {
                    self.wipe_on_revocation();
                }
                Err(Some(413)) => {
                    self.set_failed("파일 크기가 미리보기 제한을 넘었어요".to_string());
                }
                Err(Some(409)) => {
                    self.set_failed("결과 내용이 바뀌어 다시 확인이 필요해요".to_string());
                }
                Err(Some(422)) => {
                    self.set_failed("UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string());
                }
                Err(_) => {
                    self.set_failed("결과 미리보기를 불러오지 못했어요".to_string());
                }
            },
            SessionArtifactFetchResult::MetaOnly(meta) => {
                if meta.id != active.id || meta.session_id.as_deref() != Some(session_id.as_str()) {
                    self.wipe_on_revocation();
                    return true;
                }
                if active.is_executable
                    || meta.is_executable
                    || is_executable_artifact_name(&meta.name)
                {
                    self.set_failed("실행 파일은 보안상 미리 볼 수 없어요".to_string());
                    return true;
                }
                let (viewer_kind, mime_type) = classify_meta_only_kind(&meta);
                let etag = artifact_etag_for_viewer(&meta, meta.id.as_bytes());
                self.viewer_state.meta = Some(FileMetaResponse {
                    exists: true,
                    path: meta.id.clone(),
                    name: meta.name.clone(),
                    size_bytes: u64::try_from(meta.size_bytes.max(0)).unwrap_or(0),
                    etag: etag.clone(),
                    viewer_kind,
                    mime_type,
                    is_executable: false,
                    previewable: false,
                    max_preview_bytes: 0,
                });
                self.viewer_state.active_etag = Some(etag);
                self.viewer_state.active_tab = FileViewerTab::Preview;
                self.viewer_state.reset_find();
                self.viewer_state.load_state = FileViewerLoadState::Ready;
                self.viewer_state.status_message = None;
                self.viewer_state.error_message = None;
                self.active_artifact = Some(meta);
            }
            SessionArtifactFetchResult::File {
                meta,
                content_type,
                bytes,
            } => {
                if meta.id != active.id || meta.session_id.as_deref() != Some(session_id.as_str()) {
                    self.wipe_on_revocation();
                    return true;
                }
                if active.is_executable
                    || meta.is_executable
                    || is_executable_artifact_name(&meta.name)
                    || has_executable_magic(&bytes)
                {
                    self.set_failed("실행 파일은 보안상 미리 볼 수 없어요".to_string());
                    return true;
                }
                let (viewer_kind, mime_type, previewable) =
                    classify_artifact_viewer_meta(&meta, content_type.as_deref(), &bytes);
                let etag = artifact_etag_for_viewer(&meta, &bytes);
                let size_bytes = u64::try_from(meta.size_bytes.max(0))
                    .unwrap_or(0)
                    .max(bytes.len() as u64);
                let max_preview_bytes = if viewer_kind == ViewerKind::Json
                    && (is_notebook_artifact_meta(&meta)
                        || content_type.as_deref().map(normalized_mime).as_deref()
                            == Some("application/x-ipynb+json"))
                {
                    MAX_NOTEBOOK_PREVIEW_BYTES
                } else {
                    viewer_kind.max_preview_bytes()
                };
                let file_meta = FileMetaResponse {
                    exists: true,
                    path: meta.id.clone(),
                    name: meta.name.clone(),
                    size_bytes,
                    etag: etag.clone(),
                    viewer_kind,
                    mime_type,
                    is_executable: false,
                    previewable,
                    max_preview_bytes,
                };
                self.viewer_state.meta = Some(file_meta);
                self.viewer_state.active_etag = Some(etag);
                self.viewer_state.text_content = None;
                self.viewer_state.sanitized_preview = None;
                self.viewer_state.decoded_image = None;
                self.viewer_state.raw_bytes = None;
                self.viewer_state.raw_bytes_is_complete = false;
                self.viewer_state.svg_decode_attempted = false;
                self.viewer_state.svg_block_reason = None;
                self.viewer_state.table_page = 0;
                self.viewer_state.code_page = 0;
                self.viewer_state.reset_find();
                self.viewer_state.status_message = None;
                self.viewer_state.error_message = None;
                match viewer_kind {
                    ViewerKind::Executable => {
                        self.set_failed("실행 파일은 보안상 미리 볼 수 없어요".to_string());
                        return true;
                    }
                    ViewerKind::Image => match decode_raster_preview_bytes(&bytes) {
                        Ok(img) => {
                            self.viewer_state.decoded_image = Some(img);
                            self.viewer_state.active_tab = FileViewerTab::Preview;
                            self.viewer_state.load_state = FileViewerLoadState::Ready;
                        }
                        Err(msg) => {
                            self.set_failed(msg);
                            return true;
                        }
                    },
                    ViewerKind::Svg => match valid_utf8_no_nul(&bytes) {
                        Some(text) => {
                            self.viewer_state.svg_decode_attempted = true;
                            match decode_safe_svg_preview(&text, Some(&text)) {
                                Ok(img) => {
                                    self.viewer_state.decoded_image = Some(img);
                                    self.viewer_state.svg_block_reason = None;
                                }
                                Err(reason) => {
                                    self.viewer_state.decoded_image = None;
                                    self.viewer_state.svg_block_reason = Some(reason);
                                }
                            }
                            self.viewer_state.text_content = Some(text);
                            self.viewer_state.active_tab = FileViewerTab::Preview;
                            self.viewer_state.load_state = FileViewerLoadState::Ready;
                        }
                        None => {
                            self.set_failed("UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string());
                            return true;
                        }
                    },
                    ViewerKind::Html => {
                        self.set_failed(UNSUPPORTED_HTML_ARTIFACT_MSG.to_string());
                        return true;
                    }
                    ViewerKind::Markdown => match valid_utf8_no_nul(&bytes) {
                        Some(text) => {
                            self.viewer_state.text_content = Some(text);
                            self.viewer_state.active_tab = FileViewerTab::Preview;
                            self.viewer_state.load_state = FileViewerLoadState::Ready;
                        }
                        None => {
                            self.set_failed("UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string());
                            return true;
                        }
                    },
                    ViewerKind::Csv => match valid_utf8_no_nul(&bytes) {
                        Some(text) => {
                            self.viewer_state.text_content = Some(text);
                            self.viewer_state.active_tab = FileViewerTab::Table;
                            self.viewer_state.load_state = FileViewerLoadState::Ready;
                        }
                        None => {
                            self.set_failed("UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string());
                            return true;
                        }
                    },
                    ViewerKind::Json => match valid_utf8_no_nul(&bytes) {
                        Some(text) => {
                            self.viewer_state.active_tab =
                                self.viewer_state.initial_json_tab(&text);
                            self.viewer_state.text_content = Some(text);
                            self.viewer_state.load_state = FileViewerLoadState::Ready;
                        }
                        None => {
                            self.set_failed("UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string());
                            return true;
                        }
                    },
                    ViewerKind::Code => match valid_utf8_no_nul(&bytes) {
                        Some(text) => {
                            self.viewer_state.text_content = Some(text);
                            self.viewer_state.active_tab = FileViewerTab::Source;
                            self.viewer_state.load_state = FileViewerLoadState::Ready;
                        }
                        None => {
                            self.set_failed("UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string());
                            return true;
                        }
                    },
                    ViewerKind::Binary => {
                        let cap = bytes.len().min(MAX_HEX_PREVIEW_BYTES);
                        self.viewer_state.raw_bytes = Some(bytes[..cap].to_vec());
                        self.viewer_state.active_tab = FileViewerTab::Hex;
                        self.viewer_state.load_state = FileViewerLoadState::Ready;
                    }
                    ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video => {
                        self.viewer_state.active_tab = FileViewerTab::Preview;
                        self.viewer_state.load_state = FileViewerLoadState::Ready;
                    }
                }
                self.active_artifact = Some(meta);
            }
            SessionArtifactFetchResult::UnsupportedHtml => {
                self.set_failed(UNSUPPORTED_HTML_ARTIFACT_MSG.to_string());
            }
            SessionArtifactFetchResult::Error(err) => {
                if err.is_auth_revoked() || matches!(err, FileViewerClientError::NotFound { .. }) {
                    self.wipe_on_revocation();
                } else if matches!(err, FileViewerClientError::TooLarge { .. }) {
                    self.set_failed("파일 크기가 미리보기 제한을 넘었어요".to_string());
                } else {
                    self.set_failed(err.to_string());
                }
            }
        }
        self.sync_tracked_viewer_image();
        true
    }

    fn set_failed(&mut self, msg: String) {
        self.html_preview = None;
        self.html_show_raw = false;
        self.viewer_state.meta = None;
        self.viewer_state.active_etag = None;
        self.viewer_state.text_content = None;
        self.viewer_state.sanitized_preview = None;
        self.viewer_state.decoded_image = None;
        self.viewer_state.raw_bytes = None;
        self.viewer_state.raw_bytes_is_complete = false;
        self.viewer_state.expanded = false;
        self.viewer_state.reset_find();
        self.viewer_state.status_message = None;
        self.viewer_state.error_message = Some(msg.clone());
        self.viewer_state.load_state = FileViewerLoadState::Failed(msg);
        self.viewer_state.clear_json_cache();
        self.sync_tracked_viewer_image();
    }

    pub(super) fn wipe_on_revocation(&mut self) {
        self.active_artifact = None;
        self.scope_connection_gen = None;
        self.scope_connection_scope = None;
        self.scope_session_id = None;
        self.html_preview = None;
        self.html_show_raw = false;
        self.viewer_state.wipe_on_revocation();
        self.sync_tracked_viewer_image();
    }

    pub(super) fn close(&mut self) {
        self.active_artifact = None;
        self.scope_connection_gen = None;
        self.scope_connection_scope = None;
        self.scope_session_id = None;
        self.html_preview = None;
        self.html_show_raw = false;
        self.viewer_state.close();
        self.sync_tracked_viewer_image();
    }
}

fn is_artifact_access_denied_status(status: Option<u16>) -> bool {
    matches!(status, Some(401 | 403 | 404))
}

fn is_lower_hex_64(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn artifact_etag_for_viewer(record: &SessionArtifactRecord, bytes: &[u8]) -> String {
    if let Some(sha) = record.sha256.as_deref()
        && is_lower_hex_64(sha)
    {
        return format!("\"{sha}\"");
    }
    let digest = sha256_hex(bytes);
    format!("\"{digest}\"")
}

fn artifact_ext_lower(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next()?;
    let (stem, ext) = last.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

fn normalized_mime(raw: &str) -> String {
    raw.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn is_notebook_artifact_meta(record: &SessionArtifactRecord) -> bool {
    let ext = artifact_ext_lower(&record.name);
    let mime = normalized_mime(&record.media_type);
    matches!(ext.as_deref(), Some("ipynb")) || mime == "application/x-ipynb+json"
}

fn is_html_artifact_meta(record: &SessionArtifactRecord) -> bool {
    let ext = artifact_ext_lower(&record.name);
    let mime = normalized_mime(&record.media_type);
    matches!(ext.as_deref(), Some("html" | "htm")) || mime == "text/html"
}

fn artifact_fetch_cap_bytes(record: &SessionArtifactRecord) -> u64 {
    if record.is_executable || is_executable_artifact_name(&record.name) {
        return 0;
    }
    let ext = artifact_ext_lower(&record.name);
    let mime = normalized_mime(&record.media_type);
    if matches!(
        ext.as_deref(),
        Some("pdf" | "mp4" | "m4v" | "mov" | "webm" | "mp3" | "wav" | "ogg" | "flac" | "m4a")
    ) || mime == "application/pdf"
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
    {
        return 0;
    }
    if matches!(ext.as_deref(), Some("svg")) || mime == "image/svg+xml" {
        return MAX_SVG_PREVIEW_BYTES;
    }
    if is_notebook_artifact_meta(record) {
        return MAX_NOTEBOOK_PREVIEW_BYTES;
    }
    if matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    ) || mime.starts_with("image/")
    {
        return MAX_IMAGE_PREVIEW_BYTES;
    }
    MAX_TEXT_PREVIEW_BYTES
}

fn has_executable_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"#!")
        || matches!(
            bytes.get(0..4),
            Some(
                [0xfe, 0xed, 0xfa, 0xce]
                    | [0xfe, 0xed, 0xfa, 0xcf]
                    | [0xce, 0xfa, 0xed, 0xfe]
                    | [0xcf, 0xfa, 0xed, 0xfe]
                    | [0xca, 0xfe, 0xba, 0xbe]
                    | [0xbe, 0xba, 0xfe, 0xca]
            )
        )
}

fn sniff_magic_artifact_kind(bytes: &[u8]) -> Option<(ViewerKind, &'static str)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']) {
        return Some((ViewerKind::Image, "image/png"));
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some((ViewerKind::Image, "image/jpeg"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some((ViewerKind::Image, "image/webp"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some((ViewerKind::Image, "image/gif"));
    }
    if bytes.starts_with(b"%PDF-") {
        return Some((ViewerKind::Pdf, "application/pdf"));
    }
    None
}

fn valid_utf8_no_nul(bytes: &[u8]) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn classify_meta_only_kind(record: &SessionArtifactRecord) -> (ViewerKind, String) {
    let ext = artifact_ext_lower(&record.name);
    let mime = normalized_mime(&record.media_type);
    if matches!(ext.as_deref(), Some("pdf")) || mime == "application/pdf" {
        return (ViewerKind::Pdf, "application/pdf".to_string());
    }
    if matches!(ext.as_deref(), Some("mp3" | "wav" | "ogg" | "flac" | "m4a"))
        || mime.starts_with("audio/")
    {
        return (
            ViewerKind::Audio,
            if mime.starts_with("audio/") {
                mime
            } else {
                "audio/mpeg".to_string()
            },
        );
    }
    if matches!(ext.as_deref(), Some("mp4" | "m4v" | "mov" | "webm")) || mime.starts_with("video/")
    {
        return (
            ViewerKind::Video,
            if mime.starts_with("video/") {
                mime
            } else {
                "video/mp4".to_string()
            },
        );
    }
    (ViewerKind::Binary, "application/octet-stream".to_string())
}

fn classify_artifact_viewer_meta(
    record: &SessionArtifactRecord,
    content_type: Option<&str>,
    bytes: &[u8],
) -> (ViewerKind, String, bool) {
    if record.is_executable
        || is_executable_artifact_name(&record.name)
        || has_executable_magic(bytes)
    {
        return (
            ViewerKind::Executable,
            "application/octet-stream".to_string(),
            false,
        );
    }
    if let Some((kind, mime)) = sniff_magic_artifact_kind(bytes) {
        let previewable = kind == ViewerKind::Image;
        return (kind, mime.to_string(), previewable);
    }
    let ext = artifact_ext_lower(&record.name);
    if matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "pdf")
    ) {
        return (
            ViewerKind::Binary,
            "application/octet-stream".to_string(),
            false,
        );
    }
    if matches!(ext.as_deref(), Some("mp3" | "wav" | "ogg" | "flac" | "m4a")) {
        return (ViewerKind::Audio, "audio/mpeg".to_string(), false);
    }
    if matches!(ext.as_deref(), Some("mp4" | "m4v" | "mov" | "webm")) {
        return (ViewerKind::Video, "video/mp4".to_string(), false);
    }
    if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
        return (
            ViewerKind::Binary,
            "application/octet-stream".to_string(),
            false,
        );
    }
    match ext.as_deref() {
        Some("svg") => return (ViewerKind::Svg, "image/svg+xml".to_string(), true),
        Some("html" | "htm") => return (ViewerKind::Html, "text/html".to_string(), true),
        Some("md" | "markdown" | "mdx") => {
            return (ViewerKind::Markdown, "text/markdown".to_string(), true);
        }
        Some("ipynb") => {
            return (
                ViewerKind::Json,
                "application/x-ipynb+json".to_string(),
                true,
            );
        }
        Some("json" | "jsonl") => {
            return (ViewerKind::Json, "application/json".to_string(), true);
        }
        Some("csv") => return (ViewerKind::Csv, "text/csv".to_string(), true),
        Some("tsv") => {
            return (
                ViewerKind::Csv,
                "text/tab-separated-values".to_string(),
                true,
            );
        }
        _ => {}
    }
    let mime = content_type
        .map(normalized_mime)
        .filter(|m| !m.is_empty() && m != "application/octet-stream")
        .unwrap_or_else(|| normalized_mime(&record.media_type));
    match mime.as_str() {
        "image/svg+xml" => (ViewerKind::Svg, mime, true),
        "text/html" => (ViewerKind::Html, mime, true),
        "text/markdown" => (ViewerKind::Markdown, mime, true),
        "application/json" | "application/x-ipynb+json" => (ViewerKind::Json, mime, true),
        "text/csv" | "text/tab-separated-values" => (ViewerKind::Csv, mime, true),
        _ => (ViewerKind::Code, "text/plain".to_string(), true),
    }
}

pub(super) fn render_session_artifacts_detail_drawer(
    artifacts: &[SessionArtifactRecord],
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    close: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_open: impl Fn(&SessionArtifactRecord, &mut Window, &mut App) + 'static,
) -> Div {
    let on_open = Rc::new(on_open);
    let mut body = div()
        .p(px(space::S3U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    if artifacts.is_empty() {
        body = body.child(
            div()
                .text_size(px(type_scale::UI))
                .text_color(rgb(palette.text_secondary))
                .child(lang.text("아직 생성된 결과 파일이 없어요.", "No turn artifacts yet.")),
        );
    } else {
        for (idx, artifact) in artifacts.iter().enumerate() {
            let mut meta_parts: Vec<String> = Vec::new();
            let path = artifact.path.trim();
            if !path.is_empty() {
                meta_parts.push(path.to_string());
            }
            let size = format_artifact_size(artifact.size_bytes);
            if !size.is_empty() {
                meta_parts.push(size);
            }
            let media = artifact.media_type.trim();
            if !media.is_empty() {
                meta_parts.push(media.to_string());
            }
            let on_open = Rc::clone(&on_open);
            let artifact_for_click = artifact.clone();
            body = body.child(
                div()
                    .id(("session-artifact-row", idx))
                    .w_full()
                    .flex_shrink_0()
                    .min_w(px(nara_layout::ZERO_PX))
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .on_click(move |_, window, cx| {
                        on_open(&artifact_for_click, window, cx);
                    })
                    .flex()
                    .items_start()
                    .gap(px(space::S2U))
                    .child(icon_svg(
                        if artifact.is_executable {
                            IconName::Shield
                        } else {
                            IconName::File
                        },
                        component_size::ICON_MD,
                        Hsla::from(rgb(palette.fg2)),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::UI))
                                    .line_height(px(type_scale::LH_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.text_primary))
                                    .child(artifact.name.clone()),
                            )
                            .when(!meta_parts.is_empty(), |col| {
                                col.child(
                                    div()
                                        .truncate()
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .text_color(rgb(palette.text_tertiary))
                                        .child(meta_parts.join(" · ")),
                                )
                            }),
                    ),
            );
        }
    }
    div()
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .bg(rgb(palette.surface_card))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.border_subtle))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(format!(
                            "{} ({})",
                            lang.text("결과", "Results"),
                            artifacts.len()
                        )),
                )
                .child(
                    div()
                        .id("close-session-artifacts-detail")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.text_secondary))
                        .on_click(close)
                        .child(lang.text("닫기", "Close")),
                ),
        )
        .child(
            div()
                .id("session-artifacts-detail-list")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
}

pub(super) fn render_session_artifact_html_copy_bar(
    button_id: &'static str,
    viewer: &SessionArtifactViewer,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    action_tx: async_channel::Sender<crate::backend::BackendMsg>,
) -> Div {
    let tx_copy = action_tx;
    let can_copy = viewer.copyable_text().is_some();
    let status = viewer.viewer_state.status_message.as_deref();
    let error = viewer.viewer_state.error_message.as_deref();
    div()
        .flex_shrink_0()
        .w_full()
        .flex()
        .flex_col()
        .when(can_copy, |col| {
            col.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(space::S1_5U))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .id(button_id)
                            .flex_shrink_0()
                            .cursor_pointer()
                            .focusable()
                            .tab_stop(true)
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::SM))
                            .border(px(crate::theme::border::HAIRLINE))
                            .border_color(rgba(palette.line))
                            .hover(|s| s.bg(rgba(palette.hov)))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .on_click(move |_, _, _| {
                                let _ = tx_copy.try_send(
                                    crate::backend::BackendMsg::SessionArtifactViewerAction(
                                        SessionArtifactViewerAction::Copy,
                                    ),
                                );
                            })
                            .child(lang.text("복사", "Copy")),
                    ),
            )
        })
        .when_some(status, |col, msg| {
            col.child(
                div()
                    .px(px(space::S3U))
                    .py(px(space::S1U))
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(msg.to_string()),
            )
        })
        .when_some(error, |col, msg| {
            col.child(
                div()
                    .px(px(space::S3U))
                    .py(px(space::S1U))
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(msg.to_string()),
            )
        })
}

pub(super) fn render_session_artifact_viewer_drawer(
    viewer: &SessionArtifactViewer,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    action_tx: async_channel::Sender<crate::backend::BackendMsg>,
    on_back: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let title = viewer
        .active_artifact
        .as_ref()
        .map(|a| a.name.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| lang.text("결과 미리보기", "Result preview"));
    let body: AnyElement = if viewer.is_attributed_html_ready() && !viewer.html_show_raw {
        let preview = viewer.html_preview.as_ref();
        let raw_source = viewer.viewer_state.text_content.as_deref().unwrap_or("");
        let tx_prev = action_tx.clone();
        let tx_raw = action_tx.clone();
        let tx_expand = action_tx.clone();
        let tx_copy_bar = action_tx;
        let card = render_html_result_card(
            HtmlResultCardIds::SessionArtifact(0),
            title,
            raw_source,
            preview,
            viewer.html_show_raw,
            viewer.viewer_state.expanded,
            palette,
            HtmlResultCardActions {
                on_show_preview: Box::new(move |_, _| {
                    let _ =
                        tx_prev.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::SetHtmlRaw(false),
                        ));
                }),
                on_show_raw: Box::new(move |_, _| {
                    let _ =
                        tx_raw.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::SetHtmlRaw(true),
                        ));
                }),
                on_toggle_expand: Box::new(move |_, _| {
                    let _ = tx_expand.try_send(
                        crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::ToggleExpand,
                        ),
                    );
                }),
                button_focuses: None,
            },
        );
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(render_session_artifact_html_copy_bar(
                "session-artifact-html-copy",
                viewer,
                lang,
                palette,
                tx_copy_bar,
            ))
            .child(
                div()
                    .id("session-artifact-html-scroll")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .p(px(space::S3U))
                    .child(card),
            )
            .into_any_element()
    } else {
        let tx_tab = action_tx.clone();
        let tx_lb = action_tx.clone();
        let tx_exp = action_tx.clone();
        let tx_copy = action_tx.clone();
        let tx_pt = action_tx.clone();
        let tx_pc = action_tx.clone();
        let tx_find_step = action_tx.clone();
        let tx_retry = action_tx.clone();
        let tx_close = action_tx;
        render_file_viewer(
            &viewer.viewer_state,
            palette,
            lang,
            &viewer.scroll,
            Some(viewer.find_input.clone().into_any_element()),
            FileViewerCallbacks {
                on_select_tab: Arc::new(move |tab| {
                    let _ =
                        tx_tab.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::SelectTab(tab),
                        ));
                }),
                on_open_lightbox: Arc::new(move || {
                    let _ =
                        tx_lb.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::ToggleExpand,
                        ));
                }),
                on_toggle_expand: Arc::new(move || {
                    let _ =
                        tx_exp.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::ToggleExpand,
                        ));
                }),
                on_copy: Arc::new(move || {
                    let _ =
                        tx_copy.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::Copy,
                        ));
                }),
                on_page_table: Arc::new(move |page| {
                    let _ =
                        tx_pt.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::PageTable(page),
                        ));
                }),
                on_page_code: Arc::new(move |page| {
                    let _ =
                        tx_pc.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::PageCode(page),
                        ));
                }),
                on_find_step: Arc::new(move |epoch, delta| {
                    let _ = tx_find_step.try_send(
                        crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::StepFind { epoch, delta },
                        ),
                    );
                }),
                on_retry: Arc::new(move || {
                    let _ =
                        tx_retry.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::Retry,
                        ));
                }),
                on_close: Arc::new(move || {
                    let _ =
                        tx_close.try_send(crate::backend::BackendMsg::SessionArtifactViewerAction(
                            SessionArtifactViewerAction::Close,
                        ));
                }),
                ..Default::default()
            },
            None,
            |text, palette, scroll| {
                crate::diff_pane::render_markdown_preview(text, palette, scroll).into_any_element()
            },
        )
        .into_any_element()
    };
    div()
        .track_focus(&viewer.focus_handle)
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .bg(rgb(palette.surface_card))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.border_subtle))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .px(px(space::S3U))
                .py(px(space::S2U))
                .border_b_1()
                .border_color(rgba(palette.line))
                .child(
                    div()
                        .id("session-artifact-viewer-back")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.text_secondary))
                        .on_click(on_back)
                        .child(lang.text("← 결과", "← Results")),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .id("close-session-artifact-viewer")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.text_secondary))
                        .on_click(on_close)
                        .child(lang.text("닫기", "Close")),
                ),
        )
        .child(body)
}

pub(super) fn running_server_copied_notice(url: &str, lang: NaraDisplayLang) -> String {
    match lang {
        NaraDisplayLang::Ko => format!("서버 주소를 복사했어요: {url}"),
        NaraDisplayLang::En => format!("Copied server URL: {url}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OverviewPlacement {
    Hidden,
    Side,
    Overlay,
}

pub(super) fn overview_placement(
    open: bool,
    viewport_width: f32,
    viewport_height: f32,
) -> OverviewPlacement {
    if !open {
        OverviewPlacement::Hidden
    } else if viewport_width >= nara_layout::NARA_WIDE_MIN_WIDTH_PX
        && viewport_height >= nara_layout::NARA_COMPACT_MIN_HEIGHT_PX
    {
        OverviewPlacement::Side
    } else {
        OverviewPlacement::Overlay
    }
}

pub(super) fn holds_conversation(mode: CenterMode) -> bool {
    matches!(
        mode,
        CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
    )
}

pub(super) fn overview_override_matches_mode(
    override_mode: CenterMode,
    center_mode: CenterMode,
) -> bool {
    override_mode == center_mode
        || (holds_conversation(override_mode) && holds_conversation(center_mode))
}

pub(super) fn is_workflow_chat_mode(center_mode: CenterMode, project_tab: ProjectTab) -> bool {
    center_mode == CenterMode::Home
        || (center_mode == CenterMode::Project && project_tab == ProjectTab::Chat)
}

pub(super) fn should_open_overview(
    center_mode: CenterMode,
    project_tab: ProjectTab,
    target_switcher_menu: bool,
    right_drawer_open: bool,
    overview_override: Option<(CenterMode, bool)>,
    viewport_width: f32,
    viewport_height: f32,
) -> bool {
    if target_switcher_menu {
        return true;
    }
    if right_drawer_open {
        return false;
    }
    match overview_override {
        Some((mode, open)) if overview_override_matches_mode(mode, center_mode) => open,
        _ => {
            viewport_width >= nara_layout::NARA_WIDE_MIN_WIDTH_PX
                && viewport_height >= nara_layout::NARA_COMPACT_MIN_HEIGHT_PX
                && match center_mode {
                    CenterMode::Home | CenterMode::Bots => true,
                    CenterMode::Project => project_tab == ProjectTab::Chat,
                    _ => false,
                }
        }
    }
}

impl DeskApp {
    pub(super) fn active_right_panel(&self) -> ActiveRightPanel {
        let conversation = holds_conversation(self.center_mode);
        self.right_panel.resolve_active_panel(
            conversation,
            self.center_mode == CenterMode::Bots
                || (!conversation && self.right_panel.browser_in_bots),
        )
    }

    pub(super) fn is_workflow_drawer_visible(&self) -> bool {
        let is_chat = self.is_workflow_chat();
        let selected_matches = match &self.workflow_drawer {
            WorkflowDrawer::Open(pin, _) => {
                self.selected_workflow().is_some_and(|p| p.matches(pin))
            }
            _ => false,
        };
        self.workflow_drawer.is_open_for_chat(
            is_chat,
            self.active_session_id.as_deref(),
            selected_matches,
        )
    }

    fn right_drawer_hides_overview(&self) -> bool {
        matches!(
            self.active_right_panel(),
            ActiveRightPanel::DiffOrBrowser | ActiveRightPanel::ImagePreview
        ) || self.is_workflow_drawer_visible()
    }

    pub(super) fn overview_open(&self, viewport_width: f32, viewport_height: f32) -> bool {
        let narrow_left_drawer_open = self.narrow_start_rail_expanded
            && crate::ui_components::nara::NaraDesktopTier::from_viewport(
                viewport_width,
                viewport_height,
            ) == crate::ui_components::nara::NaraDesktopTier::Narrow;
        let effective_width = if self.active_right_panel() == ActiveRightPanel::LiveSurface
            && crate::media_preview::can_show_live_surface_with_side_thread(
                viewport_width,
                viewport_height,
            ) {
            viewport_width.max(nara_layout::NARA_WIDE_MIN_WIDTH_PX)
        } else {
            viewport_width
        };
        should_open_overview(
            self.center_mode,
            self.project_tab,
            self.show_target_switcher_menu,
            self.right_drawer_hides_overview() || narrow_left_drawer_open,
            self.overview_override,
            effective_width,
            viewport_height,
        )
    }

    fn overview_toggle_blocked_by_narrow_mirror(
        &self,
        viewport_width: f32,
        viewport_height: f32,
        cx: &App,
    ) -> bool {
        let can_pair = crate::media_preview::can_show_live_surface_with_side_thread(
            viewport_width,
            viewport_height,
        );
        let mirror_expanded = crate::ui_components::nara::NaraDesktopTier::from_viewport(
            viewport_width,
            viewport_height,
        ) == crate::ui_components::nara::NaraDesktopTier::Wide
            && self.live_surface_panel.read(cx).state.expanded;
        self.active_right_panel() == ActiveRightPanel::LiveSurface && (!can_pair || mirror_expanded)
    }

    pub(super) fn toggle_overview(
        &mut self,
        viewport_width: f32,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) {
        if self.overview_toggle_blocked_by_narrow_mirror(viewport_width, viewport_height, cx) {
            return;
        }
        let next = !self.overview_open(viewport_width, viewport_height);
        let live_surface_active = self.active_right_panel() == ActiveRightPanel::LiveSurface;
        if next && !live_surface_active {
            self.close_right_drawers(cx);
            self.narrow_start_rail_expanded = false;
            self.nara_fold.set_left_drawer_open(false);
        } else if next {
            self.narrow_start_rail_expanded = false;
            self.nara_fold.set_left_drawer_open(false);
        }
        self.clear_saved_fold_panels();
        self.nara_fold.on_manual_right_panel_toggle();
        self.show_target_switcher_menu = false;
        self.overview_override = Some((self.center_mode, next));
        if !next {
            self.overview_session_data.invalidate_agents_requests();
        } else if let Some(sid) = self.active_session_id.clone()
            && desk_protocol::is_session_agents_available(self.capabilities.as_ref())
            && !self.overview_session_data.agents_hard_stopped
            && (self.overview_session_data.agents.is_none()
                || self.overview_session_data.has_unapplied_agents_revision())
        {
            self.load_overview_session_agents(
                sid,
                self.overview_session_data.agents_scope,
                None,
                false,
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn close_right_drawers(&mut self, cx: &mut Context<Self>) {
        self.right_panel.close_image_preview();
        self.right_panel.close_live_surface();
        self.sync_live_surface_slot_collapsed(cx);
        if self.right_panel.diff_open {
            self.right_panel.close_bots_browser();
            self.diff_manual_override = Some(false);
        }
        self.workflow_drawer = WorkflowDrawer::Closed;
    }

    fn toggle_host_menu(&mut self, cx: &mut Context<Self>) {
        if self.show_target_switcher_menu {
            self.show_target_switcher_menu = false;
            cx.notify();
        } else {
            self.open_host_picker(cx);
        }
    }

    fn toggle_qa_device(&mut self, cx: &mut Context<Self>) {
        self.clear_saved_fold_panels();
        self.nara_fold.on_manual_right_panel_toggle();
        if self.bots_qa_open() {
            self.right_panel.close_bots_browser();
            self.diff_manual_override = Some(false);
        } else {
            self.narrow_start_rail_expanded = false;
            self.nara_fold.set_left_drawer_open(false);
            self.right_panel.open_qa_browser(true);
            self.sync_live_surface_slot_collapsed(cx);
            self.diff_manual_override = Some(true);
            self.diff_pane
                .update(cx, |pane, cx| pane.set_tab(InspectorTab::Browser, cx));
        }
        cx.notify();
    }

    fn bots_qa_open(&self) -> bool {
        self.right_panel.diff_open
            && self.right_panel.browser_in_bots
            && self.right_panel.image_preview.is_none()
    }

    pub(super) fn render_header_actions(
        &self,
        viewport_width: f32,
        sidebar_open: bool,
        confirm_count: usize,
        unread: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let overview_open = self.overview_open(viewport_width, self.last_viewport_height);
        let overview_toggle_blocked = self.overview_toggle_blocked_by_narrow_mirror(
            viewport_width,
            self.last_viewport_height,
            cx,
        );
        let work_panel_unavailable_hint = if !holds_conversation(self.center_mode) {
            Some(UiCopyKey::ShellWorkPanelUnavailable.text(lang))
        } else if !self.right_panel.diff_open && self.is_active_context_general() {
            Some(UiCopyKey::ShellWorkPanelGeneralUnavailable.text(lang))
        } else {
            None
        };
        let working_count = self.total_working_count();
        let show_sidebar_confirm = !sidebar_open && (confirm_count > 0 || unread);
        let work_panel_btn = if let Some(hint) = work_panel_unavailable_hint {
            div()
                .id("header-work-panel-btn")
                .size(px(component_size::CONTROL_MD))
                .rounded(px(radius::MD))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .opacity(crate::theme::opacity::DISABLED)
                .cursor_default()
                .tooltip(crate::ui_components::build_room_hint_tooltip(hint, palette))
                .child(icon_svg(
                    IconName::PanelRight,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.text_secondary)),
                ))
        } else {
            render_toolbar_icon_button(
                "header-work-panel-btn",
                IconName::PanelRight,
                UiCopyKey::ShellWorkPanel.text(lang),
                palette,
            )
            .when(self.right_panel.diff_open, |button| {
                button.bg(rgba(palette.sel))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_diff_pane(window, cx);
            }))
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(space::S1_5U))
            .when(show_sidebar_confirm, |row| {
                row.child(
                    render_toolbar_icon_button(
                        "header-confirm-btn",
                        IconName::Inbox,
                        UiCopyKey::ShellConfirm.text(lang),
                        palette,
                    )
                    .relative()
                    .when(unread, |button| {
                        button.child(crate::header_notification_dot(
                            "header-notification-dot",
                            palette.needs,
                        ))
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_session_submode(CenterMode::Confirm, window, cx);
                    })),
                )
            })
            .when(!sidebar_open && working_count > 0, |row| {
                let compact_header = viewport_width < nara_layout::NARA_COMPACT_MIN_HEIGHT_PX;
                let full_label = format!(
                    "{} {working_count}",
                    UiCopyKey::ShellWorkingCount.text(lang)
                );
                let visible_label = if compact_header {
                    working_count.to_string()
                } else {
                    full_label.clone()
                };
                row.child(
                    div()
                        .id("header-working-count")
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::PILL))
                        .bg(rgba(palette.sel))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .when(compact_header, |chip| {
                            chip.tooltip(crate::ui_components::build_room_hint_tooltip(
                                full_label, palette,
                            ))
                        })
                        .child(visible_label),
                )
            })
            .when(!sidebar_open, |row| {
                row.child(
                    render_toolbar_icon_button(
                        "header-usage-btn",
                        IconName::BarChart,
                        UiCopyKey::SidebarUsage.text(lang),
                        palette,
                    )
                    .when(self.usage_overlay.open, |button| {
                        button.bg(rgba(palette.sel))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_usage_overlay(cx);
                    })),
                )
            })
            .child(work_panel_btn)
            .child(
                div()
                    .id("header-toggle-overview-btn")
                    .flex_shrink_0()
                    .h(px(nara_layout::HEADER_THREAD_BUTTON_HEIGHT_PX))
                    .px(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .bg(if overview_open && !overview_toggle_blocked {
                        rgba(palette.sel)
                    } else {
                        crate::theme::transparent()
                    })
                    .when(overview_toggle_blocked, |button| {
                        button.opacity(crate::theme::opacity::DISABLED).tooltip(
                            crate::ui_components::build_room_hint_tooltip(
                                UiCopyKey::ShellThreadBlockedByMirror.text(lang),
                                palette,
                            ),
                        )
                    })
                    .when(!overview_toggle_blocked, |button| {
                        button
                            .tab_index(0)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(palette.hov)).text_color(rgb(palette.fg)))
                            .focus(|s| s.bg(rgba(palette.sel)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let vh = f32::from(window.viewport_size().height);
                                this.toggle_overview(viewport_width, vh, cx);
                            }))
                    })
                    .child(icon_svg(
                        IconName::Sessions,
                        component_size::ICON_SM,
                        Hsla::from(rgb(if overview_open && !overview_toggle_blocked {
                            palette.fg
                        } else {
                            palette.fg3
                        })),
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if overview_open && !overview_toggle_blocked {
                                palette.fg
                            } else {
                                palette.fg2
                            }))
                            .whitespace_nowrap()
                            .child(UiCopyKey::ShellThreadPanel.text(lang)),
                    ),
            )
    }

    fn render_host_row(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let anchor = self.host_row_anchor.clone();
        let app = cx.entity().clone();
        div()
            .w_full()
            .flex_shrink_0()
            .on_children_prepainted(move |bounds, window, cx| {
                let next = bounds.first().copied();
                let prev = anchor.replace(next);
                if prev.is_none() && next.is_some() {
                    let app = app.clone();
                    window.defer(cx, move |_, cx| {
                        app.update(cx, |this, cx| {
                            if this.show_target_switcher_menu {
                                cx.notify();
                            }
                        });
                    });
                }
            })
            .child(
                host_row_for_lang(
                    self.is_cloud_target_selected(),
                    self.show_target_switcher_menu,
                    self.host_place(),
                    self.display_lang,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_host_menu(cx))),
            )
    }

    pub(super) fn host_place(&self) -> String {
        let computer = self
            .active_host_profile()
            .map(|profile| profile.label.as_str())
            .or_else(|| self.active_host_destination());
        host_place_label(self.is_cloud_target_selected(), computer)
    }

    pub(super) fn refresh_overview_session_data(&mut self, sid: &str, cx: &mut Context<Self>) {
        let request_seq = self
            .overview_session_data
            .reset_for_session(Some(sid.to_string()));
        self.schedule_draft_when_input
            .update(cx, |input, cx| input.clear(cx));
        self.schedule_draft_prompt_input
            .update(cx, |input, cx| input.clear(cx));
        self.spawn_overview_session_fetch(sid, request_seq, cx);
    }

    pub(super) fn refresh_overview_session_data_in_place(
        &mut self,
        sid: &str,
        cx: &mut Context<Self>,
    ) {
        let request_seq = self.overview_session_data.begin_refresh_for_session(sid);
        self.spawn_overview_session_fetch(sid, request_seq, cx);
    }

    fn spawn_overview_session_fetch(
        &mut self,
        sid: &str,
        request_seq: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.backend.current_desk_client() else {
            self.thread_pane.update(cx, |pane, cx| {
                pane.wipe_session_html();
                cx.notify();
            });
            return;
        };
        let conn_gen = self.backend.connection_generation();
        let conn_scope = self.backend.draft_connection_scope(conn_gen);
        let html_epoch = self.thread_pane.read(cx).session_html.epoch();
        let schedules_supported =
            desk_protocol::is_session_schedules_available(self.capabilities.as_ref());
        if desk_protocol::is_session_agents_available(self.capabilities.as_ref())
            && !self.overview_session_data.agents_hard_stopped
        {
            self.load_overview_session_agents(
                sid.to_string(),
                self.overview_session_data.agents_scope,
                None,
                false,
                cx,
            );
        }
        let session_id = sid.to_string();
        let req_sid = session_id.clone();
        let read = self.backend.runtime.spawn(async move {
            let schedules_fut = async {
                if schedules_supported {
                    Some(
                        client
                            .list_session_schedules(&req_sid)
                            .await
                            .map_err(|err| {
                                err.refusal_message().unwrap_or_else(|| err.to_string())
                            }),
                    )
                } else {
                    None
                }
            };
            let (flow, artifacts, github, schedules) = tokio::join!(
                client.get_session_flow(&req_sid),
                client.list_session_artifacts(&req_sid),
                client.get_session_github(&req_sid),
                schedules_fut,
            );
            let artifacts_status_res = artifacts.as_ref().map(|_| ()).map_err(|err| match err {
                desk_protocol::DeskError::HttpStatus { status, .. } => Some(*status),
                _ => None,
            });
            let artifacts_for_html = match (&artifacts, artifacts_status_res) {
                (Ok(list), _) => Ok(list.clone()),
                (Err(_), Err(status)) => Err(status),
                (Err(_), Ok(())) => Err(None),
            };
            (
                flow.ok(),
                artifacts.ok(),
                github.ok(),
                schedules,
                artifacts_for_html,
            )
        });
        cx.spawn(async move |this, cx| {
            let Ok((flow, artifacts, github, schedules, artifacts_for_html)) = read.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let mut changed = app.overview_session_data.accept_fetched(
                    &session_id,
                    request_seq,
                    flow,
                    artifacts,
                    github,
                );
                if app
                    .overview_session_data
                    .accept_schedules(&session_id, request_seq, schedules)
                {
                    changed = true;
                }
                if app.backend.connection_generation() == conn_gen
                    && app.active_session_id.as_deref() == Some(session_id.as_str())
                    && app.overview_session_data.session_id.as_deref() == Some(session_id.as_str())
                    && app.overview_session_data.request_seq == request_seq
                    && let Some(scope) = conn_scope.as_deref()
                    && app.backend.draft_connection_scope(conn_gen).as_deref() == Some(scope)
                {
                    app.thread_pane.update(cx, |pane, cx| {
                        pane.apply_session_html_artifacts(
                            scope,
                            &session_id,
                            html_epoch,
                            request_seq,
                            artifacts_for_html,
                        );
                        cx.notify();
                    });
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn load_overview_session_agents(
        &mut self,
        sid: String,
        scope: desk_protocol::SessionAgentsScope,
        cursor: Option<String>,
        append: bool,
        cx: &mut Context<Self>,
    ) {
        if !desk_protocol::is_session_agents_available(self.capabilities.as_ref())
            || self.overview_session_data.agents_hard_stopped
        {
            return;
        }
        let scope_changed = self.overview_session_data.agents_scope != scope;
        if scope_changed {
            self.overview_session_data.agents_scope = scope;
            self.overview_session_data.agents = None;
            self.overview_session_data.agents_loaded = false;
            self.overview_session_data.agents_notice = None;
            self.overview_session_data.selected_agent_preview = None;
            self.overview_session_data.invalidate_agents_requests();
        }
        let Some(client) = self.backend.current_desk_client() else {
            if scope_changed {
                cx.notify();
            }
            return;
        };
        let conn_gen = self.backend.connection_generation();
        let expected_revision = if append {
            self.overview_session_data
                .agents
                .as_ref()
                .map(|resp| resp.revision.clone())
        } else {
            None
        };
        let start_ws_gen = self.overview_session_data.agents_ws_gen;
        if append {
            self.overview_session_data.agents_loading_more = true;
        } else {
            self.overview_session_data.agents_loading = true;
            self.overview_session_data.agents_loading_more = false;
        }
        self.overview_session_data.agents_error = None;
        self.overview_session_data.agents_page_seq =
            self.overview_session_data.agents_page_seq.wrapping_add(1);
        let page_seq = self.overview_session_data.agents_page_seq;
        let req_sid = sid.clone();
        let req_cursor = cursor.clone();
        cx.notify();

        let read = self.backend.runtime.spawn(async move {
            client
                .list_session_agents(&req_sid, scope, Some(50), req_cursor.as_deref())
                .await
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = read.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if app.backend.connection_generation() != conn_gen
                    || app.active_session_id.as_deref() != Some(sid.as_str())
                    || app.overview_session_data.session_id.as_deref() != Some(sid.as_str())
                {
                    return;
                }
                if let Err(ref err) = result
                    && (err.is_capability_unavailable() || err.is_unauthorized())
                {
                    let auth_msg = app
                        .display_lang
                        .text(
                            "인증이 만료되어 에이전트 목록을 조회할 수 없어요.",
                            "Authentication expired; cannot load agents.",
                        )
                        .to_string();
                    app.overview_session_data
                        .apply_agents_hard_stop(err.is_capability_unavailable(), auth_msg);
                    cx.notify();
                    return;
                }
                if !desk_protocol::is_session_agents_available(app.capabilities.as_ref())
                    || app.overview_session_data.agents_hard_stopped
                    || app.overview_session_data.agents_page_seq != page_seq
                {
                    return;
                }
                match result {
                    Ok(resp) => {
                        let received_rev = resp.revision.clone();
                        let outcome = app.overview_session_data.accept_agents_page(
                            &sid,
                            page_seq,
                            append,
                            expected_revision.as_deref(),
                            resp,
                        );
                        match outcome {
                            AgentsPageAcceptOutcome::RevisionChanged => {
                                if app.overview_session_data.agents_expanded
                                    && desk_protocol::is_session_agents_available(
                                        app.capabilities.as_ref(),
                                    )
                                {
                                    app.overview_session_data.agents_notice = Some(
                                        app.display_lang
                                            .text(
                                                "목록이 바뀌어 처음부터 다시 불러왔어요.",
                                                "The list changed and was reloaded from the start.",
                                            )
                                            .to_string(),
                                    );
                                    app.load_overview_session_agents(sid, scope, None, false, cx);
                                    return;
                                }
                            }
                            AgentsPageAcceptOutcome::Accepted => {
                                if !append
                                    && app
                                        .overview_session_data
                                        .should_resync_agents_after_fetch(
                                            start_ws_gen,
                                            &received_rev,
                                        )
                                    && desk_protocol::is_session_agents_available(
                                        app.capabilities.as_ref(),
                                    )
                                {
                                    app.load_overview_session_agents(sid, scope, None, false, cx);
                                    return;
                                }
                            }
                            AgentsPageAcceptOutcome::Ignored => return,
                        }
                    }
                    Err(err) if err.is_agents_cursor_stale() && cursor.is_some() => {
                        if app.overview_session_data.agents_expanded
                            && desk_protocol::is_session_agents_available(app.capabilities.as_ref())
                        {
                            app.overview_session_data.agents_notice = Some(
                                app.display_lang
                                    .text(
                                        "목록이 바뀌어 처음부터 다시 불러왔어요.",
                                        "The list changed and was reloaded from the start.",
                                    )
                                    .to_string(),
                            );
                            app.load_overview_session_agents(sid, scope, None, false, cx);
                            return;
                        }
                        app.overview_session_data.agents_loading = false;
                        app.overview_session_data.agents_loading_more = false;
                    }
                    Err(err) if err.is_invalid_agents_cursor() && cursor.is_some() => {
                        app.overview_session_data.agents_loading = false;
                        app.overview_session_data.agents_loading_more = false;
                        app.overview_session_data.agents_error = Some(
                            app.display_lang
                                .text(
                                    "페이지 위치가 유효하지 않아 처음부터 다시 확인해 주세요.",
                                    "This page cursor is no longer valid. Reload to view the latest list.",
                                )
                                .to_string(),
                        );
                    }
                    Err(err) => {
                        app.overview_session_data.agents_loading = false;
                        app.overview_session_data.agents_loading_more = false;
                        app.overview_session_data.agents_error =
                            Some(err.refusal_message().unwrap_or_else(|| err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn navigate_session_agent_item(
        &mut self,
        item: &desk_protocol::SessionAgentItem,
        cx: &mut Context<Self>,
    ) {
        self.overview_session_data.selected_agent_preview = Some(item.clone());
        let Some(target) = item.target.as_ref().filter(|t| t.is_navigable()) else {
            cx.notify();
            return;
        };
        match target.target_type.as_str() {
            "session" => {
                if let Some(sid) = target
                    .session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.select_session(sid.to_string(), cx);
                }
            }
            "task" => {
                if let Some(task_id) = target
                    .task_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    && let Some(parent_sid) = target
                        .session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    if self.active_session_id.as_deref() != Some(parent_sid) {
                        self.select_session(parent_sid.to_string(), cx);
                    }
                    self.overview_session_data.selected_agent_preview = Some(item.clone());
                    let is_pm_parent = self
                        .pm_work_tasks_state
                        .resolve_pm_parent_for_session(parent_sid)
                        .is_some()
                        || self
                            .sessions_meta
                            .get(parent_sid)
                            .is_some_and(|m| m.role.eq_ignore_ascii_case("pm"));
                    if desk_protocol::is_pm_work_tasks_available(self.capabilities.as_ref())
                        && is_pm_parent
                    {
                        let conn = self.backend.connection_generation();
                        if self.pm_work_tasks_state.connection_gen != conn {
                            self.pm_work_tasks_state.on_connection_change(conn);
                        }
                        if self.pm_work_tasks_state.parent_session_id.as_deref() != Some(parent_sid)
                        {
                            let project_id = self
                                .pm_work_tasks_state
                                .session_projects
                                .get(parent_sid)
                                .cloned()
                                .or_else(|| self.active_project_id.clone());
                            let (req_conn, req_parent, req_seq) = self
                                .pm_work_tasks_state
                                .begin_list_load(parent_sid.to_string(), project_id);
                            self.backend.load_pm_work_tasks(
                                req_conn,
                                req_parent,
                                req_seq,
                                self.display_lang,
                            );
                        }
                        if let Some((dc, dp, dtid, dseq)) = self
                            .pm_work_tasks_state
                            .begin_detail_load(task_id.to_string())
                        {
                            self.backend.load_pm_work_task_detail(
                                dc,
                                dp,
                                dtid,
                                dseq,
                                self.display_lang,
                            );
                        }
                        self.pm_work_tasks_state.sheet_open = true;
                    }
                    cx.notify();
                }
            }
            "teammate" => {
                if let Some(sid) = target
                    .session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    && let Some(thread_id) = target
                        .thread_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    let same_session = self.active_session_id.as_deref() == Some(sid);
                    if !same_session {
                        self.select_session(sid.to_string(), cx);
                    }
                    let target_item_id = target
                        .item_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let target_turn_id = target
                        .turn_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    self.thread_pane.update(cx, |pane, cx| {
                        let _ = pane.request_jump_to_item(
                            sid.to_string(),
                            thread_id.to_string(),
                            target_item_id.unwrap_or_default().to_string(),
                        );
                        cx.notify();
                    });
                    if same_session {
                        self.overview_session_data.selected_agent_preview = Some(item.clone());
                        let has_live_child = self.thread_pane.read(cx).has_subagent_target(
                            target_item_id,
                            target_turn_id,
                            thread_id,
                        );
                        if has_live_child {
                            self.thread_pane.update(cx, |pane, cx| {
                                pane.open_subagent_target(
                                    target_item_id,
                                    target_turn_id,
                                    thread_id,
                                );
                                pane.subtasks_sheet_open = true;
                                cx.notify();
                            });
                        }
                    }
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn open_results_artifacts_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_saved_fold_panels();
        self.nara_fold.on_manual_right_panel_toggle();
        self.narrow_start_rail_expanded = false;
        self.nara_fold.set_left_drawer_open(false);
        self.right_panel.close_image_preview();
        self.session_artifact_viewer.close();
        self.session_artifact_viewer
            .release_retired_viewer_images(cx);
        if self.is_active_context_general() {
            self.right_panel.close_live_surface();
            self.sync_live_surface_slot_collapsed(cx);
            self.right_panel.set_diff_open(false);
            self.diff_manual_override = Some(false);
            if let Some(sid) = self.active_session_id.clone() {
                self.workflow_drawer = WorkflowDrawer::SessionArtifacts(sid);
            }
            cx.notify();
            return;
        }
        self.workflow_drawer = WorkflowDrawer::Closed;
        self.set_diff_drawer_open(true, cx);
        self.diff_manual_override = Some(true);
        self.hydrate_diff_if_needed(cx);
        self.diff_pane
            .update(cx, |pane, cx| pane.set_tab(InspectorTab::Files, cx));
        self.diff_pane.read(cx).focus_handle.focus(window);
        cx.notify();
    }

    fn spawn_session_artifact_fetch(
        &mut self,
        artifact: SessionArtifactRecord,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(client) = self.backend.current_desk_client() else {
            self.session_artifact_viewer.wipe_on_revocation();
            self.session_artifact_viewer
                .release_retired_viewer_images(cx);
            return false;
        };
        let conn_gen = self.backend.connection_generation();
        let Some(conn_scope) = self.backend.draft_connection_scope(conn_gen) else {
            self.session_artifact_viewer.wipe_on_revocation();
            self.session_artifact_viewer
                .release_retired_viewer_images(cx);
            return false;
        };
        let Some(session_id) = self.active_session_id.clone() else {
            self.session_artifact_viewer.close();
            self.session_artifact_viewer
                .release_retired_viewer_images(cx);
            return false;
        };
        let req_gen_opt = self.session_artifact_viewer.begin_open(
            artifact.clone(),
            conn_gen,
            conn_scope.to_string(),
            session_id.clone(),
        );
        self.session_artifact_viewer
            .release_retired_viewer_images(cx);
        let Some(req_gen) = req_gen_opt else {
            return false;
        };
        let is_html_turn = is_attributed_html_turn_artifact(&artifact, &session_id, None);
        if !is_html_turn && is_html_artifact_meta(&artifact) {
            self.session_artifact_viewer
                .set_failed(UNSUPPORTED_HTML_ARTIFACT_MSG.to_string());
            self.session_artifact_viewer
                .release_retired_viewer_images(cx);
            return true;
        }
        let aid = artifact.id.clone();
        let expected_item_id = artifact.item_id.clone().unwrap_or_default();
        let read = self.backend.runtime.spawn(async move {
            if is_html_turn {
                let res = client
                    .get_artifact_html_preview(&aid, &session_id, &expected_item_id)
                    .await
                    .map_err(|err| match err {
                        desk_protocol::DeskError::HttpStatus { status, .. } => Some(status),
                        desk_protocol::DeskError::SessionRevoked => Some(401),
                        _ => None,
                    });
                return SessionArtifactFetchResult::HtmlPreview {
                    expected_item_id,
                    result: res,
                };
            }
            let meta = match client.get_artifact_meta(&aid).await {
                Ok(meta) => meta,
                Err(err) => return SessionArtifactFetchResult::Error(err),
            };
            if is_html_artifact_meta(&meta) {
                return SessionArtifactFetchResult::UnsupportedHtml;
            }
            let cap = artifact_fetch_cap_bytes(&meta);
            if cap == 0 {
                return SessionArtifactFetchResult::MetaOnly(meta);
            }
            let declared = u64::try_from(meta.size_bytes.max(0)).unwrap_or(0);
            if declared > cap {
                return SessionArtifactFetchResult::Error(FileViewerClientError::TooLarge {
                    max_bytes: cap,
                });
            }
            match client.get_artifact_bytes(&aid, cap).await {
                Ok((content_type, bytes)) => SessionArtifactFetchResult::File {
                    meta,
                    content_type,
                    bytes,
                },
                Err(err) => SessionArtifactFetchResult::Error(err),
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = read.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let cur_conn_gen = app.backend.connection_generation();
                let cur_scope = app.backend.draft_connection_scope(cur_conn_gen);
                let cur_sid = app.active_session_id.clone();
                if app.session_artifact_viewer.apply_loaded(
                    cur_conn_gen,
                    cur_scope.as_deref(),
                    cur_sid.as_deref(),
                    req_gen,
                    result,
                ) {
                    app.session_artifact_viewer
                        .release_retired_viewer_images(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        true
    }

    pub(super) fn open_session_artifact(
        &mut self,
        artifact: SessionArtifactRecord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.spawn_session_artifact_fetch(artifact, cx) {
            self.session_artifact_viewer.focus_handle.focus(window);
        }
        cx.notify();
    }

    pub(super) fn handle_session_artifact_viewer_action(
        &mut self,
        action: SessionArtifactViewerAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            SessionArtifactViewerAction::SelectTab(tab) => {
                self.session_artifact_viewer.viewer_state.active_tab = tab;
                if self.session_artifact_viewer.html_preview.is_some() {
                    self.session_artifact_viewer.html_show_raw = tab == FileViewerTab::Source;
                }
                self.session_artifact_viewer.viewer_state.code_page = 0;
                self.session_artifact_viewer.viewer_state.table_page = 0;
                if let Some(row) = self
                    .session_artifact_viewer
                    .viewer_state
                    .sync_page_for_active_find_match()
                {
                    self.session_artifact_viewer.scroll.scroll_to_item(row);
                }
                cx.notify();
            }
            SessionArtifactViewerAction::SetHtmlRaw(raw) => {
                self.session_artifact_viewer.html_show_raw = raw;
                self.session_artifact_viewer.viewer_state.active_tab = if raw {
                    FileViewerTab::Source
                } else {
                    FileViewerTab::Preview
                };
                if raw
                    && let Some(row) = self
                        .session_artifact_viewer
                        .viewer_state
                        .sync_page_for_active_find_match()
                {
                    self.session_artifact_viewer.scroll.scroll_to_item(row);
                }
                cx.notify();
            }
            SessionArtifactViewerAction::ToggleExpand => {
                let viewer = &mut self.session_artifact_viewer;
                if viewer.viewer_state.expanded {
                    viewer.viewer_state.expanded = false;
                } else if viewer.viewer_state.load_state == FileViewerLoadState::Ready
                    && viewer.viewer_state.meta.as_ref().is_some_and(|m| {
                        !crate::ui_components::file_viewer::is_executable_file(m)
                            && matches!(
                                m.viewer_kind,
                                ViewerKind::Html
                                    | ViewerKind::Svg
                                    | ViewerKind::Markdown
                                    | ViewerKind::Csv
                                    | ViewerKind::Json
                                    | ViewerKind::Image
                            )
                    })
                {
                    viewer.viewer_state.expanded = true;
                }
                cx.notify();
            }
            SessionArtifactViewerAction::Copy => {
                if let Some(text) = self.session_artifact_viewer.copyable_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.session_artifact_viewer.viewer_state.status_message = Some(
                        self.display_lang
                            .text("클립보드에 복사했어요", "Copied to clipboard")
                            .to_string(),
                    );
                    self.session_artifact_viewer.viewer_state.error_message = None;
                } else {
                    self.session_artifact_viewer.viewer_state.status_message = None;
                    self.session_artifact_viewer.viewer_state.error_message = Some(
                        self.display_lang
                            .text(
                                "복사할 텍스트 원문이 없어요",
                                "No text source available to copy",
                            )
                            .to_string(),
                    );
                }
                cx.notify();
            }
            SessionArtifactViewerAction::PageTable(page) => {
                self.session_artifact_viewer.viewer_state.table_page = page;
                cx.notify();
            }
            SessionArtifactViewerAction::PageCode(page) => {
                self.session_artifact_viewer.viewer_state.code_page = page;
                cx.notify();
            }
            SessionArtifactViewerAction::SetFindQuery { epoch, query } => {
                let (applied, scroll_row) = self
                    .session_artifact_viewer
                    .viewer_state
                    .apply_find_query(epoch, query);
                if applied {
                    if let Some(row) = scroll_row {
                        self.session_artifact_viewer.scroll.scroll_to_item(row);
                    }
                    cx.notify();
                }
            }
            SessionArtifactViewerAction::StepFind { epoch, delta } => {
                if let Some(row) = self
                    .session_artifact_viewer
                    .viewer_state
                    .step_find_match(epoch, delta)
                {
                    self.session_artifact_viewer.scroll.scroll_to_item(row);
                    cx.notify();
                }
            }
            SessionArtifactViewerAction::Retry => {
                if let Some(artifact) = self.session_artifact_viewer.active_artifact.clone() {
                    let _ = self.spawn_session_artifact_fetch(artifact, cx);
                    cx.notify();
                }
            }
            SessionArtifactViewerAction::Close => {
                self.session_artifact_viewer.close();
                self.session_artifact_viewer
                    .release_retired_viewer_images(cx);
                self.workflow_drawer = WorkflowDrawer::Closed;
                cx.notify();
            }
        }
    }

    fn open_github_workbench_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_saved_fold_panels();
        self.nara_fold.on_manual_right_panel_toggle();
        self.narrow_start_rail_expanded = false;
        self.nara_fold.set_left_drawer_open(false);
        self.workflow_drawer = WorkflowDrawer::Closed;
        self.right_panel.close_image_preview();
        self.set_diff_drawer_open(true, cx);
        self.diff_manual_override = Some(true);
        self.hydrate_diff_if_needed(cx);
        self.diff_pane.update(cx, |pane, cx| {
            pane.set_tab(InspectorTab::Workbench, cx);
            pane.workbench_git.update(cx, |wb, cx| {
                wb.set_tab(WorkbenchSectionTab::GitAndGithub, cx)
            });
        });
        self.diff_pane.read(cx).focus_handle.focus(window);
        cx.notify();
    }

    fn open_running_server_url(&mut self, srv: &RunningServerItem, cx: &mut Context<Self>) {
        if let Some(url) = running_server_open_url(srv) {
            cx.open_url(&url);
        }
    }

    fn copy_running_server_url(&mut self, srv: &RunningServerItem, cx: &mut Context<Self>) {
        if let Some(url) = running_server_open_url(srv) {
            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
            self.action_notice =
                Some((running_server_copied_notice(&url, self.display_lang), false));
            cx.notify();
        }
    }

    pub(super) fn render_overview(
        &self,
        confirm_count: usize,
        viewport_height: f32,
        pip: Option<AnyElement>,
        pip_collapsed: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let badge = |count: usize, tone| (count > 0).then(|| (count.min(99).to_string(), tone));
        let running_servers_section = if !self.surface_state.connection.connected {
            None
        } else if let Some(raw_servers) = self.surface_state.running_servers.as_ref() {
            let mut servers = raw_servers.clone();
            crate::ui_components::nara::sort_running_servers(
                &mut servers,
                self.active_project().map(|p| p.id.as_str()),
            );
            let app_toggle = cx.entity().clone();
            let app_open = cx.entity().clone();
            let app_copy = cx.entity().clone();
            let actions = RunningServerActions {
                on_toggle: Some(Arc::new(move |_, cx| {
                    app_toggle.update(cx, |this, cx| {
                        this.running_servers_expanded = !this.running_servers_expanded;
                        cx.notify();
                    });
                })),
                on_open: Some(Arc::new(move |srv, _, cx| {
                    app_open.update(cx, |this, cx| this.open_running_server_url(srv, cx));
                })),
                on_copy: Some(Arc::new(move |srv, _, cx| {
                    app_copy.update(cx, |this, cx| this.copy_running_server_url(srv, cx));
                })),
            };
            Some(div().id("overview-running-servers").w_full().child(
                nara_running_servers_section_interactive(
                    &servers,
                    self.running_servers_expanded,
                    actions,
                    lang,
                    palette,
                ),
            ))
        } else {
            None
        };
        let active_sid =
            overview_conversation_session_id(self.center_mode, self.active_session_id.as_deref());
        let active_session_entry = active_sid.and_then(|sid| {
            self.task_pane
                .read(cx)
                .sessions
                .iter()
                .find(|s| s.id == sid)
                .map(|s| {
                    (
                        s.id.clone(),
                        s.title.clone(),
                        crate::task_pane::session_status_label(&s.status),
                        crate::task_pane::session_status_tone(&s.status),
                    )
                })
        });
        let thread_title = active_session_entry
            .as_ref()
            .map(|(_, t, _, _)| t.clone())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| UiCopyKey::SidebarNewChat.text(lang).to_string());
        let thread_status = active_session_entry
            .as_ref()
            .filter(|_| holds_conversation(self.center_mode))
            .map(|(_, _, status, _)| *status)
            .unwrap_or_else(|| UiCopyKey::ShellStatusBeforeStart.text(lang));
        let thread_status_dot = active_session_entry
            .as_ref()
            .filter(|_| holds_conversation(self.center_mode))
            .map(|(_, _, _, tone)| palette.tone_hex(*tone))
            .unwrap_or(palette.fg3);
        let mut content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .id("overview-thread-top")
                    .w_full()
                    .px(px(space::S2U))
                    .pb(px(space::S1U))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::BODY))
                            .line_height(px(type_scale::LH_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(thread_title),
                    )
                    .child(
                        div()
                            .id("overview-session-status")
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .size(px(space::S1_5U))
                                    .rounded_full()
                                    .bg(rgb(thread_status_dot)),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg3))
                                    .whitespace_nowrap()
                                    .child(thread_status),
                            ),
                    ),
            )
            .child(self.render_host_row(palette, cx))
            .child(
                div()
                    .w_full()
                    .h(px(nara_layout::ONE_PX))
                    .bg(rgba(palette.line)),
            )
            .when_some(running_servers_section, |col, section| {
                col.child(section).child(
                    div()
                        .w_full()
                        .h(px(nara_layout::ONE_PX))
                        .bg(rgba(palette.line)),
                )
            })
            .when_some(
                self.render_pm_work_tasks_rail_section(palette, cx),
                |col, section| {
                    col.child(section).child(
                        div()
                            .w_full()
                            .h(px(nara_layout::ONE_PX))
                            .bg(rgba(palette.line)),
                    )
                },
            );
        let mut has_summary_rows = false;
        let in_conversation = holds_conversation(self.center_mode);
        let data_matches_session =
            active_sid.is_some() && self.overview_session_data.session_id.as_deref() == active_sid;
        if in_conversation
            && desk_protocol::is_session_schedules_available(self.capabilities.as_ref())
            && let Some(sid_for_sched) = active_sid
        {
            has_summary_rows = true;
            let sched_data = data_matches_session
                .then_some(self.overview_session_data.schedules.as_ref())
                .flatten();
            let sched_load_error = data_matches_session
                .then_some(self.overview_session_data.schedule_load_error.as_deref())
                .flatten();
            let active_count = sched_data
                .map(|l| l.schedules.iter().filter(|s| s.is_active()).count())
                .unwrap_or(0);
            let draft_count = sched_data.map(|l| l.drafts.len()).unwrap_or(0);
            let (sched_badge, sched_tone) = if sched_load_error.is_some() {
                (
                    lang.text("불러오기 실패", "Load failed").to_string(),
                    StatusTone::Failed,
                )
            } else {
                match (active_count, draft_count) {
                    (a, d) if a > 0 && d > 0 => (
                        match lang {
                            NaraDisplayLang::Ko => format!("{a}개 활성 · 초안 {d}"),
                            NaraDisplayLang::En => format!("{a} active · {d} draft"),
                        },
                        StatusTone::Needs,
                    ),
                    (a, 0) if a > 0 => (
                        match lang {
                            NaraDisplayLang::Ko => format!("{a}개 활성"),
                            NaraDisplayLang::En => format!("{a} active"),
                        },
                        StatusTone::Done,
                    ),
                    (0, d) if d > 0 => (
                        match lang {
                            NaraDisplayLang::Ko => format!("초안 {d}"),
                            NaraDisplayLang::En => format!("{d} draft"),
                        },
                        StatusTone::Needs,
                    ),
                    _ => (lang.text("없음", "None").to_string(), StatusTone::Idle),
                }
            };
            content = content.child(
                render_primary_sidebar_row(
                    "overview-schedules-btn",
                    IconName::Calendar,
                    lang.text("스레드 자동화", "Thread automations"),
                    self.overview_session_data.schedules_expanded,
                    Some((sched_badge, sched_tone)),
                    palette,
                )
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.overview_session_data.schedules_expanded =
                        !this.overview_session_data.schedules_expanded;
                    this.overview_session_data.schedule_error = None;
                    cx.notify();
                })),
            );
            if self.overview_session_data.schedules_expanded {
                let mut sched_box = div()
                    .id("overview-schedules-detail")
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U));
                if let Some(err) = self.overview_session_data.schedule_error.as_deref() {
                    sched_box = sched_box.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.failed))
                            .child(err.to_string()),
                    );
                }
                if let Some(load_err) = sched_load_error {
                    let sid_retry = sid_for_sched.to_string();
                    sched_box = sched_box
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.failed))
                                .child(match lang {
                                    NaraDisplayLang::Ko => {
                                        format!("예약 목록을 불러오지 못했어요: {load_err}")
                                    }
                                    NaraDisplayLang::En => {
                                        format!("Could not load schedules: {load_err}")
                                    }
                                }),
                        )
                        .child(
                            div()
                                .id("overview-schedules-retry")
                                .tab_index(0)
                                .cursor_pointer()
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.running))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.refresh_overview_session_data_in_place(&sid_retry, cx);
                                    cx.notify();
                                }))
                                .child(lang.text("다시 시도", "Retry")),
                        );
                } else if let Some(list) = sched_data {
                    if !list.automations_enabled {
                        sched_box = sched_box.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.needs))
                                .child(lang.text(
                                    "전체 자동화가 일시정지되어 있어요.",
                                    "Automations are globally paused.",
                                )),
                        );
                    }
                    if list.access.can_manage {
                        if self.overview_session_data.schedule_draft_form_open {
                            let when_placeholder = lang.text(
                                "반복 시각 (예: 매일 오전 9시)",
                                "Schedule (e.g. Every day at 9am)",
                            );
                            let prompt_placeholder = lang
                                .text("실행할 지시문을 입력하세요", "Enter instructions to run");
                            self.schedule_draft_when_input.update(cx, |input, _| {
                                input.set_appearance(palette, when_placeholder);
                            });
                            self.schedule_draft_prompt_input.update(cx, |input, _| {
                                input.set_appearance(palette, prompt_placeholder);
                            });
                            let when_text = self
                                .schedule_draft_when_input
                                .read(cx)
                                .text()
                                .trim()
                                .to_string();
                            let prompt_text = self
                                .schedule_draft_prompt_input
                                .read(cx)
                                .text()
                                .trim()
                                .to_string();
                            let draft_submitting =
                                self.overview_session_data.is_schedule_draft_submitting();
                            let can_submit_draft = !when_text.is_empty()
                                && !prompt_text.is_empty()
                                && !draft_submitting;
                            let sid_create = sid_for_sched.to_string();
                            let submit_btn = div()
                                .id("overview-schedule-draft-create-submit")
                                .tab_index(0)
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if can_submit_draft {
                                    palette.running
                                } else {
                                    palette.fg4
                                }))
                                .when(can_submit_draft, |btn| {
                                    btn.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if this
                                                .overview_session_data
                                                .is_schedule_draft_submitting()
                                            {
                                                return;
                                            }
                                            let schedule_text = this
                                                .schedule_draft_when_input
                                                .read(cx)
                                                .text()
                                                .trim()
                                                .to_string();
                                            let prompt_md = this
                                                .schedule_draft_prompt_input
                                                .read(cx)
                                                .text()
                                                .trim()
                                                .to_string();
                                            if schedule_text.is_empty() || prompt_md.is_empty() {
                                                return;
                                            }
                                            let conn = this.backend.connection_generation();
                                            let req_id = this
                                                .overview_session_data
                                                .next_schedule_request_id("draft");
                                            this.overview_session_data.schedule_draft_submit_seq =
                                                this.overview_session_data
                                                    .schedule_draft_submit_seq
                                                    .wrapping_add(1)
                                                    .max(1);
                                            let submit_gen = this
                                                .overview_session_data
                                                .schedule_draft_submit_seq;
                                            this.overview_session_data
                                                .pending_schedule_draft_submit =
                                                Some(PendingScheduleDraftSubmit {
                                                    submit_gen,
                                                    schedule_text: schedule_text.clone(),
                                                    prompt_md: prompt_md.clone(),
                                                });
                                            this.overview_session_data.schedule_error = None;
                                            this.backend.create_session_schedule_draft(
                                                conn,
                                                sid_create.clone(),
                                                submit_gen,
                                                desk_protocol::CreateSessionScheduleDraftRequest {
                                                    request_id: req_id,
                                                    title: None,
                                                    prompt_md,
                                                    schedule_text: Some(schedule_text),
                                                    timezone: None,
                                                },
                                            );
                                            cx.notify();
                                        },
                                    ))
                                })
                                .child(if draft_submitting {
                                    lang.text("초안 생성 중…", "Creating draft…")
                                } else {
                                    lang.text("초안 만들기", "Create draft")
                                });
                            let cancel_form_btn = div()
                                .id("overview-schedule-draft-create-cancel")
                                .tab_index(0)
                                .cursor_pointer()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overview_session_data.schedule_draft_form_open = false;
                                    this.overview_session_data.pending_schedule_draft_submit = None;
                                    this.schedule_draft_when_input
                                        .update(cx, |input, cx| input.clear(cx));
                                    this.schedule_draft_prompt_input
                                        .update(cx, |input, cx| input.clear(cx));
                                    cx.notify();
                                }))
                                .child(lang.text("취소", "Cancel"));
                            sched_box = sched_box.child(
                                div()
                                    .id("overview-schedule-draft-form")
                                    .w_full()
                                    .p(px(space::S2U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S1_5U))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg2))
                                            .child(lang.text(
                                                "직접 예약 초안 만들기",
                                                "Create schedule draft",
                                            )),
                                    )
                                    .child(self.schedule_draft_when_input.clone())
                                    .child(self.schedule_draft_prompt_input.clone())
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(space::S2U))
                                            .child(submit_btn)
                                            .child(cancel_form_btn),
                                    ),
                            );
                        } else {
                            sched_box = sched_box.child(
                                div()
                                    .id("overview-schedule-new-draft-btn")
                                    .tab_index(0)
                                    .cursor_pointer()
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.running))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.overview_session_data.schedule_draft_form_open = true;
                                        this.overview_session_data.schedule_error = None;
                                        let fh = this
                                            .schedule_draft_when_input
                                            .read(cx)
                                            .focus_handle
                                            .clone();
                                        fh.focus(window);
                                        cx.notify();
                                    }))
                                    .child(
                                        lang.text(
                                            "+ 직접 예약 초안 만들기",
                                            "+ New schedule draft",
                                        ),
                                    ),
                            );
                        }
                    }
                    if list.drafts.is_empty()
                        && list.schedules.is_empty()
                        && !self.overview_session_data.schedule_draft_form_open
                    {
                        sched_box = sched_box.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg4))
                                .child(lang.text(
                                    "대화에서 반복 일정을 요청하거나 직접 초안을 만들면 여기에서 확인 후 켤 수 있어요.",
                                    "Ask for a recurring schedule in chat or create a draft here to review and enable it.",
                                )),
                        );
                    }
                    for (idx, draft) in list.drafts.iter().enumerate() {
                        let sid_confirm = sid_for_sched.to_string();
                        let sid_cancel = sid_for_sched.to_string();
                        let draft_id_confirm = draft.id.clone();
                        let draft_id_cancel = draft.id.clone();
                        let rev_confirm = draft.revision.clone();
                        let rev_cancel = draft.revision.clone();
                        let runs_confirm = draft.next_runs_ms.clone();
                        let draft_autonomy = draft
                            .autonomy
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let formatted_runs: Vec<String> = draft
                            .next_runs_ms
                            .iter()
                            .filter_map(|ms| format_schedule_run_ms(*ms))
                            .collect();
                        let times_text = formatted_runs.join(" · ");
                        let can_confirm = list.access.can_manage
                            && draft.state == "ready"
                            && draft.next_runs_ms.len() == 3
                            && formatted_runs.len() == 3
                            && draft_autonomy.is_some();
                        let draft_state_label = match draft.state.as_str() {
                            "ready" => lang.text("확인 전", "Needs review"),
                            "needs_input" => lang.text("입력 필요", "Needs input"),
                            _ => lang.text("초안", "Draft"),
                        };
                        let prompt_full = draft.prompt_md.trim().to_string();
                        let autonomy_display = draft_autonomy.as_deref().map(|raw| {
                            let label = format_schedule_autonomy_label(raw, lang);
                            match lang {
                                NaraDisplayLang::Ko => format!("실행 권한: {label}"),
                                NaraDisplayLang::En => format!("Permission: {label}"),
                            }
                        });
                        let mut draft_card = div()
                            .id(("overview-schedule-draft", idx))
                            .w_full()
                            .p(px(space::S2U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(draft.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.needs))
                                            .child(draft_state_label),
                                    ),
                            )
                            .when(!prompt_full.is_empty(), |card| {
                                card.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg2))
                                        .child(prompt_full),
                                )
                            })
                            .when_some(autonomy_display, |card, line| {
                                card.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(type_scale::XS3))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg2))
                                        .child(line),
                                )
                            })
                            .when(!times_text.is_empty(), |card| {
                                card.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg3))
                                        .child(match lang {
                                            NaraDisplayLang::Ko => {
                                                format!("다음 3회: {times_text}")
                                            }
                                            NaraDisplayLang::En => {
                                                format!("Next 3 runs: {times_text}")
                                            }
                                        }),
                                )
                            });
                        for (q_idx, q) in draft.questions.iter().enumerate() {
                            draft_card = draft_card.child(
                                div()
                                    .id(("overview-schedule-draft-question", idx * 16 + q_idx))
                                    .w_full()
                                    .min_w_0()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.needs))
                                    .child(format_schedule_question_reason(&q.reason, lang)),
                            );
                        }
                        if list.access.can_manage {
                            let mut btn_row =
                                div().flex().flex_wrap().items_center().gap(px(space::S2U));
                            if can_confirm && let Some(autonomy_confirm) = draft_autonomy {
                                btn_row = btn_row.child(
                                    div()
                                        .id(("overview-schedule-draft-confirm", idx))
                                        .tab_index(0)
                                        .cursor_pointer()
                                        .text_size(px(type_scale::XS3))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.running))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let conn = this.backend.connection_generation();
                                            let req_id = this
                                                .overview_session_data
                                                .next_schedule_request_id("confirm");
                                            this.backend.confirm_session_schedule_draft(
                                                conn,
                                                sid_confirm.clone(),
                                                draft_id_confirm.clone(),
                                                desk_protocol::ConfirmSessionScheduleDraftRequest {
                                                    request_id: req_id,
                                                    expected_revision: rev_confirm.clone(),
                                                    confirmed_next_runs_ms: runs_confirm.clone(),
                                                    confirmed_autonomy: autonomy_confirm.clone(),
                                                },
                                            );
                                            cx.notify();
                                        }))
                                        .child(lang.text("확인 후 활성화", "Confirm & enable")),
                                );
                            }
                            btn_row = btn_row.child(
                                div()
                                    .id(("overview-schedule-draft-cancel", idx))
                                    .tab_index(0)
                                    .cursor_pointer()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let conn = this.backend.connection_generation();
                                        let req_id = this
                                            .overview_session_data
                                            .next_schedule_request_id("cancel");
                                        this.backend.cancel_session_schedule_draft(
                                            conn,
                                            sid_cancel.clone(),
                                            draft_id_cancel.clone(),
                                            desk_protocol::SessionScheduleActionRequest {
                                                request_id: req_id,
                                                expected_revision: rev_cancel.clone(),
                                            },
                                        );
                                        cx.notify();
                                    }))
                                    .child(lang.text("취소", "Cancel")),
                            );
                            draft_card = draft_card.child(btn_row);
                        }
                        sched_box = sched_box.child(draft_card);
                    }
                    for item in &list.schedules {
                        let is_active = item.is_active();
                        let next_time = item
                            .next_runs_ms
                            .first()
                            .and_then(|ms| format_schedule_run_ms(*ms));
                        let pause_reason_text = (!is_active)
                            .then(|| {
                                item.pause_reason
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(|r| format_schedule_pause_reason(r, lang))
                            })
                            .flatten();
                        let active_run_line = item
                            .active_run
                            .as_ref()
                            .map(|run| format_schedule_run_summary(run, true, lang));
                        let last_run_line = item
                            .last_run
                            .as_ref()
                            .map(|run| format_schedule_run_summary(run, false, lang));
                        let mut status_parts = vec![if is_active {
                            lang.text("활성", "Active").to_string()
                        } else {
                            lang.text("일시정지", "Paused").to_string()
                        }];
                        if let Some(reason) = pause_reason_text {
                            status_parts.push(reason);
                        }
                        if let Some(run_line) = active_run_line.or(last_run_line) {
                            status_parts.push(run_line);
                        }
                        let can_run_now = item.allows("run");
                        let can_toggle = (is_active && item.allows("pause"))
                            || (!is_active && item.allows("resume"));
                        let can_edit = list.access.can_manage;
                        let app_run = cx.entity();
                        let sid_run = sid_for_sched.to_string();
                        let scid_run = item.id.clone();
                        let rev_run = item.revision.clone();
                        let app_toggle = cx.entity();
                        let sid_toggle = sid_for_sched.to_string();
                        let scid_toggle = item.id.clone();
                        let rev_toggle = item.revision.clone();
                        let next_paused = is_active;
                        let app_edit = cx.entity();
                        sched_box = sched_box.child(
                            crate::ui_components::nara::render_thread_schedule_row(
                                crate::ui_components::nara::ThreadScheduleRowSpec {
                                    schedule_id: item.id.clone(),
                                    name: item.title.clone(),
                                    status_summary: status_parts.join(" · "),
                                    next_run_summary: next_time,
                                    enabled: is_active,
                                    locked: !list.access.can_manage,
                                    can_edit,
                                    can_run_now,
                                    can_toggle,
                                    lang,
                                    on_edit: Some(std::rc::Rc::new(move |_, cx| {
                                        app_edit.update(cx, |this, cx| {
                                            this.overview_session_data.schedule_draft_form_open =
                                                true;
                                            cx.notify();
                                        });
                                    })),
                                    on_run_now: Some(std::rc::Rc::new(move |_, cx| {
                                        let sid = sid_run.clone();
                                        let scid = scid_run.clone();
                                        let rev = rev_run.clone();
                                        app_run.update(cx, |this, cx| {
                                            let conn = this.backend.connection_generation();
                                            let req_id = this
                                                .overview_session_data
                                                .next_schedule_request_id("run");
                                            this.backend.run_session_schedule_now(
                                                conn,
                                                sid,
                                                scid,
                                                desk_protocol::SessionScheduleActionRequest {
                                                    request_id: req_id,
                                                    expected_revision: rev,
                                                },
                                            );
                                            cx.notify();
                                        });
                                    })),
                                    on_toggle: Some(std::rc::Rc::new(move |_, cx| {
                                        let sid = sid_toggle.clone();
                                        let scid = scid_toggle.clone();
                                        let rev = rev_toggle.clone();
                                        app_toggle.update(cx, |this, cx| {
                                            let conn = this.backend.connection_generation();
                                            let req_id = this
                                                .overview_session_data
                                                .next_schedule_request_id("toggle");
                                            this.backend.set_session_schedule_paused(
                                                conn,
                                                sid,
                                                scid,
                                                next_paused,
                                                desk_protocol::SessionScheduleActionRequest {
                                                    request_id: req_id,
                                                    expected_revision: rev,
                                                },
                                            );
                                            cx.notify();
                                        });
                                    })),
                                },
                                palette,
                            ),
                        );
                    }
                } else {
                    sched_box = sched_box.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg4))
                            .child(
                                lang.text("예약 정보를 불러오는 중이에요.", "Loading schedules..."),
                            ),
                    );
                }
                content = content.child(sched_box);
            }
        }
        if in_conversation
            && desk_protocol::is_session_agents_available(self.capabilities.as_ref())
            && !self.overview_session_data.agents_hide_row
            && let Some(sid_for_agents) = active_sid
        {
            has_summary_rows = true;
            let is_en = lang == NaraDisplayLang::En;
            let agents_resp = data_matches_session
                .then_some(self.overview_session_data.agents.as_ref())
                .flatten();
            let agents_loading = data_matches_session && self.overview_session_data.agents_loading;
            let agents_error = data_matches_session
                .then_some(self.overview_session_data.agents_error.as_deref())
                .flatten();
            let (agents_badge, agents_tone) = match agents_resp {
                Some(resp) if resp.is_counts_unobservable() => {
                    (resp.format_summary_badge(is_en), StatusTone::Needs)
                }
                Some(resp) => {
                    let counts = resp.counts.as_ref();
                    let active = counts.map_or(0, |c| c.active);
                    let total = counts.map_or(0, |c| c.total);
                    let tone = if active > 0 {
                        StatusTone::Running
                    } else if total > 0 {
                        StatusTone::Done
                    } else {
                        StatusTone::Idle
                    };
                    (resp.format_summary_badge(is_en), tone)
                }
                None if agents_loading => (
                    lang.text("불러오는 중", "Loading").to_string(),
                    StatusTone::Idle,
                ),
                None if agents_error.is_some() => (
                    lang.text("조회 실패", "Load failed").to_string(),
                    StatusTone::Failed,
                ),
                None => (
                    lang.text("미조회", "Not checked").to_string(),
                    StatusTone::Idle,
                ),
            };
            let sid_toggle_agents = sid_for_agents.to_string();
            content = content.child(
                render_primary_sidebar_row(
                    "overview-agents-btn",
                    IconName::Bots,
                    lang.text("작업 중인 에이전트", "Active agents"),
                    self.overview_session_data.agents_expanded,
                    Some((agents_badge, agents_tone)),
                    palette,
                )
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !desk_protocol::is_session_agents_available(this.capabilities.as_ref()) {
                        this.overview_session_data
                            .invalidate_agents_for_unavailable();
                        cx.notify();
                        return;
                    }
                    this.overview_session_data.agents_expanded =
                        !this.overview_session_data.agents_expanded;
                    if !this.overview_session_data.agents_expanded {
                        this.overview_session_data.invalidate_agents_requests();
                        this.overview_session_data.selected_agent_preview = None;
                        cx.notify();
                    } else if this.overview_session_data.agents_hard_stopped {
                        cx.notify();
                    } else if this.overview_session_data.agents.is_none()
                        || this.overview_session_data.agents_error.is_some()
                        || this.overview_session_data.has_unapplied_agents_revision()
                    {
                        this.load_overview_session_agents(
                            sid_toggle_agents.clone(),
                            this.overview_session_data.agents_scope,
                            None,
                            false,
                            cx,
                        );
                    } else {
                        cx.notify();
                    }
                })),
            );
            if self.overview_session_data.agents_expanded {
                let active_scope = self.overview_session_data.agents_scope;
                let app_scope = cx.entity();
                let sid_scope = sid_for_agents.to_string();
                let app_refresh = cx.entity();
                let sid_refresh = sid_for_agents.to_string();
                let app_retry = cx.entity();
                let sid_retry = sid_for_agents.to_string();
                let app_more = cx.entity();
                let sid_more = sid_for_agents.to_string();
                let app_open = cx.entity();
                let app_close_preview = cx.entity();
                let selected_preview = data_matches_session
                    .then_some(self.overview_session_data.selected_agent_preview.as_ref())
                    .flatten();
                let mut live_logs: Vec<String> = Vec::new();
                let mut controllable = false;
                let mut stop_child_thread_id: Option<String> = None;
                if let Some(preview) = selected_preview {
                    let target_thread = preview
                        .target
                        .as_ref()
                        .and_then(|t| t.thread_id.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    if let Some(coord) = self.thread_pane.read(cx).visible_subagents() {
                        if let Some(child) = coord.projection().children.iter().find(|c| {
                            target_thread.is_some_and(|tid| c.child_thread_id == tid)
                                || c.item_id == preview.key
                                || c.child_thread_id == preview.key
                        }) {
                            controllable = child.control.control_id().is_some();
                            stop_child_thread_id = Some(child.child_thread_id.clone());
                            if let Some(summary) = child
                                .summary
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                live_logs.push(summary.to_string());
                            }
                            if let Some(latest) = child
                                .latest_activity
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                live_logs.push(latest.to_string());
                            }
                            for tool in &child.tool_calls {
                                if tool.summary.trim().is_empty() {
                                    live_logs
                                        .push(format!("{} · {:?}", tool.tool_name, tool.status));
                                } else {
                                    live_logs.push(format!(
                                        "{} · {}",
                                        tool.tool_name,
                                        tool.summary.trim()
                                    ));
                                }
                            }
                        }
                    }
                }
                let sent_commands = selected_preview
                    .and_then(|p| self.overview_session_data.agent_steer_logs.get(&p.key))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let read_only = !self.surface_state.can_start_work();
                let app_stop = cx.entity();
                let app_expand = cx.entity();
                let app_close_panel = cx.entity();
                let app_steer = cx.entity();
                let agents_box = render_session_agents_panel_body_live(
                    SessionAgentsPanelView {
                        scope: active_scope,
                        response: agents_resp,
                        loading: agents_loading,
                        loading_more: data_matches_session
                            && self.overview_session_data.agents_loading_more,
                        error: agents_error,
                        notice: data_matches_session
                            .then_some(self.overview_session_data.agents_notice.as_deref())
                            .flatten(),
                        selected_preview,
                        lang,
                        palette,
                    },
                    SessionAgentLiveDetail {
                        controllable,
                        stop_child_thread_id: stop_child_thread_id.as_deref(),
                        read_only,
                        expanded: self.overview_session_data.selected_agent_expanded,
                        live_logs: &live_logs,
                        sent_commands,
                    },
                    SessionAgentsPanelActions {
                        on_select_scope: if !self.overview_session_data.agents_hard_stopped {
                            Some(Arc::new(move |next_scope, _, cx| {
                                let sid = sid_scope.clone();
                                app_scope.update(cx, |this, cx| {
                                    if !desk_protocol::is_session_agents_available(
                                        this.capabilities.as_ref(),
                                    ) {
                                        this.overview_session_data
                                            .invalidate_agents_for_unavailable();
                                        cx.notify();
                                        return;
                                    }
                                    this.load_overview_session_agents(
                                        sid, next_scope, None, false, cx,
                                    );
                                });
                            }))
                        } else {
                            None
                        },
                        on_refresh: if !self.overview_session_data.agents_hard_stopped {
                            Some(Arc::new(move |_, cx| {
                                let sid = sid_refresh.clone();
                                app_refresh.update(cx, |this, cx| {
                                    if !desk_protocol::is_session_agents_available(
                                        this.capabilities.as_ref(),
                                    ) {
                                        this.overview_session_data
                                            .invalidate_agents_for_unavailable();
                                        cx.notify();
                                        return;
                                    }
                                    this.overview_session_data.agents_notice = None;
                                    this.load_overview_session_agents(
                                        sid,
                                        this.overview_session_data.agents_scope,
                                        None,
                                        false,
                                        cx,
                                    );
                                });
                            }))
                        } else {
                            None
                        },
                        on_retry: if !self.overview_session_data.agents_hard_stopped {
                            Some(Arc::new(move |_, cx| {
                                let sid = sid_retry.clone();
                                app_retry.update(cx, |this, cx| {
                                    if !desk_protocol::is_session_agents_available(
                                        this.capabilities.as_ref(),
                                    ) {
                                        this.overview_session_data
                                            .invalidate_agents_for_unavailable();
                                        cx.notify();
                                        return;
                                    }
                                    this.load_overview_session_agents(
                                        sid,
                                        this.overview_session_data.agents_scope,
                                        None,
                                        false,
                                        cx,
                                    );
                                });
                            }))
                        } else {
                            None
                        },
                        on_load_more: if !self.overview_session_data.agents_hard_stopped {
                            Some(Arc::new(move |next_cur, _, cx| {
                                let sid = sid_more.clone();
                                app_more.update(cx, |this, cx| {
                                    if !desk_protocol::is_session_agents_available(
                                        this.capabilities.as_ref(),
                                    ) {
                                        this.overview_session_data
                                            .invalidate_agents_for_unavailable();
                                        cx.notify();
                                        return;
                                    }
                                    this.load_overview_session_agents(
                                        sid,
                                        active_scope,
                                        Some(next_cur),
                                        true,
                                        cx,
                                    );
                                });
                            }))
                        } else {
                            None
                        },
                        on_open_item: Some(Arc::new(move |item, _, cx| {
                            app_open.update(cx, |this, cx| {
                                this.navigate_session_agent_item(&item, cx);
                            });
                        })),
                        on_close_preview: Some(Arc::new(move |_, cx| {
                            app_close_preview.update(cx, |this, cx| {
                                this.overview_session_data.selected_agent_preview = None;
                                this.overview_session_data.selected_agent_expanded = false;
                                cx.notify();
                            });
                        })),
                    },
                    SessionAgentLiveDetailActions {
                        on_stop: Some(Arc::new(move |child_id, _, cx| {
                            app_stop.update(cx, |this, cx| {
                                this.thread_pane.update(cx, |pane, cx| {
                                    pane.request_stop_subagent(&child_id);
                                    cx.notify();
                                });
                            });
                        })),
                        on_toggle_expand: Some(Arc::new(move |_, cx| {
                            app_expand.update(cx, |this, cx| {
                                this.overview_session_data.selected_agent_expanded =
                                    !this.overview_session_data.selected_agent_expanded;
                                this.thread_pane.update(cx, |pane, cx| {
                                    pane.subtasks_sheet_open =
                                        this.overview_session_data.selected_agent_expanded;
                                    cx.notify();
                                });
                                cx.notify();
                            });
                        })),
                        on_close_panel: Some(Arc::new(move |_, cx| {
                            app_close_panel.update(cx, |this, cx| {
                                this.overview_session_data.selected_agent_preview = None;
                                this.overview_session_data.selected_agent_expanded = false;
                                this.overview_session_data.agents_expanded = false;
                                cx.notify();
                            });
                        })),
                        on_send_steer: Some(Arc::new(move |key, msg, _, cx| {
                            app_steer.update(cx, |this, cx| {
                                this.overview_session_data
                                    .agent_steer_logs
                                    .entry(key)
                                    .or_default()
                                    .push(msg);
                                cx.notify();
                            });
                        })),
                    },
                );
                content = content.child(agents_box);
            }
        }
        if in_conversation && data_matches_session {
            let flow_steps = map_flow_steps(&self.overview_session_data.flow_steps);
            if flow_steps.len() >= 2 {
                let (visible_flow_steps, hidden_flow_count) =
                    overview_flow_preview_window(&flow_steps, OVERVIEW_FLOW_MAX_VISIBLE_STEPS);
                has_summary_rows = true;
                content = content.child(
                    div()
                        .id("overview-flow-section")
                        .w_full()
                        .flex_shrink_0()
                        .overflow_hidden()
                        .px(px(space::S2U))
                        .py(px(space::S2U))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg3))
                                        .child(lang.text("진행", "Progress")),
                                )
                                .child(
                                    div()
                                        .id("overview-flow-detail-btn")
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgba(palette.hov)))
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .text_color(rgb(palette.fg2))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.inspect_workflow(cx);
                                        }))
                                        .child(lang.text("자세히", "Details")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .child(nara_flow(visible_flow_steps, palette)),
                        )
                        .when(hidden_flow_count > 0, |col| {
                            col.child(
                                div()
                                    .id("overview-flow-more-btn")
                                    .cursor_pointer()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg4))
                                    .hover(|s| s.text_color(rgb(palette.fg2)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.inspect_workflow(cx);
                                    }))
                                    .child(match lang {
                                        NaraDisplayLang::Ko => {
                                            format!("+{hidden_flow_count}단계 더 보기")
                                        }
                                        NaraDisplayLang::En => {
                                            format!("+{hidden_flow_count} more steps")
                                        }
                                    }),
                            )
                        }),
                );
            }
            let artifact_count = self.overview_session_data.artifacts.len();
            if artifact_count > 0 {
                has_summary_rows = true;
                content = content.child(
                    render_primary_sidebar_row(
                        "overview-artifacts-btn",
                        IconName::File,
                        lang.text("결과", "Results"),
                        false,
                        badge(artifact_count, StatusTone::Done),
                        palette,
                    )
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_results_artifacts_pane(window, cx);
                    })),
                );
            }
        }
        if in_conversation
            && let Some(sid) = active_sid
            && let Some((done, total)) = self
                .thread_pane
                .read(cx)
                .work_items_summary_for_session(sid)
        {
            has_summary_rows = true;
            let tone = if done == total {
                StatusTone::Done
            } else {
                StatusTone::Running
            };
            content = content.child(
                render_primary_sidebar_row(
                    "overview-work-items-btn",
                    IconName::Clipboard,
                    lang.text("할 일", "Tasks"),
                    false,
                    Some((format_work_items_progress_badge(done, total), tone)),
                    palette,
                )
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.thread_pane
                        .update(cx, |pane, cx| pane.open_work_items_panel(cx));
                })),
            );
        } else {
            content = content.child(
                div()
                    .id("overview-work-items-empty")
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S2U))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(icon_svg(
                                IconName::Clipboard,
                                component_size::ICON_SM,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .line_height(px(type_scale::LH_UI))
                                    .text_color(rgb(palette.fg2))
                                    .child(lang.text("할 일", "Tasks")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg4))
                            .child(lang.text("없음", "None")),
                    ),
            );
        }
        if in_conversation && self.diff_file_count > 0 {
            has_summary_rows = true;
            let diff_badge = format_diff_overview_badge(
                self.diff_file_count,
                self.overview_session_data.diff_additions,
                self.overview_session_data.diff_deletions,
                self.overview_session_data.diff_stats_measured,
            );
            content = content.child(
                render_primary_sidebar_row(
                    "overview-diff-btn",
                    IconName::Diff,
                    lang.text("변경 파일", "Changed files"),
                    false,
                    Some((diff_badge, StatusTone::Running)),
                    palette,
                )
                .tab_index(0)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_diff_pane(window, cx))),
            );
        }
        if in_conversation
            && data_matches_session
            && let Some(github_count) = self
                .overview_session_data
                .github
                .as_ref()
                .map(SessionGithubResponse::linked_count)
                .filter(|&count| count > 0)
        {
            has_summary_rows = true;
            content = content.child(
                render_primary_sidebar_row(
                    "overview-github-btn",
                    IconName::Link,
                    lang.text("이슈 · PR", "Issues · PRs"),
                    false,
                    badge(github_count, StatusTone::Running),
                    palette,
                )
                .tab_index(0)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_github_workbench_pane(window, cx);
                })),
            );
        }
        if self.center_mode == CenterMode::Bots {
            has_summary_rows = true;
            content = content.child(
                render_primary_sidebar_row(
                    "overview-qa-device-btn",
                    IconName::Globe,
                    UiCopyKey::ShellQaDevice.text(lang),
                    false,
                    None,
                    palette,
                )
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_qa_device(cx))),
            );
        }
        if confirm_count > 0 {
            has_summary_rows = true;
            content = content.child(
                render_primary_sidebar_row(
                    "overview-confirm-btn",
                    IconName::Shield,
                    UiCopyKey::ShellConfirm.text(lang),
                    false,
                    badge(confirm_count, StatusTone::Needs),
                    palette,
                )
                .tab_index(0)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.switch_session_submode(CenterMode::Confirm, window, cx);
                })),
            );
        }
        if self.center_mode == CenterMode::Project
            && let Some(branch) = self.active_project().and_then(|p| p.branch.clone())
        {
            has_summary_rows = true;
            content = content.child(branch_row(branch, lang, palette));
        }
        if !has_summary_rows {
            content = content.child(
                div()
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg4))
                    .child(lang.text("결과가 나오면 여기에 모여요.", "Results will appear here.")),
            );
        }
        if let Some(pip_el) = pip {
            let stack_height = (viewport_height - nara_layout::HEADER_HEIGHT_PX - space::S4U)
                .max(nara_layout::ZERO_PX);
            nara_rstack(
                content.into_any_element(),
                Some(pip_el),
                stack_height,
                nara_layout::ZERO_PX,
                nara_layout::ZERO_PX,
                pip_collapsed,
                palette,
            )
        } else {
            content
        }
    }

    pub(super) fn place_overview(
        center: Div,
        overview: Div,
        placement: OverviewPlacement,
        viewport_width: f32,
        palette: &'static ThemePalette,
    ) -> Div {
        let rail = div()
            .flex()
            .flex_col()
            .w(px(nara_layout::OVERVIEW_CARD_WIDTH_PX));
        match placement {
            OverviewPlacement::Side => {
                let dock_width = nara_layout::thread_dock_width_px(viewport_width);
                div()
                    .size_full()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .child(center)
                    .child(nara_thread_dock(
                        overview.flex_1().into_any_element(),
                        dock_width,
                        palette,
                    ))
            }
            OverviewPlacement::Overlay => div()
                .relative()
                .size_full()
                .min_h_0()
                .flex()
                .overflow_hidden()
                .child(center)
                .child(
                    gpui::deferred(
                        rail.absolute()
                            .top(px(nara_layout::ZERO_PX))
                            .right(px(space::S3U))
                            .max_h_full()
                            .max_w(px(nara_layout::NARA_OVERLAY_DRAWER_MAX_WIDTH_PX))
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.nara_lift()))
                            .shadow(palette.lift_2())
                            .overflow_hidden()
                            .occlude()
                            .child(
                                div()
                                    .id("overview-overlay-scroll")
                                    .flex_1()
                                    .min_h(px(nara_layout::ZERO_PX))
                                    .w_full()
                                    .overflow_y_scroll()
                                    .p(px(space::S2U))
                                    .child(overview.h_auto()),
                            ),
                    )
                    .with_priority(1),
                ),
            OverviewPlacement::Hidden => div()
                .relative()
                .size_full()
                .min_h_0()
                .flex()
                .overflow_hidden()
                .child(center),
        }
    }
}

#[cfg(feature = "gallery")]
pub(crate) fn host_row(
    remote: bool,
    open: bool,
    place: String,
    palette: &ThemePalette,
) -> Stateful<Div> {
    host_row_for_lang(remote, open, place, NaraDisplayLang::Ko, palette)
}

pub(crate) fn host_row_for_lang(
    remote: bool,
    open: bool,
    place: String,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Stateful<Div> {
    let single_line = place
        .strip_prefix("로컬 · ")
        .or_else(|| place.strip_prefix("원격 · "))
        .unwrap_or(&place)
        .to_string();
    let tip = format!(
        "{}: {single_line}",
        lang.text("실행 컴퓨터", "Execution host")
    );
    let palette_static = ThemePalette::for_mode(palette.mode);
    div()
        .id("overview-host-btn")
        .tab_index(0)
        .w_full()
        .min_h(px(component_size::CONTROL_MD))
        .px(px(space::S2_5U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .cursor_pointer()
        .when(open, |row| row.bg(rgba(palette.sel)))
        .hover(|s| s.bg(rgba(palette.hov)))
        .focus(|s| s.bg(rgba(palette.sel)))
        .tooltip(crate::ui_components::build_room_hint_tooltip(
            tip,
            palette_static,
        ))
        .child(icon_svg(
            if remote {
                IconName::BotCloud
            } else {
                IconName::Laptop
            },
            component_size::ICON_MD,
            Hsla::from(rgb(palette.fg2)),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg3))
                .child(single_line),
        )
        .child(icon_svg(
            IconName::ChevronRight,
            target_switcher::CHEVRON_ICON_PX,
            Hsla::from(rgb(palette.fg3)),
        ))
}

pub(crate) fn branch_row(
    branch: String,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Stateful<Div> {
    div()
        .id("overview-branch")
        .w_full()
        .flex_shrink_0()
        .px(px(space::S2_5U))
        .py(px(space::S2U))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg3))
        .child(
            div()
                .flex_shrink_0()
                .child(UiCopyKey::ShellDiffBranch.text(lang)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .child(branch),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_sits_beside_wide_chats_and_floats_over_narrow_ones() {
        assert_eq!(
            overview_placement(false, 1440., 900.),
            OverviewPlacement::Hidden
        );
        assert_eq!(
            overview_placement(true, 1180., 480.),
            OverviewPlacement::Side
        );
        assert_eq!(
            overview_placement(true, 1180., 479.),
            OverviewPlacement::Overlay
        );
        assert_eq!(
            overview_placement(true, 1179., 900.),
            OverviewPlacement::Overlay
        );
        assert_eq!(
            overview_placement(true, 900., 720.),
            OverviewPlacement::Overlay
        );
    }

    #[test]
    fn rstack_collapses_pip_at_480_and_expands_above() {
        let collapsed = nara_layout::resolve_rstack_layout(
            nara_layout::PIP_MIN_STACK_HEIGHT_PX,
            true,
            nara_layout::PIP_DEFAULT_HEIGHT_PX,
            false,
        );
        assert!(collapsed.pip_collapsed);
        assert_eq!(collapsed.pip_height, nara_layout::PIP_COLLAPSED_HEIGHT_PX);

        let expanded = nara_layout::resolve_rstack_layout(
            nara_layout::PIP_MIN_STACK_HEIGHT_PX + 1.0,
            true,
            nara_layout::PIP_DEFAULT_HEIGHT_PX,
            false,
        );
        assert!(!expanded.pip_collapsed);
        assert_eq!(expanded.pip_height, nara_layout::PIP_DEFAULT_HEIGHT_PX);
    }

    #[test]
    fn overview_flow_mapping_hides_single_step_and_maps_states() {
        let single = vec![SessionFlowStep {
            id: "s1".to_string(),
            label: "Plan".to_string(),
            owner_kind: "provider".to_string(),
            owner_name: "Planner".to_string(),
            provider_id: Some("claude".to_string()),
            status: "active".to_string(),
        }];
        assert!(map_flow_steps(&single).is_empty());

        let multi = vec![
            SessionFlowStep {
                id: "1".to_string(),
                label: "Plan".to_string(),
                owner_kind: "provider".to_string(),
                owner_name: "Planner".to_string(),
                provider_id: None,
                status: "done".to_string(),
            },
            SessionFlowStep {
                id: "2".to_string(),
                label: "Build".to_string(),
                owner_kind: "provider".to_string(),
                owner_name: String::new(),
                provider_id: Some("claude".to_string()),
                status: "active".to_string(),
            },
            SessionFlowStep {
                id: "3".to_string(),
                label: "Approve".to_string(),
                owner_kind: "human".to_string(),
                owner_name: "나".to_string(),
                provider_id: None,
                status: "waiting_human".to_string(),
            },
            SessionFlowStep {
                id: "4".to_string(),
                label: "Test".to_string(),
                owner_kind: "bot".to_string(),
                owner_name: "QA".to_string(),
                provider_id: None,
                status: "failed".to_string(),
            },
            SessionFlowStep {
                id: "5".to_string(),
                label: "Ship".to_string(),
                owner_kind: "human".to_string(),
                owner_name: String::new(),
                provider_id: None,
                status: "pending".to_string(),
            },
        ];
        let mapped = map_flow_steps(&multi);
        assert_eq!(mapped.len(), 5);
        assert_eq!(mapped[0].state, PartState::Done);
        assert_eq!(mapped[0].owner, "Planner");
        assert_eq!(mapped[1].state, PartState::Running);
        assert_eq!(mapped[1].owner, "claude");
        assert_eq!(mapped[2].state, PartState::Waiting);
        assert_eq!(mapped[2].owner, "나");
        assert_eq!(mapped[3].state, PartState::Failed);
        assert_eq!(mapped[4].state, PartState::Empty);
        assert_eq!(mapped[4].owner, "");
    }

    #[test]
    fn overview_flow_preview_window_caps_long_lists_around_active_step() {
        let make = |idx: usize, state: PartState| NaraFlowStep {
            label: format!("S{idx}"),
            owner: "A".to_string(),
            state,
        };
        let short = vec![make(1, PartState::Done), make(2, PartState::Running)];
        let (vis, hidden) = overview_flow_preview_window(&short, 4);
        assert_eq!(vis.len(), 2);
        assert_eq!(hidden, 0);

        let mut long: Vec<NaraFlowStep> = (0..32).map(|i| make(i, PartState::Done)).collect();
        long[20].state = PartState::Waiting;
        let (vis, hidden) = overview_flow_preview_window(&long, 4);
        assert_eq!(vis.len(), 4);
        assert_eq!(hidden, 28);
        assert!(vis.iter().any(|s| s.label == "S20"));

        let all_done: Vec<NaraFlowStep> = (0..10).map(|i| make(i, PartState::Done)).collect();
        let (vis, hidden) = overview_flow_preview_window(&all_done, 4);
        assert_eq!(hidden, 6);
        assert_eq!(vis[0].label, "S6");
        assert_eq!(vis[3].label, "S9");
    }

    #[test]
    fn overview_diff_badge_formats_line_counts_and_falls_back_to_file_count() {
        let files = vec![
            ChangedFileSummary {
                path: "a.rs".to_string(),
                session_path: None,
                project_path: None,
                change: desk_protocol::DiffChange::Modify,
                additions: 30,
                deletions: 12,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "b.rs".to_string(),
                session_path: None,
                project_path: None,
                change: desk_protocol::DiffChange::Add,
                additions: 12,
                deletions: 5,
                stats_measured: true,
            },
        ];
        let (add, del, measured) = sum_changed_file_line_counts(&files);
        assert_eq!((add, del, measured), (42, 17, true));
        assert_eq!(
            format_diff_overview_badge(2, add, del, measured),
            "+42 \u{2212}17"
        );

        let zero_measured = vec![ChangedFileSummary {
            path: "empty.rs".to_string(),
            session_path: None,
            project_path: None,
            change: desk_protocol::DiffChange::Modify,
            additions: 0,
            deletions: 0,
            stats_measured: true,
        }];
        let (add, del, measured) = sum_changed_file_line_counts(&zero_measured);
        assert_eq!((add, del, measured), (0, 0, true));
        assert_eq!(
            format_diff_overview_badge(1, add, del, measured),
            "+0 \u{2212}0"
        );

        let partial = vec![
            ChangedFileSummary {
                path: "tracked.rs".to_string(),
                session_path: None,
                project_path: None,
                change: desk_protocol::DiffChange::Modify,
                additions: 10,
                deletions: 2,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "untracked.rs".to_string(),
                session_path: None,
                project_path: None,
                change: desk_protocol::DiffChange::Add,
                additions: 0,
                deletions: 0,
                stats_measured: false,
            },
        ];
        let (add, del, measured) = sum_changed_file_line_counts(&partial);
        assert_eq!((add, del, measured), (10, 2, false));
        assert_eq!(format_diff_overview_badge(2, add, del, measured), "2");

        let mut data = OverviewSessionData::default();
        data.set_diff_stats(42, 17, true);
        assert!(data.diff_stats_measured);
        data.clear_diff_stats();
        assert_eq!(
            (
                data.diff_additions,
                data.diff_deletions,
                data.diff_stats_measured
            ),
            (0, 0, false)
        );
    }

    #[test]
    fn overview_work_items_summary_counts_verified_done_over_total() {
        let item = |id: &str, status: &str| SessionWorkItem {
            id: id.to_string(),
            session_id: "s1".to_string(),
            project_id: None,
            origin_turn_seq: 1,
            title: id.to_string(),
            verbatim_constraint: None,
            status: status.to_string(),
            evidence_ref: None,
            done_report: None,
            revision: 1,
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(summarize_work_items_progress(&[]), None);
        let items = vec![
            item("1", "verified_done"),
            item("2", "verified_done"),
            item("3", "verified_done"),
            item("4", "in_progress"),
            item("5", "dropped_by_user"),
        ];
        assert_eq!(summarize_work_items_progress(&items), Some((3, 4)));
        assert_eq!(format_work_items_progress_badge(3, 4), "3/4");
        assert_eq!(
            summarize_work_items_progress(&[item("d1", "dropped_by_user")]),
            None
        );
    }

    #[test]
    fn overview_session_data_rejects_stale_session_and_sequence_updates() {
        let mut data = OverviewSessionData::default();
        let seq1 = data.reset_for_session(Some("s1".to_string()));
        let seq2 = data.reset_for_session(Some("s2".to_string()));
        assert!(!data.accept_fetched("s1", seq1, None, Some(vec![]), None));
        assert!(!data.accept_fetched("s2", seq1, None, Some(vec![]), None));
        assert!(data.accept_fetched(
            "s2",
            seq2,
            Some(Some(SessionFlowResponse {
                session_id: "s2".to_string(),
                editable: true,
                steps: vec![SessionFlowStep {
                    id: "st1".to_string(),
                    label: "Step 1".to_string(),
                    owner_kind: "provider".to_string(),
                    owner_name: "A".to_string(),
                    provider_id: Some("claude".to_string()),
                    status: "done".to_string(),
                }],
            })),
            Some(vec![SessionArtifactRecord {
                id: "a1".to_string(),
                name: "out.md".to_string(),
                ..Default::default()
            }]),
            Some(SessionGithubResponse::default()),
        ));
        assert_eq!(data.flow_steps.len(), 1);
        assert_eq!(data.artifacts.len(), 1);
        assert!(data.github.is_some());

        let seq3 = data.begin_refresh_for_session("s2");
        assert_eq!(data.flow_steps.len(), 1);
        assert!(data.accept_fetched("s2", seq3, None, None, None));
        assert_eq!(data.flow_steps.len(), 1);
        let seq4 = data.begin_refresh_for_session("s2");
        assert!(data.accept_fetched("s2", seq4, Some(None), None, None));
        assert!(data.flow_steps.is_empty());
    }

    #[test]
    fn running_server_copied_notice_formats_ko_and_en() {
        assert_eq!(
            running_server_copied_notice("http://127.0.0.1:3000", NaraDisplayLang::Ko),
            "서버 주소를 복사했어요: http://127.0.0.1:3000"
        );
        assert_eq!(
            running_server_copied_notice("http://127.0.0.1:3000", NaraDisplayLang::En),
            "Copied server URL: http://127.0.0.1:3000"
        );
    }

    #[test]
    fn session_drawers_do_not_hide_bots_overview_or_stay_open_outside_chat() {
        let wide_w = nara_layout::NARA_WIDE_MIN_WIDTH_PX;
        let wide_h = nara_layout::NARA_COMPACT_MIN_HEIGHT_PX;
        let drawers = [
            WorkflowDrawer::SessionFlow("s1".to_string()),
            WorkflowDrawer::SessionArtifacts("s1".to_string()),
        ];
        for drawer in &drawers {
            let chat_visible = drawer.is_open_for_chat(
                is_workflow_chat_mode(CenterMode::Home, ProjectTab::Chat),
                Some("s1"),
                false,
            );
            assert!(chat_visible);
            assert!(!should_open_overview(
                CenterMode::Home,
                ProjectTab::Chat,
                false,
                chat_visible,
                None,
                wide_w,
                wide_h,
            ));

            let project_chat_visible = drawer.is_open_for_chat(
                is_workflow_chat_mode(CenterMode::Project, ProjectTab::Chat),
                Some("s1"),
                false,
            );
            assert!(project_chat_visible);
            assert!(!should_open_overview(
                CenterMode::Project,
                ProjectTab::Chat,
                false,
                project_chat_visible,
                None,
                wide_w,
                wide_h,
            ));

            for (mode, tab) in [
                (CenterMode::Settings, ProjectTab::Chat),
                (CenterMode::Connections, ProjectTab::Chat),
                (CenterMode::Bots, ProjectTab::Chat),
                (CenterMode::Confirm, ProjectTab::Chat),
                (CenterMode::Schedule, ProjectTab::Chat),
                (CenterMode::Project, ProjectTab::TasksPr),
            ] {
                let is_chat = is_workflow_chat_mode(mode, tab);
                assert!(!is_chat);
                assert!(!drawer.is_session_flow_open_for(is_chat, Some("s1")));
                assert!(!drawer.is_session_artifacts_open_for(is_chat, Some("s1")));
                assert!(!drawer.is_open_for_chat(is_chat, Some("s1"), false));
            }

            let bots_drawer_visible = drawer.is_open_for_chat(
                is_workflow_chat_mode(CenterMode::Bots, ProjectTab::Chat),
                Some("s1"),
                false,
            );
            assert!(should_open_overview(
                CenterMode::Bots,
                ProjectTab::Chat,
                false,
                bots_drawer_visible,
                None,
                wide_w,
                wide_h,
            ));
        }
    }

    #[test]
    fn overview_session_target_ignores_active_session_outside_conversations() {
        assert_eq!(
            overview_conversation_session_id(CenterMode::Home, Some("s1")),
            Some("s1")
        );
        assert_eq!(
            overview_conversation_session_id(CenterMode::Project, Some("s1")),
            Some("s1")
        );
        for mode in [
            CenterMode::Bots,
            CenterMode::Confirm,
            CenterMode::Schedule,
            CenterMode::Settings,
            CenterMode::Connections,
        ] {
            assert_eq!(overview_conversation_session_id(mode, Some("s1")), None);
        }
    }

    #[test]
    fn clearing_or_switching_session_closes_session_drawers_for_overview() {
        let wide_w = nara_layout::NARA_WIDE_MIN_WIDTH_PX;
        let wide_h = nara_layout::NARA_COMPACT_MIN_HEIGHT_PX;
        for mut drawer in [
            WorkflowDrawer::SessionFlow("s1".to_string()),
            WorkflowDrawer::SessionArtifacts("s1".to_string()),
        ] {
            assert!(!should_open_overview(
                CenterMode::Home,
                ProjectTab::Chat,
                false,
                drawer.is_open_for_chat(true, Some("s1"), false),
                None,
                wide_w,
                wide_h,
            ));
            drawer.reset_for_session_transition();
            assert!(!drawer.is_open());
            for active in [None, Some("s2"), Some("s1")] {
                let drawer_visible = drawer.is_open_for_chat(true, active, false);
                assert!(!drawer_visible);
                assert!(should_open_overview(
                    CenterMode::Home,
                    ProjectTab::Chat,
                    false,
                    drawer_visible,
                    None,
                    wide_w,
                    wide_h,
                ));
            }
        }
    }
}
