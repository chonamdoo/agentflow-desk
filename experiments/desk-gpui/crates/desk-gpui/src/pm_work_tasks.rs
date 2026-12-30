use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use desk_protocol::{
    ApprovalDecision, Capabilities, DeskError, RuntimeResponse, Session, WORK_TASK_SESSION_PURPOSE,
    WorkTaskAttempt, WorkTaskDetailResponse, WorkTaskItem, WorkTaskListResponse,
    WorkTaskMutationResponse, WorkTaskRequestDetail, WorkTaskStatus, WorkTasksRealtimeEvent,
    is_pm_work_tasks_available,
};
use gpui::{
    App, Div, FontWeight, Hsla, MouseButton, ParentElement, SharedString, Stateful, Styled, Window,
    div, prelude::*, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{StatusTone, ThemePalette, nara_layout, radius, space, type_scale};
use crate::ui_components::nara::NaraDisplayLang;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PmWorkTaskFilter {
    #[default]
    All,
    NeedsReview,
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmWorkTaskMutationAction {
    Pause,
    Resume,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmWorkTaskActionError {
    pub message: String,
    pub code: Option<String>,
    pub should_refresh: bool,
    pub is_read_only_device: bool,
}

impl PmWorkTaskActionError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            should_refresh: false,
            is_read_only_device: false,
        }
    }

    pub fn from_desk_error(err: &DeskError, lang: NaraDisplayLang) -> Self {
        let code = err.api_error_code();
        let is_read_only_device = err.is_read_only_device();
        let (message, should_refresh) = match (code.as_deref(), err) {
            (Some("capability_unavailable"), _) => (
                lang.text(
                    "작업 세션 기능이 꺼져 있어요.",
                    "Work tasks are disabled on this server.",
                )
                .to_string(),
                false,
            ),
            (Some("owner_required"), _) => (
                lang.text(
                    "소유자 권한에서만 작업 상태를 바꿀 수 있어요.",
                    "Only the owner can change work task state.",
                )
                .to_string(),
                false,
            ),
            _ if is_read_only_device => (
                lang.text(
                    "보기만 권한에서는 작업 상태를 바꿀 수 없어요.",
                    "Read-only access cannot change work tasks.",
                )
                .to_string(),
                false,
            ),
            (Some("estop_active"), _) => (
                lang.text(
                    "전체 멈춤 중에는 이어 갈 수 없어요.",
                    "Cannot resume while emergency stop is active.",
                )
                .to_string(),
                true,
            ),
            (Some("estop_epoch_changed"), _) => (
                lang.text(
                    "멈춤 상태가 바뀌어 발송하지 않았어요. 다시 확인해 주세요.",
                    "Stop state changed before sending. Please review again.",
                )
                .to_string(),
                true,
            ),
            (Some("task_already_done"), _) => (
                lang.text("이미 끝난 작업이에요.", "This task is already complete.")
                    .to_string(),
                true,
            ),
            (Some("work_task_not_running"), _) => (
                lang.text(
                    "지금 바꿀 수 있는 상태가 아니에요.",
                    "This task cannot be changed in its current state.",
                )
                .to_string(),
                true,
            ),
            (Some("work_task_not_resumable"), _) => (
                lang.text(
                    "지금은 이어 갈 수 없는 작업이에요.",
                    "This task cannot be resumed right now.",
                )
                .to_string(),
                true,
            ),
            (Some("work_task_still_running"), _) => (
                lang.text(
                    "이전 실행이 아직 끝나지 않았어요.",
                    "The previous run is still stopping.",
                )
                .to_string(),
                true,
            ),
            (Some("provider_mcp_unsupported"), _) => (
                lang.text(
                    "이 프로바이더는 결과 제출 도구를 지원하지 않아요.",
                    "This provider does not support result submission tools.",
                )
                .to_string(),
                true,
            ),
            (Some("work_session_archived"), _) => (
                lang.text(
                    "보관된 작업 대화는 보관을 푼 뒤 이어 갈 수 있어요.",
                    "Unarchive this work session before resuming.",
                )
                .to_string(),
                true,
            ),
            (Some("project_archived"), _) => (
                lang.text(
                    "제거된 프로젝트의 작업은 이어 갈 수 없어요.",
                    "Tasks in a removed project cannot be resumed.",
                )
                .to_string(),
                true,
            ),
            (Some("work_tasks_not_found" | "work_task_not_found"), _) => (
                lang.text("이 작업 세션을 찾지 못했어요.", "Work task not found.")
                    .to_string(),
                true,
            ),
            (Some("work_request_needs_answer"), _) => (
                lang.text(
                    "선택지나 승인으로 직접 답해 주세요.",
                    "Please respond directly to this work request.",
                )
                .to_string(),
                true,
            ),
            _ if err.is_forbidden() => (
                lang.text(
                    "이 작업을 바꿀 권한이 없어요.",
                    "You do not have permission to change this task.",
                )
                .to_string(),
                false,
            ),
            _ => (
                err.refusal_message().unwrap_or_else(|| {
                    lang.text(
                        "작업 정보를 처리하지 못했어요. 다시 시도해 주세요.",
                        "Could not complete the work task request. Please try again.",
                    )
                    .to_string()
                }),
                false,
            ),
        };
        Self {
            message,
            code,
            should_refresh,
            is_read_only_device,
        }
    }
}

pub fn is_work_task_purpose(purpose: &str) -> bool {
    purpose
        .trim()
        .eq_ignore_ascii_case(WORK_TASK_SESSION_PURPOSE)
}

pub fn status_meta(
    status: &str,
    reason: Option<&str>,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match WorkTaskStatus::from_wire(status, reason) {
        WorkTaskStatus::NotStarted => (lang.text("시작 전", "Not started"), StatusTone::Idle),
        WorkTaskStatus::Waiting => (lang.text("대기", "Waiting"), StatusTone::Idle),
        WorkTaskStatus::Running => (lang.text("진행 중", "Running"), StatusTone::Running),
        WorkTaskStatus::NeedsReview => (lang.text("확인 필요", "Needs review"), StatusTone::Needs),
        WorkTaskStatus::Paused => (lang.text("멈춤", "Paused"), StatusTone::Idle),
        WorkTaskStatus::Failed => (lang.text("실패", "Failed"), StatusTone::Failed),
        WorkTaskStatus::Done => (lang.text("완료", "Done"), StatusTone::Done),
    }
}

