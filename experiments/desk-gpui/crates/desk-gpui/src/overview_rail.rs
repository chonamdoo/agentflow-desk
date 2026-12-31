use super::{CenterMode, DeskApp, ProjectTab};
use crate::diff_pane::{ChangedFileSummary, InspectorTab};
use crate::icons::{IconName, icon_svg};
use crate::media_preview::ActiveRightPanel;
use crate::remote_access::host_place_label;
use crate::task_pane::render_primary_sidebar_row;
use crate::theme::{
    StatusTone, ThemePalette, component_size, nara_layout, radius, space, target_switcher,
    type_scale,
};
use crate::ui_components::nara::{
    NaraDisplayLang, NaraFlowStep, PartState, RunningServerActions, RunningServerItem, UiCopyKey,
    nara_flow, nara_rstack, nara_running_servers_section_interactive, nara_thread_dock,
    nara_toggle_switch, running_server_open_url,
};
use crate::ui_components::render_toolbar_icon_button;
use crate::workbench_git_pane::WorkbenchSectionTab;
use crate::workflow_progress::WorkflowDrawer;
use desk_protocol::{
    SessionArtifactRecord, SessionFlowResponse, SessionFlowStep, SessionGithubResponse,
    SessionWorkItem,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, FontWeight, Hsla, IntoElement, Pixels,
    Stateful, Window, div, prelude::*, px, rgb, rgba,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub(super) type HostRowAnchor = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(Debug, Clone, Default)]
pub(super) struct OverviewSessionData {
    pub(super) session_id: Option<String>,
    pub(super) request_seq: u64,
    pub(super) flow_steps: Vec<SessionFlowStep>,
    pub(super) artifacts: Vec<SessionArtifactRecord>,
    pub(super) github: Option<SessionGithubResponse>,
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
        self.diff_additions = 0;
        self.diff_deletions = 0;
        self.diff_stats_measured = false;
        self.request_seq
    }

    pub(super) fn begin_refresh_for_session(&mut self, session_id: &str) -> u64 {
        if self.session_id.as_deref() == Some(session_id) {
            self.request_seq = self.request_seq.wrapping_add(1);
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
        .border_1()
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

pub(super) fn render_session_artifacts_detail_drawer(
    artifacts: &[SessionArtifactRecord],
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    close: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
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
        for artifact in artifacts {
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
        .border_1()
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
        should_open_overview(
            self.center_mode,
            self.project_tab,
            self.show_target_switcher_menu,
            self.right_drawer_hides_overview() || narrow_left_drawer_open,
            self.overview_override,
            viewport_width,
            viewport_height,
        )
    }

    fn overview_toggle_blocked_by_narrow_mirror(
        &self,
        viewport_width: f32,
        viewport_height: f32,
        cx: &App,
    ) -> bool {
        self.active_right_panel() == ActiveRightPanel::LiveSurface
            && (crate::ui_components::nara::NaraDesktopTier::from_viewport(
                viewport_width,
                viewport_height,
            ) != crate::ui_components::nara::NaraDesktopTier::Wide
                || self.live_surface_panel.read(cx).state.expanded)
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
        let session_id = sid.to_string();
        let req_sid = session_id.clone();
        let read = self.backend.runtime.spawn(async move {
            let (flow, artifacts, github) = tokio::join!(
                client.get_session_flow(&req_sid),
                client.list_session_artifacts(&req_sid),
                client.get_session_github(&req_sid),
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
            (flow.ok(), artifacts.ok(), github.ok(), artifacts_for_html)
        });
        cx.spawn(async move |this, cx| {
            let Ok((flow, artifacts, github, artifacts_for_html)) = read.await else {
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

    fn open_results_artifacts_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_saved_fold_panels();
        self.nara_fold.on_manual_right_panel_toggle();
        self.narrow_start_rail_expanded = false;
        self.nara_fold.set_left_drawer_open(false);
        self.right_panel.close_image_preview();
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
                        crate::task_pane::is_session_pinned(s.pinned_at.as_deref()),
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
        let pin_info = active_session_entry
            .as_ref()
            .filter(|(sid, _, _, _)| self.is_session_pin_eligible(sid, cx))
            .map(|(sid, _, _, pinned)| (sid.clone(), *pinned));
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
                                    .bg(rgb(palette.fg3)),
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
                        .py(px(space::S1_5U))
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
                    .py(px(space::S1_5U))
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
                    lang.text("Diff", "Diff"),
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
        content = content.child(
            div()
                .w_full()
                .h(px(nara_layout::ONE_PX))
                .bg(rgba(palette.line)),
        );
        let (pin_checked, pin_enabled, pin_target_sid) = match pin_info {
            Some((sid, pinned)) => (pinned, true, Some(sid)),
            None => (false, false, None),
        };
        let pin_switch =
            nara_toggle_switch("overview-pin-switch", pin_checked, pin_enabled, palette)
                .when(!pin_enabled, |sw| {
                    sw.tooltip(crate::ui_components::build_room_hint_tooltip(
                        UiCopyKey::ShellPinDisabledHint.text(lang),
                        palette,
                    ))
                })
                .when_some(pin_target_sid, |sw, sid| {
                    let next_pinned = !pin_checked;
                    sw.on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.backend.ui_tx.try_send(
                            crate::backend::BackendMsg::RequestToggleSessionPin {
                                session_id: sid.clone(),
                                pinned: next_pinned,
                            },
                        );
                        cx.notify();
                    }))
                });
        content = content.child(
            div()
                .id("overview-pin-row")
                .w_full()
                .px(px(space::S2U))
                .py(px(space::S2U))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg2))
                        .child(UiCopyKey::ShellPinConversation.text(lang)),
                )
                .child(pin_switch),
        );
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
        .py(px(space::S1_5U))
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
