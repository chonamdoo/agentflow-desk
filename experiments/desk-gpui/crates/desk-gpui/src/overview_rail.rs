use super::{CenterMode, DeskApp, ProjectTab, home_start_fresh_button_label};
use crate::diff_pane::{ChangedFileSummary, InspectorTab};
use crate::icons::{IconName, icon_svg};
use crate::media_preview::ActiveRightPanel;
use crate::remote_access::host_place_label;
use crate::task_pane::render_primary_sidebar_row;
use crate::theme::{
    StatusTone, ThemePalette, component_size, nara_layout, radius, space, target_switcher,
    type_scale,
};
use crate::ui_components::choice_menu::{ChoiceMenu, Entry};
use crate::ui_components::nara::{
    NaraDisplayLang, NaraFlowStep, PartState, RunningServerActions, RunningServerItem, UiCopyKey,
    nara_flow, nara_rstack, nara_running_servers_section_interactive, running_server_open_url,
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
        self.request_seq
    }

    pub(super) fn set_diff_stats(&mut self, additions: u64, deletions: u64) {
        self.diff_additions = additions;
        self.diff_deletions = deletions;
    }

    pub(super) fn accept_fetched(
        &mut self,
        session_id: &str,
        request_seq: u64,
        flow: Option<SessionFlowResponse>,
        artifacts: Option<Vec<SessionArtifactRecord>>,
        github: Option<SessionGithubResponse>,
    ) -> bool {
        if self.session_id.as_deref() != Some(session_id) || self.request_seq != request_seq {
            return false;
        }
        if let Some(flow) = flow {
            self.flow_steps = flow.steps;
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

pub(super) fn sum_changed_file_line_counts(files: &[ChangedFileSummary]) -> (u64, u64) {
    files.iter().fold((0u64, 0u64), |(add, del), file| {
        (
            add.saturating_add(file.additions),
            del.saturating_add(file.deletions),
        )
    })
}

pub(super) fn format_diff_overview_badge(
    file_count: usize,
    additions: u64,
    deletions: u64,
) -> String {
    if additions > 0 || deletions > 0 {
        format!("+{additions} \u{2212}{deletions}")
    } else {
        file_count.min(99).to_string()
    }
}

pub(crate) fn summarize_work_items_progress(items: &[SessionWorkItem]) -> Option<(usize, usize)> {
    if items.is_empty() {
        return None;
    }
    let done = items
        .iter()
        .filter(|item| item.status == "verified_done")
        .count();
    Some((done, items.len()))
}

pub(super) fn format_work_items_progress_badge(done: usize, total: usize) -> String {
    format!("{done}/{total}")
}

pub(super) fn map_flow_steps(steps: &[SessionFlowStep]) -> Vec<NaraFlowStep> {
    if steps.len() < 2 {
        return Vec::new();
    }
    steps
        .iter()
        .map(|step| {
            let state = match step.status.trim().to_ascii_lowercase().as_str() {
                "waiting" | "needs_input" | "blocked" => PartState::Waiting,
                "failed" | "error" => PartState::Failed,
                "done" | "completed" | "merged" => PartState::Done,
                "running" | "in_progress" | "active" => PartState::Running,
                _ => PartState::Empty,
            };
            NaraFlowStep {
                label: step.label.clone(),
                owner: step.owner.clone(),
                state,
            }
        })
        .collect()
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

fn holds_conversation(mode: CenterMode) -> bool {
    matches!(
        mode,
        CenterMode::Home | CenterMode::Project | CenterMode::WorkspaceEmpty
    )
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

    fn right_drawer_open(&self) -> bool {
        self.active_right_panel() != ActiveRightPanel::None
            || matches!(self.workflow_drawer, WorkflowDrawer::Open(..))
    }

    pub(super) fn overview_open(&self, viewport_width: f32, viewport_height: f32) -> bool {
        if self.show_target_switcher_menu {
            return true;
        }
        if self.right_drawer_open() {
            return false;
        }
        match self.overview_override {
            Some((mode, open))
                if mode == self.center_mode
                    || (holds_conversation(mode) && holds_conversation(self.center_mode)) =>
            {
                open
            }
            _ => {
                viewport_width >= nara_layout::NARA_WIDE_MIN_WIDTH_PX
                    && viewport_height >= nara_layout::NARA_COMPACT_MIN_HEIGHT_PX
                    && match self.center_mode {
                        CenterMode::Home | CenterMode::Bots => true,
                        CenterMode::Project => self.project_tab == ProjectTab::Chat,
                        _ => false,
                    }
            }
        }
    }

    pub(super) fn toggle_overview(
        &mut self,
        viewport_width: f32,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) {
        let next = !self.overview_open(viewport_width, viewport_height);
        if next {
            self.close_right_drawers(cx);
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
        let app = cx.entity();
        let entry = |label: String, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let app = app.clone();
            Entry {
                label,
                action: Rc::new(move |window: &mut Window, cx: &mut App| {
                    app.update(cx, |this, cx| run(this, window, cx));
                }),
            }
        };
        let counted = |label: &str, count: usize| {
            if count > 0 {
                format!("{label} · {count}")
            } else {
                label.to_string()
            }
        };
        let mut items = vec![
            entry(
                counted(UiCopyKey::ShellConfirm.text(lang), confirm_count),
                |this, window, cx| this.switch_session_submode(CenterMode::Confirm, window, cx),
            ),
            entry(
                format!(
                    "{} {}",
                    UiCopyKey::SidebarSearch.text(lang),
                    crate::theme::SHORTCUT_SEARCH_HINT
                ),
                |this, _, _| {
                    let _ = this
                        .backend
                        .ui_tx
                        .try_send(crate::backend::BackendMsg::OpenGlobalSearch);
                },
            ),
        ];
        if holds_conversation(self.center_mode) {
            items.push(entry(
                counted(UiCopyKey::ShellDiffPr.text(lang), self.diff_file_count),
                |this, window, cx| this.toggle_diff_pane(window, cx),
            ));
            if let Some(active_sid) = self.active_session_id.clone()
                && self.is_session_pin_eligible(&active_sid, cx)
                && let Some(session_entry) = self
                    .task_pane
                    .read(cx)
                    .sessions
                    .iter()
                    .find(|s| s.id == active_sid)
            {
                let is_pinned =
                    crate::task_pane::is_session_pinned(session_entry.pinned_at.as_deref());
                let next_pinned = !is_pinned;
                let label = if is_pinned {
                    lang.text("고정 해제", "Unpin")
                } else {
                    lang.text("고정하기", "Pin")
                }
                .to_string();
                let app = app.clone();
                items.push(Entry {
                    label,
                    action: Rc::new(move |_: &mut Window, cx: &mut App| {
                        app.update(cx, |this, cx| {
                            let _ = this.backend.ui_tx.try_send(
                                crate::backend::BackendMsg::RequestToggleSessionPin {
                                    session_id: active_sid.clone(),
                                    pinned: next_pinned,
                                },
                            );
                            cx.notify();
                        });
                    }),
                });
            }
        }
        if self.center_mode == CenterMode::Bots {
            let label = if self.bots_qa_open() {
                UiCopyKey::ShellQaDeviceClose
            } else {
                UiCopyKey::ShellQaDevice
            };
            items.push(entry(label.text(lang).to_string(), |this, _, cx| {
                this.toggle_qa_device(cx)
            }));
        }
        if self.center_mode == CenterMode::Home {
            items.push(entry(
                home_start_fresh_button_label(self.starting_fresh_home).to_string(),
                |this, _, cx| this.start_fresh_home_conversation(cx),
            ));
            if super::studios_think_entry_visible() {
                items.push(entry(
                    UiCopyKey::ShellStudiosThink.text(lang).to_string(),
                    |this, window, cx| {
                        this.switch_session_submode(CenterMode::StudiosThink, window, cx)
                    },
                ));
            }
        }
        let overview_open = self.overview_open(viewport_width, self.last_viewport_height);
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(space::S1U))
            .when(!sidebar_open, |row| {
                row.child(
                    render_toolbar_icon_button(
                        "header-usage-btn",
                        IconName::History,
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
            .child(
                render_toolbar_icon_button(
                    "header-toggle-overview-btn",
                    IconName::PanelRight,
                    UiCopyKey::ShellRightPanel.text(lang),
                    palette,
                )
                .when(overview_open, |button| button.bg(rgba(palette.sel)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let vh = f32::from(window.viewport_size().height);
                    this.toggle_overview(viewport_width, vh, cx);
                })),
            )
            .child(ChoiceMenu {
                id: "header-more",
                trigger: render_toolbar_icon_button(
                    "header-more-btn",
                    IconName::Dots,
                    UiCopyKey::SidebarShowMore.text(lang),
                    palette,
                )
                .relative()
                .when(unread, |button| {
                    button.child(super::header_notification_dot(
                        "header-more-dot",
                        palette.needs,
                    ))
                }),
                items,
                current: None,
                palette,
            })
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
        let Some(client) = self.backend.current_desk_client() else {
            return;
        };
        let session_id = sid.to_string();
        let req_sid = session_id.clone();
        let read = self.backend.runtime.spawn(async move {
            let (flow, artifacts, github) = tokio::join!(
                client.get_session_flow(&req_sid),
                client.list_session_artifacts(&req_sid),
                client.get_session_github(&req_sid),
            );
            (flow.ok().flatten(), artifacts.ok(), github.ok())
        });
        cx.spawn(async move |this, cx| {
            let Ok((flow, artifacts, github)) = read.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if app.overview_session_data.accept_fetched(
                    &session_id,
                    request_seq,
                    flow,
                    artifacts,
                    github,
                ) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_results_artifacts_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.right_panel.close_image_preview();
        self.set_diff_drawer_open(true, cx);
        self.diff_manual_override = Some(true);
        self.hydrate_diff_if_needed(cx);
        self.diff_pane
            .update(cx, |pane, cx| pane.set_tab(InspectorTab::Files, cx));
        self.diff_pane.read(cx).focus_handle.focus(window);
        cx.notify();
    }

    fn open_github_workbench_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            div()
                .id("overview-running-servers-offline")
                .w_full()
                .px(px(space::S2U))
                .py(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(lang.text("실행 중인 서버 · 연결 끊김", "Running servers · Offline"))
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
            div().id("overview-running-servers").w_full().child(
                nara_running_servers_section_interactive(
                    &servers,
                    self.running_servers_expanded,
                    actions,
                    lang,
                    palette,
                ),
            )
        } else if self.surface_state.host_resources.is_none() {
            div()
                .id("overview-running-servers-loading")
                .w_full()
                .px(px(space::S2U))
                .py(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(lang.text("실행 중인 서버 · 불러오는 중", "Running servers · Loading"))
        } else {
            div()
                .id("overview-running-servers-unavailable")
                .w_full()
                .px(px(space::S2U))
                .py(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(lang.text(
                    "실행 중인 서버 · 확인 불가",
                    "Running servers · Unavailable",
                ))
        };
        let mut content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(self.render_host_row(palette, cx))
            .child(
                div()
                    .w_full()
                    .h(px(nara_layout::ONE_PX))
                    .bg(rgba(palette.line)),
            )
            .child(running_servers_section)
            .child(
                div()
                    .w_full()
                    .h(px(nara_layout::ONE_PX))
                    .bg(rgba(palette.line)),
            );
        let mut has_summary_rows = false;
        let in_conversation = holds_conversation(self.center_mode);
        let active_sid = self.active_session_id.as_deref();
        let data_matches_session =
            active_sid.is_some() && self.overview_session_data.session_id.as_deref() == active_sid;
        if in_conversation && data_matches_session {
            let flow_steps = map_flow_steps(&self.overview_session_data.flow_steps);
            if flow_steps.len() >= 2 {
                has_summary_rows = true;
                content = content.child(
                    div()
                        .id("overview-flow-section")
                        .w_full()
                        .flex_shrink_0()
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
                        .child(nara_flow(&flow_steps, palette)),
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
                    IconName::Check,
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
        }
        if in_conversation && self.diff_file_count > 0 {
            has_summary_rows = true;
            let diff_badge = format_diff_overview_badge(
                self.diff_file_count,
                self.overview_session_data.diff_additions,
                self.overview_session_data.diff_deletions,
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
        let stack_height = (viewport_height - nara_layout::HEADER_HEIGHT_PX - space::S4U)
            .max(nara_layout::ZERO_PX);
        nara_rstack(
            content.into_any_element(),
            pip,
            stack_height,
            nara_layout::ZERO_PX,
            nara_layout::ZERO_PX,
            pip_collapsed,
            palette,
        )
    }

    pub(super) fn place_overview(center: Div, overview: Div, placement: OverviewPlacement) -> Div {
        let rail = div()
            .flex()
            .flex_col()
            .w(px(nara_layout::OVERVIEW_CARD_WIDTH_PX));
        match placement {
            OverviewPlacement::Side => div()
                .size_full()
                .min_h_0()
                .flex()
                .overflow_hidden()
                .child(center)
                .child(
                    rail.h_full()
                        .flex_shrink_0()
                        .pt(px(nara_layout::ZERO_PX))
                        .pb(px(space::S4U))
                        .mr(px(space::S3U))
                        .child(overview.flex_1()),
                ),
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
                            .max_w(px(nara_layout::NARA_OVERLAY_DRAWER_MAX_WIDTH_PX))
                            .occlude()
                            .child(overview.h_auto()),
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
    div()
        .id("overview-host-btn")
        .tab_index(0)
        .w_full()
        .min_h(px(nara_layout::HOST_BAR_HEIGHT_PX))
        .px(px(space::S2_5U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .cursor_pointer()
        .when(open, |row| row.bg(rgba(palette.sel)))
        .hover(|s| s.bg(rgba(palette.hov)))
        .focus(|s| s.bg(rgba(palette.sel)))
        .child(icon_svg(
            if remote {
                IconName::BotCloud
            } else {
                IconName::Terminal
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
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg3))
                        .child(place),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg4))
                        .child(lang.text("실행 컴퓨터", "Execution host")),
                ),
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
            label: "Plan".to_string(),
            owner: "Planner".to_string(),
            status: "running".to_string(),
        }];
        assert!(map_flow_steps(&single).is_empty());

        let multi = vec![
            SessionFlowStep {
                label: "Plan".to_string(),
                owner: "Planner".to_string(),
                status: "done".to_string(),
            },
            SessionFlowStep {
                label: "Build".to_string(),
                owner: "Builder".to_string(),
                status: "running".to_string(),
            },
            SessionFlowStep {
                label: "Approve".to_string(),
                owner: "You".to_string(),
                status: "waiting".to_string(),
            },
            SessionFlowStep {
                label: "Test".to_string(),
                owner: "QA".to_string(),
                status: "failed".to_string(),
            },
        ];
        let mapped = map_flow_steps(&multi);
        assert_eq!(mapped.len(), 4);
        assert_eq!(mapped[0].state, PartState::Done);
        assert_eq!(mapped[1].state, PartState::Running);
        assert_eq!(mapped[2].state, PartState::Waiting);
        assert_eq!(mapped[3].state, PartState::Failed);
    }

    #[test]
    fn overview_diff_badge_formats_line_counts_and_falls_back_to_file_count() {
        let files = vec![
            ChangedFileSummary {
                path: "a.rs".to_string(),
                change: desk_protocol::DiffChange::Modify,
                additions: 30,
                deletions: 12,
                stats_measured: true,
            },
            ChangedFileSummary {
                path: "b.rs".to_string(),
                change: desk_protocol::DiffChange::Add,
                additions: 12,
                deletions: 5,
                stats_measured: true,
            },
        ];
        let (add, del) = sum_changed_file_line_counts(&files);
        assert_eq!((add, del), (42, 17));
        assert_eq!(format_diff_overview_badge(2, add, del), "+42 \u{2212}17");
        assert_eq!(format_diff_overview_badge(3, 0, 0), "3");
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
        ];
        assert_eq!(summarize_work_items_progress(&items), Some((3, 4)));
        assert_eq!(format_work_items_progress_badge(3, 4), "3/4");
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
            Some(SessionFlowResponse {
                steps: vec![SessionFlowStep {
                    label: "Step 1".to_string(),
                    owner: "A".to_string(),
                    status: "done".to_string(),
                }],
            }),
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
}