pub fn format_elapsed_short(elapsed_ms: Option<i64>, lang: NaraDisplayLang) -> Option<String> {
    let ms = elapsed_ms.filter(|&v| v >= 0)?;
    let secs = ms / 1_000;
    if secs < 60 {
        return Some(if lang == NaraDisplayLang::En {
            format!("{secs}s")
        } else {
            format!("{secs}초")
        });
    }
    let mins = secs / 60;
    if mins < 60 {
        return Some(if lang == NaraDisplayLang::En {
            format!("{mins}m")
        } else {
            format!("{mins}분")
        });
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    Some(if lang == NaraDisplayLang::En {
        format!("{hours}h {rem_mins}m")
    } else {
        format!("{hours}시간 {rem_mins}분")
    })
}

fn tone_color(tone: StatusTone, palette: &'static ThemePalette) -> Hsla {
    match tone {
        StatusTone::Needs => Hsla::from(rgb(palette.needs)),
        StatusTone::Running => Hsla::from(rgb(palette.fg)),
        StatusTone::Done => Hsla::from(rgb(palette.done)),
        StatusTone::Failed => Hsla::from(rgb(palette.failed)),
        _ => Hsla::from(rgb(palette.fg3)),
    }
}

#[derive(Debug, Default)]
pub struct PmWorkTasksUiState {
    pub connection_gen: u64,
    pub parent_session_id: Option<String>,
    pub project_id: Option<String>,
    pub request_seq: u64,
    pub detail_request_seq: u64,
    pub mutation_seq: u64,
    pub list: Option<WorkTaskListResponse>,
    pub detail: Option<(String, WorkTaskDetailResponse)>,
    pub loading: bool,
    pub detail_loading: bool,
    pub error: Option<String>,
    pub busy_task_id: Option<String>,
    pub action_error: Option<String>,
    pub device_read_only: bool,
    pub filter: PmWorkTaskFilter,
    pub sheet_open: bool,
    pub more_menu_open: bool,
    pub active_past_attempt_session_id: Option<String>,
    pub pending_decisions: HashSet<String>,
    seen_pm_answers: HashMap<(u64, String), u64>,
    pub work_task_parents: HashMap<String, String>,
    pub pm_session_ids: HashSet<String>,
    pub session_projects: HashMap<String, String>,
}

impl PmWorkTasksUiState {
    pub fn on_connection_change(&mut self, next_conn: u64) {
        self.connection_gen = next_conn;
        self.parent_session_id = None;
        self.project_id = None;
        self.request_seq = self.request_seq.wrapping_add(1);
        self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        self.list = None;
        self.detail = None;
        self.loading = false;
        self.detail_loading = false;
        self.error = None;
        self.busy_task_id = None;
        self.action_error = None;
        self.device_read_only = false;
        self.filter = PmWorkTaskFilter::All;
        self.sheet_open = false;
        self.more_menu_open = false;
        self.active_past_attempt_session_id = None;
        self.pending_decisions.clear();
        self.work_task_parents.clear();
        self.pm_session_ids.clear();
        self.session_projects.clear();
    }

    pub fn sync_sessions(&mut self, sessions: &[Session]) {
        self.work_task_parents.clear();
        self.pm_session_ids.clear();
        self.session_projects.clear();
        for s in sessions {
            if let Some(pid) = s
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                self.session_projects.insert(s.id.clone(), pid.to_string());
            }
            if s.role.trim().eq_ignore_ascii_case("pm") {
                self.pm_session_ids.insert(s.id.clone());
            }
            if is_work_task_purpose(&s.purpose)
                && let Some(parent_id) = s
                    .parent_session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty() && *v != s.id.as_str())
            {
                self.work_task_parents
                    .insert(s.id.clone(), parent_id.to_string());
            }
        }
    }

    pub fn resolve_pm_parent_for_session(&self, sid: &str) -> Option<String> {
        if let Some(parent) = self.work_task_parents.get(sid) {
            return Some(parent.clone());
        }
        if self.pm_session_ids.contains(sid) {
            return Some(sid.to_string());
        }
        if let Some((parent, _)) = self.parent_session_id.as_deref().zip(self.list.as_ref())
            && self.list.as_ref().is_some_and(|list| {
                list.tasks
                    .iter()
                    .any(|task| task.session_id.as_deref() == Some(sid))
            })
        {
            return Some(parent.to_string());
        }
        if let Some(parent) = self.parent_session_id.as_deref()
            && self.active_past_attempt_session_id.as_deref() == Some(sid)
        {
            return Some(parent.to_string());
        }
        None
    }

    pub fn is_task_session(&self, sid: &str) -> bool {
        self.work_task_parents.contains_key(sid)
            || self.list.as_ref().is_some_and(|list| {
                list.tasks
                    .iter()
                    .any(|task| task.session_id.as_deref() == Some(sid))
            })
            || self.active_past_attempt_session_id.as_deref() == Some(sid)
    }

    pub fn is_past_attempt_session(&self, sid: &str) -> bool {
        if self.active_past_attempt_session_id.as_deref() == Some(sid) {
            return true;
        }
        if let Some((_, detail)) = &self.detail {
            let is_current = detail.task.session_id.as_deref() == Some(sid);
            if !is_current
                && detail
                    .attempts
                    .iter()
                    .any(|attempt| attempt.session_id.as_deref() == Some(sid))
            {
                return true;
            }
        }
        false
    }

    pub fn task_for_session(&self, sid: &str) -> Option<&WorkTaskItem> {
        self.list
            .as_ref()?
            .tasks
            .iter()
            .find(|task| task.session_id.as_deref() == Some(sid))
    }

    pub fn detail_for_task(&self, task_id: &str) -> Option<&WorkTaskDetailResponse> {
        self.detail
            .as_ref()
            .filter(|(id, _)| id == task_id)
            .map(|(_, detail)| detail)
    }

    pub fn clear_active_scope(&mut self) {
        self.parent_session_id = None;
        self.project_id = None;
        self.request_seq = self.request_seq.wrapping_add(1);
        self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        self.list = None;
        self.detail = None;
        self.loading = false;
        self.detail_loading = false;
        self.error = None;
        self.busy_task_id = None;
        self.action_error = None;
        self.sheet_open = false;
        self.more_menu_open = false;
        self.active_past_attempt_session_id = None;
    }

    pub fn begin_list_load(
        &mut self,
        parent_session_id: String,
        project_id: Option<String>,
    ) -> (u64, String, u64) {
        let same_parent = self.parent_session_id.as_deref() == Some(parent_session_id.as_str())
            && self.project_id == project_id;
        if !same_parent {
            self.list = None;
            self.detail = None;
            self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
            self.mutation_seq = self.mutation_seq.wrapping_add(1);
            self.busy_task_id = None;
            self.filter = PmWorkTaskFilter::All;
            self.sheet_open = false;
            self.more_menu_open = false;
            self.action_error = None;
            self.active_past_attempt_session_id = None;
        }
        self.parent_session_id = Some(parent_session_id.clone());
        self.project_id = project_id;
        self.request_seq = self.request_seq.wrapping_add(1);
        self.loading = true;
        self.error = None;
        (self.connection_gen, parent_session_id, self.request_seq)
    }

    pub fn begin_detail_load(&mut self, task_id: String) -> Option<(u64, String, String, u64)> {
        let parent = self.parent_session_id.clone()?;
        self.detail_request_seq = self.detail_request_seq.wrapping_add(1);
        self.detail_loading = true;
        if self.detail.as_ref().is_some_and(|(id, _)| id != &task_id) {
            self.detail = None;
        }
        Some((
            self.connection_gen,
            parent,
            task_id,
            self.detail_request_seq,
        ))
    }

    pub fn begin_mutation(&mut self, task_id: &str) -> Option<(u64, String, String, u64)> {
        if self.busy_task_id.is_some() {
            return None;
        }
        let parent = self.parent_session_id.clone()?;
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        self.busy_task_id = Some(task_id.to_string());
        self.action_error = None;
        self.more_menu_open = false;
        Some((
            self.connection_gen,
            parent,
            task_id.to_string(),
            self.mutation_seq,
        ))
    }

    pub fn accept_list(
        &mut self,
        connection: u64,
        parent_session_id: &str,
        request_seq: u64,
        result: Result<WorkTaskListResponse, PmWorkTaskActionError>,
        viewing_pm_directly: bool,
    ) -> bool {
        if connection != self.connection_gen
            || self.parent_session_id.as_deref() != Some(parent_session_id)
            || request_seq != self.request_seq
        {
            return false;
        }
        self.loading = false;
        match result {
            Ok(list) => {
                if list.session_id != parent_session_id {
                    self.error = Some("응답 대상 PM 대화가 일치하지 않아요.".to_string());
                    return true;
                }
                if let Some(expected_pid) = self.project_id.as_deref()
                    && list.project_id != expected_pid
                {
                    self.error = Some("응답 프로젝트가 현재 프로젝트와 달라요.".to_string());
                    return true;
                }
                self.project_id = Some(list.project_id.clone());
                self.error = None;
                let answer_count = list.pm.answer_count;
                self.list = Some(list);
                if viewing_pm_directly {
                    self.seen_pm_answers
                        .insert((connection, parent_session_id.to_string()), answer_count);
                }
                true
            }
            Err(err) => {
                if err.is_read_only_device {
                    self.device_read_only = true;
                }
                self.error = Some(err.message);
                true
            }
        }
    }

    pub fn accept_detail(
        &mut self,
        connection: u64,
        parent_session_id: &str,
        task_id: &str,
        request_seq: u64,
        result: Result<WorkTaskDetailResponse, PmWorkTaskActionError>,
    ) -> bool {
        if connection != self.connection_gen
            || self.parent_session_id.as_deref() != Some(parent_session_id)
            || request_seq != self.detail_request_seq
        {
            return false;
        }
        self.detail_loading = false;
        match result {
            Ok(detail) => {
                if detail.task.id != task_id {
                    return false;
                }
                self.detail = Some((task_id.to_string(), detail));
                true
            }
            Err(err) => {
                if err.is_read_only_device {
                    self.device_read_only = true;
                }
                self.action_error = Some(err.message);
                true
            }
        }
    }

    pub fn accept_mutation(
        &mut self,
        connection: u64,
        parent_session_id: &str,
        task_id: &str,
        mutation_seq: u64,
        result: Result<WorkTaskMutationResponse, PmWorkTaskActionError>,
    ) -> bool {
        if connection != self.connection_gen
            || self.parent_session_id.as_deref() != Some(parent_session_id)
            || mutation_seq != self.mutation_seq
        {
            return false;
        }
        self.busy_task_id = None;
        match result {
            Ok(updated) => {
                if updated.task.id == task_id {
                    if let Some(list) = self.list.as_mut()
                        && let Some(row) = list.tasks.iter_mut().find(|t| t.id == task_id)
                    {
                        *row = updated.task.clone();
                    }
                    if let Some((id, detail)) = self.detail.as_mut()
                        && id == task_id
                    {
                        detail.task = updated.task;
                    }
                }
                self.action_error = None;
                true
            }
            Err(err) => {
                if err.is_read_only_device {
                    self.device_read_only = true;
                }
                self.action_error = Some(err.message);
                err.should_refresh
            }
        }
    }

    pub fn should_refresh_for_ws_event(
        &self,
        connection: u64,
        event: &WorkTasksRealtimeEvent,
    ) -> bool {
        if connection != self.connection_gen {
            return false;
        }
        if self.parent_session_id.as_deref() != Some(event.session_id.as_str()) {
            return false;
        }
        if let Some(expected_pid) = self.project_id.as_deref()
            && event.project_id != expected_pid
        {
            return false;
        }
        self.list
            .as_ref()
            .is_none_or(|list| list.revision != event.revision)
    }

    pub fn mark_pm_answers_seen(&mut self) {
        let (Some(parent), Some(list)) = (self.parent_session_id.as_ref(), self.list.as_ref())
        else {
            return;
        };
        self.seen_pm_answers
            .insert((self.connection_gen, parent.clone()), list.pm.answer_count);
    }

    pub fn unread_pm_answer_count(&self) -> u64 {
        let (Some(parent), Some(list)) = (self.parent_session_id.as_ref(), self.list.as_ref())
        else {
            return 0;
        };
        let Some(&seen) = self
            .seen_pm_answers
            .get(&(self.connection_gen, parent.clone()))
        else {
            return 0;
        };
        list.pm.answer_count.saturating_sub(seen)
    }

    pub fn can_mutate(
        &self,
        caps: Option<&Capabilities>,
        connected: bool,
        revoked: bool,
        archived: bool,
        active_sid: Option<&str>,
    ) -> bool {
        is_pm_work_tasks_available(caps)
            && connected
            && !revoked
            && !self.device_read_only
            && !archived
            && !active_sid.is_some_and(|sid| self.is_past_attempt_session(sid))
    }

    pub fn can_send_task_decision(
        &self,
        caps: Option<&Capabilities>,
        connected: bool,
        revoked: bool,
        archived: bool,
        active_sid: Option<&str>,
        task_session_id: Option<&str>,
        request: &WorkTaskRequestDetail,
    ) -> bool {
        if !self.can_mutate(caps, connected, revoked, archived, active_sid) {
            return false;
        }
        if task_session_id.is_none() || task_session_id != active_sid {
            return false;
        }
        if self.pending_decisions.contains(&request.id) {
            return false;
        }
        if matches!(request.request_type.as_str(), "send" | "send_check") {
            return request.send_content().is_some();
        }
        true
    }

    pub fn filtered_tasks(&self) -> Vec<&WorkTaskItem> {
        let Some(list) = self.list.as_ref() else {
            return Vec::new();
        };
        list.tasks
            .iter()
            .filter(|task| match self.filter {
                PmWorkTaskFilter::All => true,
                PmWorkTaskFilter::NeedsReview => {
                    task.effective_status() == WorkTaskStatus::NeedsReview
                }
                PmWorkTaskFilter::Running => task.effective_status() == WorkTaskStatus::Running,
            })
            .collect()
    }

    pub fn filter_counts(&self) -> (usize, usize, usize) {
        let Some(list) = self.list.as_ref() else {
            return (0, 0, 0);
        };
        let mut needs = 0usize;
        let mut running = 0usize;
        for task in &list.tasks {
            match task.effective_status() {
                WorkTaskStatus::NeedsReview => needs += 1,
                WorkTaskStatus::Running => running += 1,
                _ => {}
            }
        }
        (list.tasks.len(), needs, running)
    }
}

pub struct PmWorkTaskListCallbacks {
    pub on_select_filter: Arc<dyn Fn(PmWorkTaskFilter, &mut Window, &mut App) + 'static>,
    pub on_open_task: Arc<dyn Fn(String, String, &mut Window, &mut App) + 'static>,
}

pub fn render_pm_work_task_list_panel(
    state: &PmWorkTasksUiState,
    active_session_id: Option<&str>,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    callbacks: PmWorkTaskListCallbacks,
) -> Stateful<Div> {
    let (total, needs, running) = state.filter_counts();
    let mut root = div()
        .id("pm-work-tasks-panel")
        .w_full()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(space::S2U))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("작업 목록", "Work tasks")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(total.to_string()),
                ),
        );

    let mut filter_bar = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap(px(space::S1U))
        .pb(px(space::S2U))
        .border_b_1()
        .border_color(rgba(palette.line));
    for (filter, label) in [
        (
            PmWorkTaskFilter::All,
            format!("{} {total}", lang.text("전체", "All")),
        ),
        (
            PmWorkTaskFilter::NeedsReview,
            format!("{} {needs}", lang.text("확인 필요", "Needs review")),
        ),
        (
            PmWorkTaskFilter::Running,
            format!("{} {running}", lang.text("진행 중", "Running")),
        ),
    ] {
        let active = state.filter == filter;
        let on_filter = Arc::clone(&callbacks.on_select_filter);
        let id_suffix = match filter {
            PmWorkTaskFilter::All => "all",
            PmWorkTaskFilter::NeedsReview => "needs",
            PmWorkTaskFilter::Running => "running",
        };
        filter_bar = filter_bar.child(
            div()
                .id(SharedString::from(format!("pm-task-filter-{id_suffix}")))
                .cursor_pointer()
                .h(px(crate::theme::component_size::CONTROL_SM))
                .px(px(space::S2U))
                .rounded(px(radius::PILL))
                .flex()
                .items_center()
                .bg(if active {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                })
                .hover(|s| s.bg(rgba(palette.hov)))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .whitespace_nowrap()
                .on_click(move |_, window, cx| on_filter(filter, window, cx))
                .child(label),
        );
    }
    root = root.child(filter_bar);

    if let Some(err) = state.error.as_deref() {
        return root.child(
            div()
                .px(px(space::S1_5U))
                .py(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.failed))
                .child(err.to_string()),
        );
    }

    if state.loading && state.list.is_none() {
        return root.child(
            div()
                .px(px(space::S1_5U))
                .py(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text("작업 목록을 불러오는 중이에요…", "Loading work tasks…")),
        );
    }

    let rows = state.filtered_tasks();
    if rows.is_empty() {
        return root.child(
            div()
                .px(px(space::S1_5U))
                .py(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text("표시할 작업이 없어요.", "No tasks to show.")),
        );
    }

    let mut list_col = div().w_full().flex().flex_col().flex_shrink_0();
    for task in rows {
        let (status_label, tone) = status_meta(&task.status, task.reason.as_deref(), lang);
        let is_active =
            active_session_id.is_some() && task.session_id.as_deref() == active_session_id;
        let mut meta_parts = vec![task.provider.clone()];
        if let Some(todo) = &task.todo {
            meta_parts.push(format!(
                "{} {}/{}",
                lang.text("할 일", "Todo"),
                todo.done,
                todo.total
            ));
        }
        if let Some(elapsed) = format_elapsed_short(task.elapsed_ms, lang) {
            meta_parts.push(elapsed);
        }
        if let Some(files) = task.changed_files.filter(|&n| n > 0) {
            meta_parts.push(format!("{} {files}", lang.text("바뀐 파일", "Changed")));
        }
        let open_target = task.session_id.clone().map(|sid| (task.id.clone(), sid));
        let on_open = Arc::clone(&callbacks.on_open_task);
        let row = div()
            .id(SharedString::from(format!("pm-work-task-row-{}", task.id)))
            .w_full()
            .flex_shrink_0()
            .px(px(space::S1_5U))
            .py(px(space::S2_5U))
            .border_b_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .bg(if is_active {
                rgba(palette.sel)
            } else {
                crate::theme::transparent()
            })
            .when(open_target.is_some(), |d| {
                d.cursor_pointer().hover(|s| s.bg(rgba(palette.hov)))
            })
            .when_some(open_target, |d, (tid, sid)| {
                d.on_click(move |_, window, cx| on_open(tid.clone(), sid.clone(), window, cx))
            })
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(task.title.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tone_color(tone, palette))
                            .child(status_label),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .whitespace_nowrap()
                    .truncate()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(meta_parts.join(" · ")),
            );
        list_col = list_col.child(row);
    }
    root.child(list_col)
}

pub struct PmWorkTaskBackBarProps<'a> {
    pub task: Option<&'a WorkTaskItem>,
    pub unread_pm_answers: u64,
    pub is_past_attempt: bool,
    pub menu_open: bool,
    pub can_mutate: bool,
    pub busy: bool,
    pub action_error: Option<&'a str>,
    pub lang: NaraDisplayLang,
    pub palette: &'static ThemePalette,
}

pub struct PmWorkTaskBackBarCallbacks {
    pub on_back_to_pm: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
    pub on_toggle_menu: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
    pub on_mutate: Arc<dyn Fn(String, PmWorkTaskMutationAction, &mut Window, &mut App) + 'static>,
}

pub fn render_pm_work_task_back_bar(
    props: PmWorkTaskBackBarProps<'_>,
    callbacks: PmWorkTaskBackBarCallbacks,
) -> Stateful<Div> {
    let palette = props.palette;
    let lang = props.lang;
    let on_back = Arc::clone(&callbacks.on_back_to_pm);
    let mut left = div()
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .id("work-task-back-to-pm")
                .cursor_pointer()
                .h(px(crate::theme::component_size::CONTROL_SM))
                .px(px(space::S2U))
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .hover(|s| s.bg(rgba(palette.hov)))
                .on_click(move |_, window, cx| on_back(window, cx))
                .child(icon_svg(
                    IconName::ArrowLeft,
                    space::S3_5U,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .child(lang.text("PM 대화", "PM chat")),
                )
                .when(props.unread_pm_answers > 0, |d| {
                    d.child(
                        div()
                            .id("work-task-back-to-pm-count")
                            .px(px(space::S1_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.action_bg))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.action_fg))
                            .child(format!("+{}", props.unread_pm_answers.min(99))),
                    )
                }),
        );
    if let Some(task) = props.task {
        let (label, tone) = status_meta(&task.status, task.reason.as_deref(), lang);
        left = left.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone_color(tone, palette))
                .whitespace_nowrap()
                .child(label),
        );
    }
    if props.is_past_attempt {
        left = left.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(lang.text("지난 시도 · 읽기 전용", "Past attempt · Read only")),
        );
    }

    let action_btn = props
        .task
        .filter(|_| !props.is_past_attempt)
        .and_then(|task| {
            if task.can_pause {
                Some((
                    task.id.clone(),
                    PmWorkTaskMutationAction::Pause,
                    lang.text("멈추기", "Pause"),
                    IconName::Pause,
                ))
            } else if task.can_resume {
                Some((
                    task.id.clone(),
                    PmWorkTaskMutationAction::Resume,
                    lang.text("이어 가기", "Resume"),
                    IconName::Play,
                ))
            } else {
                None
            }
        });

    let mut right = div().relative().flex().items_center().flex_shrink_0();
    if let Some((task_id, action, action_label, icon)) = action_btn {
        let on_toggle = Arc::clone(&callbacks.on_toggle_menu);
        let on_mutate = Arc::clone(&callbacks.on_mutate);
        let enabled = props.can_mutate && !props.busy;
        right = right
            .child(
                div()
                    .id("pm-task-more-toggle")
                    .cursor_pointer()
                    .h(px(crate::theme::component_size::CONTROL_SM))
                    .w(px(crate::theme::component_size::CONTROL_SM))
                    .rounded(px(radius::SM))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .on_click(move |_, window, cx| on_toggle(window, cx))
                    .child(icon_svg(
                        IconName::Dots,
                        space::S3_5U,
                        Hsla::from(rgb(palette.fg2)),
                    )),
            )
            .when(props.menu_open, |d| {
                d.child(
                    div()
                        .id("pm-task-more-menu")
                        .absolute()
                        .right_0()
                        .top(px(crate::theme::component_size::CONTROL_SM + space::S1U))
                        .min_w(px(space::both_sides(space::S9U)))
                        .p(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .child(
                            div()
                                .id("pm-task-more-action")
                                .h(px(crate::theme::component_size::CONTROL_SM))
                                .px(px(space::S2_5U))
                                .rounded(px(radius::SM))
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .when(enabled, |btn| {
                                    btn.cursor_pointer()
                                        .hover(|s| s.bg(rgba(palette.hov)))
                                        .on_click(move |_, window, cx| {
                                            on_mutate(task_id.clone(), action, window, cx);
                                        })
                                })
                                .text_size(px(type_scale::UI))
                                .text_color(if enabled {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.text_disabled)
                                })
                                .child(icon_svg(
                                    icon,
                                    space::S3_5U,
                                    Hsla::from(rgb(if enabled {
                                        palette.fg2
                                    } else {
                                        palette.text_disabled
                                    })),
                                ))
                                .child(action_label),
                        ),
                )
            });
    }

    div()
        .id("pm-work-task-back-bar")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .border_b_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.bg))
        .child(
            div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(left)
                .child(right),
        )
        .when_some(props.action_error, |col, err| {
            col.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .pb(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(err.to_string()),
            )
        })
}

pub struct PmWorkTaskDecisionCallbacks {
    pub on_respond:
        Arc<dyn Fn(String, String, String, RuntimeResponse, &mut Window, &mut App) + 'static>,
    pub on_open_attempt: Arc<dyn Fn(String, String, &mut Window, &mut App) + 'static>,
}

pub fn render_pm_work_task_decision_card(
    detail: &WorkTaskDetailResponse,
    can_respond: bool,
    busy: bool,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    callbacks: PmWorkTaskDecisionCallbacks,
) -> Option<Stateful<Div>> {
    let has_attempts = !detail.attempts.is_empty();
    let req = detail.request.as_ref();
    if req.is_none() && !has_attempts {
        return None;
    }

    let mut wrap = div()
        .id("pm-task-decision-wrap")
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    if let Some(req) = req {
        let task_session_id = detail.task.session_id.clone();
        let is_send = req.request_type == "send";
        let is_send_check = req.request_type == "send_check";
        let is_choice = req.request_type == "result" && !req.options.is_empty();
        let is_approval = req.request_type == "result" && req.options.is_empty();
        let badge_label = if is_send {
            lang.text("발송 별도 승인", "Separate send approval")
        } else if is_send_check {
            lang.text("발송 확인", "Confirm delivery")
        } else {
            lang.text("결과 확인", "Review")
        };

        let mut card = div()
            .id(SharedString::from(format!(
                "pm-task-decision-{}",
                detail.task.id
            )))
            .w_full()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.lift))
            .border_1()
            .border_color(if is_send || is_send_check {
                palette.tint_border(palette.needs)
            } else {
                rgba(palette.line)
            })
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(req.title.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_send || is_send_check {
                                rgb(palette.needs)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child(badge_label),
                    ),
            );

        let enabled = can_respond && !busy && task_session_id.is_some();
        if is_send || is_send_check {
            let send_content = req.send_content();
            let has_send_content = send_content.is_some();
            if let Some(send) = send_content {
                let recipients_text = if send.recipients.is_empty() {
                    send.account_label.clone()
                } else {
                    send.recipients.join(", ")
                };
                let mut kv = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .text_size(px(type_scale::XS2))
                    .child(div().text_color(rgb(palette.fg2)).child(format!(
                        "{}: {} ({})",
                        lang.text("보내는 계정", "Account"),
                        send.account_label,
                        send.kind
                    )))
                    .child(div().text_color(rgb(palette.fg2)).child(format!(
                        "{}: {recipients_text}",
                        lang.text("받는 곳", "Recipients")
                    )));
                if let Some(subject) = send.subject.as_deref() {
                    kv = kv.child(
                        div()
                            .text_color(rgb(palette.fg2))
                            .child(format!("{}: {subject}", lang.text("제목", "Subject"))),
                    );
                }
                card = card.child(kv).child(
                    div()
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s1))
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg))
                        .child(send.body),
                );
            } else {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.failed))
                        .child(lang.text(
                            "발송 대상과 본문을 확인하지 못해 승인할 수 없어요.",
                            "Cannot approve without recipient and body details.",
                        )),
                );
            }
            let send_ready = enabled && has_send_content;
            if is_send {
                let tid = detail.task.id.clone();
                let rid = req.id.clone();
                let sid = task_session_id.clone().unwrap_or_default();
                let on_ok = Arc::clone(&callbacks.on_respond);
                let on_no = Arc::clone(&callbacks.on_respond);
                let tid2 = tid.clone();
                let rid2 = rid.clone();
                let sid2 = sid.clone();
                card = card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S2U))
                        .child(action_button(
                            "pm-send-approve-btn",
                            lang.text("발송 승인", "Approve send"),
                            true,
                            send_ready,
                            palette,
                            move |window, cx| {
                                on_ok(
                                    tid.clone(),
                                    sid.clone(),
                                    rid.clone(),
                                    RuntimeResponse::Approval {
                                        decision: ApprovalDecision::AllowOnce,
                                        message: None,
                                        decided_by: None,
                                    },
                                    window,
                                    cx,
                                );
                            },
                        ))
                        .child(action_button(
                            "pm-send-deny-btn",
                            lang.text("거절", "Deny"),
                            false,
                            enabled,
                            palette,
                            move |window, cx| {
                                on_no(
                                    tid2.clone(),
                                    sid2.clone(),
                                    rid2.clone(),
                                    RuntimeResponse::Approval {
                                        decision: ApprovalDecision::Deny,
                                        message: None,
                                        decided_by: None,
                                    },
                                    window,
                                    cx,
                                );
                            },
                        )),
                );
            } else {
                let mut row = div().flex().flex_wrap().gap(px(space::S2U));
                for (choice_id, choice_label, primary) in [
                    ("sent", lang.text("보내졌어요", "Sent"), true),
                    (
                        "not_sent",
                        lang.text("보내지지 않았어요", "Not sent"),
                        false,
                    ),
                ] {
                    let tid = detail.task.id.clone();
                    let rid = req.id.clone();
                    let sid = task_session_id.clone().unwrap_or_default();
                    let on_pick = Arc::clone(&callbacks.on_respond);
                    row = row.child(action_button(
                        SharedString::from(format!("pm-send-check-{choice_id}")),
                        choice_label,
                        primary,
                        send_ready,
                        palette,
                        move |window, cx| {
                            let answers = BTreeMap::from([(
                                "choice".to_string(),
                                vec![choice_id.to_string()],
                            )]);
                            on_pick(
                                tid.clone(),
                                sid.clone(),
                                rid.clone(),
                                RuntimeResponse::Answer { answers },
                                window,
                                cx,
                            );
                        },
                    ));
                }
                card = card.child(row);
            }
        } else if is_choice || (req.request_type == "question" && !req.options.is_empty()) {
            let answer_key = if req.request_type == "question" {
                "answer"
            } else {
                "choice"
            };
            if let Some(summary) = req
                .content
                .get("summary")
                .or_else(|| req.content.get("context"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(summary.to_string()),
                );
            }
            let mut opts = div().flex().flex_wrap().gap(px(space::S2U));
            for opt in &req.options {
                let tid = detail.task.id.clone();
                let rid = req.id.clone();
                let sid = task_session_id.clone().unwrap_or_default();
                let opt_id = opt.id.clone();
                let key_str = answer_key.to_string();
                let on_pick = Arc::clone(&callbacks.on_respond);
                opts = opts.child(action_button(
                    SharedString::from(format!("pm-task-opt-{}", opt.id)),
                    opt.title.clone(),
                    false,
                    enabled,
                    palette,
                    move |window, cx| {
                        let answers = BTreeMap::from([(key_str.clone(), vec![opt_id.clone()])]);
                        on_pick(
                            tid.clone(),
                            sid.clone(),
                            rid.clone(),
                            RuntimeResponse::Answer { answers },
                            window,
                            cx,
                        );
                    },
                ));
            }
            card = card.child(opts);
        } else if req.request_type == "question" {
            if let Some(context) = req
                .content
                .get("context")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(context.to_string()),
                );
            }
            card = card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "아래 입력창에서 질문에 답해 주세요.",
                        "Reply in the composer below.",
                    )),
            );
        } else if is_approval {
            if let Some(body) = req
                .content
                .get("content")
                .or_else(|| req.content.get("summary"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                card = card.child(
                    div()
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s1))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg))
                        .child(body.to_string()),
                );
            }
            let tid = detail.task.id.clone();
            let rid = req.id.clone();
            let sid = task_session_id.clone().unwrap_or_default();
            let tid2 = tid.clone();
            let rid2 = rid.clone();
            let sid2 = sid.clone();
            let on_ok = Arc::clone(&callbacks.on_respond);
            let on_no = Arc::clone(&callbacks.on_respond);
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(action_button(
                        "pm-result-approve-btn",
                        lang.text("승인", "Approve"),
                        true,
                        enabled,
                        palette,
                        move |window, cx| {
                            on_ok(
                                tid.clone(),
                                sid.clone(),
                                rid.clone(),
                                RuntimeResponse::Approval {
                                    decision: ApprovalDecision::AllowOnce,
                                    message: None,
                                    decided_by: None,
                                },
                                window,
                                cx,
                            );
                        },
                    ))
                    .child(action_button(
                        "pm-result-deny-btn",
                        lang.text("거절", "Deny"),
                        false,
                        enabled,
                        palette,
                        move |window, cx| {
                            on_no(
                                tid2.clone(),
                                sid2.clone(),
                                rid2.clone(),
                                RuntimeResponse::Approval {
                                    decision: ApprovalDecision::Deny,
                                    message: None,
                                    decided_by: None,
                                },
                                window,
                                cx,
                            );
                        },
                    )),
            );
        }

        wrap = wrap.child(card);
    }

    if has_attempts {
        wrap = wrap.child(render_past_attempts(
            &detail.task.id,
            &detail.attempts,
            lang,
            palette,
            callbacks.on_open_attempt,
        ));
    }

    Some(wrap)
}

fn render_past_attempts(
    task_id: &str,
    attempts: &[WorkTaskAttempt],
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_open_attempt: Arc<dyn Fn(String, String, &mut Window, &mut App) + 'static>,
) -> Div {
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .pt(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(lang.text("지난 시도", "Past attempts")),
        );
    for attempt in attempts {
        let (label, tone) = status_meta(&attempt.status, attempt.reason.as_deref(), lang);
        let sid_opt = attempt.session_id.clone();
        let tid = task_id.to_string();
        let on_open = Arc::clone(&on_open_attempt);
        col = col.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .py(px(space::S1U))
                .border_b_1()
                .border_color(rgba(palette.line))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(tone_color(tone, palette))
                        .child(format!(
                            "{}{} · {label}",
                            attempt.attempt,
                            lang.text("번째", " try")
                        )),
                )
                .when_some(sid_opt, |row, sid| {
                    row.child(
                        div()
                            .id(SharedString::from(format!(
                                "pm-attempt-open-{}-{}",
                                task_id, attempt.attempt
                            )))
                            .cursor_pointer()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .on_click(move |_, window, cx| {
                                on_open(tid.clone(), sid.clone(), window, cx)
                            })
                            .child(lang.text("읽기 전용 열기", "Open read-only")),
                    )
                }),
        );
    }
    col
}

fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, fg) = if primary {
        crate::theme::primary_action_style(palette, enabled)
    } else if enabled {
        (rgb(palette.s2), rgb(palette.fg))
    } else {
        (rgb(palette.s1), rgb(palette.text_disabled))
    };
    div()
        .id(id.into())
        .h(px(crate::theme::component_size::CONTROL_SM))
        .px(px(space::S3U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .bg(bg)
        .text_size(px(type_scale::UI))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_click(move |_, window, cx| on_click(window, cx))
        })
        .child(label.into())
}

pub fn render_pm_work_task_mobile_pill(
    count: usize,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3U))
        .pt(px(space::S1_5U))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("pm-work-tasks-mobile-trigger")
                .cursor_pointer()
                .h(px(crate::theme::component_size::CONTROL_MD))
                .px(px(space::S3_5U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.lift))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .on_click(move |_, window, cx| on_open(window, cx))
                .child(format!("{} {count}", lang.text("작업", "Tasks"))),
        )
}

pub fn render_pm_work_task_sheet_overlay(
    panel: Stateful<Div>,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_close: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
) -> Stateful<Div> {
    let on_bg = Arc::clone(&on_close);
    let on_btn = Arc::clone(&on_close);
    div()
        .id("pm-work-tasks-sheet-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(palette.scrim))
        .flex()
        .justify_end()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| on_bg(window, cx))
        .child(
            div()
                .id("pm-work-tasks-sheet-panel")
                .w(px(nara_layout::OVERVIEW_CARD_WIDTH_PX))
                .h_full()
                .bg(rgb(palette.surface_card))
                .border_l_1()
                .border_color(rgba(palette.line))
                .p(px(space::S3U))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .overflow_y_scroll()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div().w_full().flex().items_center().justify_end().child(
                        div()
                            .id("pm-work-tasks-sheet-close")
                            .cursor_pointer()
                            .h(px(crate::theme::component_size::CONTROL_SM))
                            .px(px(space::S2U))
                            .rounded(px(radius::SM))
                            .flex()
                            .items_center()
                            .hover(|s| s.bg(rgba(palette.hov)))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .on_click(move |_, window, cx| on_btn(window, cx))
                            .child(lang.text("닫기", "Close")),
                    ),
                )
                .child(panel),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{
        CAPABILITIES_SCHEMA, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    };
    use serde_json::{Value, json};

    const FIXTURE: &str =
        include_str!("../../../../../design/fixtures/pm-work-tasks/responses.json");

    fn fixture_doc() -> Value {
        serde_json::from_str(FIXTURE).expect("fixture json")
    }

    fn available_caps() -> Capabilities {
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::SessionsPmWorkTasks.id().to_string(),
                CapabilityState::Available,
            )]),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        }
    }

    #[test]
    fn guards_stale_wrong_pm_wrong_project_and_connection_switch() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list parse");

        let mut state = PmWorkTasksUiState::default();
        let (c1, p1, seq1) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        let (_, _, seq2) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(!state.accept_list(c1, &p1, seq1, Ok(list.clone()), false));

        let mut wrong_pm = list.clone();
        wrong_pm.session_id = "other-pm".to_string();
        assert!(state.accept_list(c1, &p1, seq2, Ok(wrong_pm), false));
        assert!(state.list.is_none());

        let (_, _, seq3) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        let mut wrong_proj = list.clone();
        wrong_proj.project_id = "other-project".to_string();
        assert!(state.accept_list(c1, &p1, seq3, Ok(wrong_proj), false));
        assert!(state.list.is_none());

        let (_, _, seq4) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c1, &p1, seq4, Ok(list.clone()), true));
        assert_eq!(state.unread_pm_answer_count(), 0);

        let mut bumped = list.clone();
        bumped.pm.answer_count = 3;
        bumped.revision = "fedcba9876543210".to_string();
        let (_, _, seq5) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        assert!(state.accept_list(c1, &p1, seq5, Ok(bumped), false));
        assert_eq!(state.unread_pm_answer_count(), 3);
        state.mark_pm_answers_seen();
        assert_eq!(state.unread_pm_answer_count(), 0);

        state.on_connection_change(2);
        assert!(state.list.is_none());
        assert_eq!(state.unread_pm_answer_count(), 0);
        assert!(!state.accept_list(c1, &p1, seq5, Ok(list), false));
    }

    #[test]
    fn past_attempt_offline_readonly_and_missing_send_fields_block_actions() {
        let doc = fixture_doc();
        let detail: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["sendOpen"].clone()).expect("send detail");
        let retried: WorkTaskDetailResponse =
            serde_json::from_value(doc["details"]["retriedDone"].clone()).expect("retried detail");
        let caps = available_caps();

        let mut state = PmWorkTasksUiState::default();
        state.detail = Some(("slice-copy-3".to_string(), retried));
        assert!(state.is_past_attempt_session("session-copy-1"));
        assert!(!state.is_past_attempt_session("session-copy-3"));
        assert!(!state.can_mutate(Some(&caps), true, false, false, Some("session-copy-1")));
        assert!(state.can_mutate(Some(&caps), true, false, false, Some("session-copy-3")));
        assert!(!state.can_mutate(Some(&caps), false, false, false, Some("session-copy-3")));

        let disabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::SessionsPmWorkTasks.id().to_string(),
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::Disabled,
                },
            )]),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        };
        assert!(!state.can_mutate(
            Some(&disabled_caps),
            true,
            false,
            false,
            Some("session-copy-3")
        ));

        let send_req = detail.request.clone().expect("send req");
        assert!(state.can_send_task_decision(
            Some(&caps),
            true,
            false,
            false,
            Some("session-mail"),
            Some("session-mail"),
            &send_req,
        ));
        assert!(!state.can_send_task_decision(
            Some(&caps),
            true,
            false,
            false,
            Some("other-session"),
            Some("session-mail"),
            &send_req,
        ));

        let mut missing_body = send_req.clone();
        missing_body
            .content
            .as_object_mut()
            .expect("obj")
            .remove("body");
        assert!(!state.can_send_task_decision(
            Some(&caps),
            true,
            false,
            false,
            Some("session-mail"),
            Some("session-mail"),
            &missing_body,
        ));

        state.device_read_only = true;
        assert!(!state.can_mutate(Some(&caps), true, false, false, Some("session-copy-3")));
    }

    #[test]
    fn ws_event_filter_checks_connection_pm_project_and_revision() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list parse");
        let mut state = PmWorkTasksUiState::default();
        let (c, p, seq) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        state.accept_list(c, &p, seq, Ok(list), false);

        let same_rev = WorkTasksRealtimeEvent {
            action: "updated".to_string(),
            project_id: "project-1".to_string(),
            session_id: "session-pm".to_string(),
            revision: "0123456789abcdef".to_string(),
            at: "2026-12-23T05:00:00Z".to_string(),
        };
        assert!(!state.should_refresh_for_ws_event(c, &same_rev));

        let next_rev = WorkTasksRealtimeEvent {
            revision: "9999999999999999".to_string(),
            ..same_rev.clone()
        };
        assert!(state.should_refresh_for_ws_event(c, &next_rev));
        assert!(!state.should_refresh_for_ws_event(c + 1, &next_rev));

        let other_pm = WorkTasksRealtimeEvent {
            session_id: "other-pm".to_string(),
            ..next_rev.clone()
        };
        assert!(!state.should_refresh_for_ws_event(c, &other_pm));

        let other_project = WorkTasksRealtimeEvent {
            project_id: "other-project".to_string(),
            ..next_rev
        };
        assert!(!state.should_refresh_for_ws_event(c, &other_project));
    }

    #[test]
    fn unknown_server_status_and_reason_render_needs_review() {
        assert_eq!(
            status_meta("mystery_status", None, NaraDisplayLang::Ko),
            ("확인 필요", StatusTone::Needs)
        );
        assert_eq!(
            status_meta("running", Some("mystery_reason"), NaraDisplayLang::Ko),
            ("확인 필요", StatusTone::Needs)
        );
        assert_eq!(
            status_meta("done", None, NaraDisplayLang::Ko),
            ("완료", StatusTone::Done)
        );
        assert_eq!(
            format_elapsed_short(Some(120_000), NaraDisplayLang::Ko),
            Some("2분".to_string())
        );
        assert_eq!(format_elapsed_short(None, NaraDisplayLang::Ko), None);
    }

    #[test]
    fn filter_counts_and_past_attempt_sidebar_classification() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list parse");
        let mut state = PmWorkTasksUiState::default();
        let (c, p, seq) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        state.accept_list(c, &p, seq, Ok(list), false);
        assert_eq!(state.filter_counts(), (6, 5, 0));
        state.filter = PmWorkTaskFilter::NeedsReview;
        assert_eq!(state.filtered_tasks().len(), 5);
        state.filter = PmWorkTaskFilter::Running;
        assert_eq!(state.filtered_tasks().len(), 0);
        assert!(is_work_task_purpose("work_task"));
        assert!(!is_work_task_purpose("chat"));
        let err = PmWorkTaskActionError::from_desk_error(
            &DeskError::HttpStatus {
                status: 503,
                message:
                    json!({ "error": { "code": "capability_unavailable", "message": "disabled" } })
                        .to_string(),
            },
            NaraDisplayLang::Ko,
        );
        assert_eq!(err.code.as_deref(), Some("capability_unavailable"));
        assert!(!err.should_refresh);
    }
}
