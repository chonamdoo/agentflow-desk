use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::inbox::InboxItem;
use desk_protocol::state::DeskState;
use desk_protocol::types::{CapabilityState, CapabilityUnavailableReason, Snapshot};
use gpui::{
    App, Context, Div, FocusHandle, InteractiveElement, MouseButton, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px, rgba,
};

use crate::backend::ResumeFailure;
use crate::diff_pane::InspectorTab;
use crate::inbox_pane::WorkRequestPlace;
use crate::selectable_text::SharedChatTextSelection;
use crate::swarm_batches::SwarmBatchPresentation;
use crate::theme::{ThemePalette, radius, space, work_panel_layout};
use crate::thread_pane::slash_commands::{
    SPLIT_NOT_SUPPORTED_KO, SPLIT_PM_ONLY_KO, SPLIT_TURNED_OFF_KO,
};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};
use crate::todo_list::TodoList;
use crate::ui_components::render_modal_scrim;
use crate::work_archive::{
    ArchiveAction, ArchiveCard, ArchiveFlow, ArchiveHandler, ArchiveTarget, render_archive_card,
};
use crate::work_board::{
    PM_WORK_TASKS_CAPABILITY, WorkBoardRequest, WorkBoardState, WorkTask, board_owner, epoch_ms,
    pm_work_tasks_available,
};
use crate::work_panel::{
    WorkAction, WorkHeaderActions, WorkPanelEvent, WorkPanelView, render_brief_bar,
    render_work_header,
};
use crate::work_request::{WorkRequestLoad, WorkRequestState, is_work_request_id};
use crate::work_request_card::{WorkRequestAction, WorkRequestHandler, WorkRequestView};
use crate::{CenterMode, DeleteConfirmBackendAction, DeskApp};

#[derive(Default)]
pub(crate) struct WorkHost {
    board: WorkBoardState,
    owners: HashMap<String, String>,
    worktree_branches: Vec<(String, String)>,
    run_prs: Vec<(String, i64)>,
    resuming: Option<String>,
    resume_error: Option<(String, String)>,
    narrow: bool,
    folded_list_open: bool,
    folded_list_height: f32,
    requests: WorkRequestState,
    requests_height: f32,
    request_focus: HashMap<String, (FocusHandle, FocusHandle)>,
    request_selection: SharedChatTextSelection,
    archive: ArchiveFlow,
}

fn latest_todo(items: &[ThreadItemView]) -> Option<Arc<TodoList>> {
    items.iter().rev().find_map(|item| match &item.role_kind {
        ThreadRoleKind::TodoList(list) => Some(Arc::clone(list)),
        _ => None,
    })
}

pub(crate) fn work_request_places(state: &DeskState) -> HashMap<String, WorkRequestPlace> {
    let Some(snapshot) = &state.snapshot else {
        return HashMap::new();
    };
    let place = |item: &InboxItem| WorkRequestPlace {
        project: snapshot
            .projects
            .iter()
            .find(|project| item.project_id.as_deref() == Some(project.id.as_str()))
            .map(|project| project.name.clone())
            .unwrap_or_default(),
        task: snapshot
            .sessions
            .iter()
            .find(|session| item.session_id.as_deref() == Some(session.id.as_str()))
            .and_then(|session| session.title.clone())
            .unwrap_or_default(),
        asked_ms: epoch_ms(&item.created_at),
    };
    state
        .inbox
        .iter()
        .filter(|item| is_work_request_id(&item.id))
        .map(|item| (item.id.clone(), place(item)))
        .collect()
}

fn epoch_ms_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

fn plan_card_needs_a_person(batch: &SwarmBatchPresentation) -> bool {
    batch.is_proposed
        || batch.unknown_count > 0
        || !batch.bulk_retry_refs.is_empty()
        || batch
            .slices
            .iter()
            .any(|slice| !slice.linked_questions.is_empty())
}

impl DeskApp {
    pub(crate) fn work_tasks_enabled(&self) -> bool {
        pm_work_tasks_available(self.capabilities.as_ref())
    }

    fn split_disabled_reason(&self) -> Option<&'static str> {
        let state = self
            .capabilities
            .as_ref()
            .and_then(|caps| caps.items.get(PM_WORK_TASKS_CAPABILITY));
        let in_other_session = self
            .active_session_id
            .as_ref()
            .is_some_and(|session| self.work.owners.get(session) != Some(session));
        match state {
            Some(CapabilityState::Available) if in_other_session => Some(SPLIT_PM_ONLY_KO),
            Some(CapabilityState::Available) => None,
            Some(CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            }) => Some(SPLIT_TURNED_OFF_KO),
            _ => Some(SPLIT_NOT_SUPPORTED_KO),
        }
    }

    pub(crate) fn index_work_sessions(&mut self, snapshot: &Snapshot) {
        let viewed = self
            .active_session_id
            .as_ref()
            .and_then(|session| self.work.owners.remove_entry(session));
        self.work.owners = viewed
            .into_iter()
            .chain(
                snapshot
                    .sessions
                    .iter()
                    .filter_map(|session| Some((session.id.clone(), board_owner(session)?))),
            )
            .collect();
        self.work.worktree_branches = snapshot
            .sessions
            .iter()
            .filter(|session| session.archived_at.is_none() && session.worktree_path.is_some())
            .filter_map(|session| Some((session.id.clone(), session.branch.clone()?)))
            .collect();
        self.work.run_prs = snapshot
            .af
            .iter()
            .flat_map(|af| &af.projects)
            .flat_map(|project| project.pr_rows())
            .filter_map(|row| Some((row.run?, i64::try_from(row.number?).ok()?)))
            .collect();
    }

    pub(crate) fn note_work_owner(
        &mut self,
        session: &str,
        owner: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(owner) = owner {
            self.work.owners.insert(session.to_string(), owner);
        }
        self.sync_work_board(cx);
    }

    pub(crate) fn sync_work_board(&mut self, cx: &mut Context<Self>) {
        let owner = self
            .active_session_id
            .as_ref()
            .filter(|_| self.work_tasks_enabled())
            .and_then(|session| self.work.owners.get(session).cloned());
        let request = self.work.board.select(owner);
        self.request_work_board(request);
        self.sync_work_requests(cx);
        self.work
            .board
            .mark_viewing(self.active_session_id.as_deref());
        self.push_work_view(cx);
    }

    pub(crate) fn refresh_work_board(&mut self) {
        let request = self.work.board.refresh();
        self.request_work_board(request);
    }

    fn request_work_board(&self, request: Option<WorkBoardRequest>) {
        if let Some(request) = request {
            self.backend.load_work_tasks(request);
        }
    }

    pub(crate) fn on_work_tasks_updated(
        &mut self,
        event: &desk_protocol::work_tasks::WorkTasksUpdated,
    ) {
        let request = self.work.board.on_event(&event.session_id, &event.revision);
        self.request_work_board(request);
    }

    pub(crate) fn apply_work_board(
        &mut self,
        request: &WorkBoardRequest,
        result: Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        let viewing = self.active_session_id.clone();
        if !self.work.board.apply(request, result, viewing.as_deref()) {
            return;
        }
        self.sync_work_requests(cx);
        if self.has_started_work() {
            self.swarm_batches_state.clear_success_notice();
        }
        if self.diff_manual_override.is_none()
            && !self.right_panel.diff_open
            && self.has_started_work()
        {
            self.right_panel.set_diff_open(true);
            self.hydrate_diff_if_needed(cx);
        }
        self.push_work_view(cx);
        cx.notify();
    }

    fn sync_work_requests(&mut self, cx: &mut Context<Self>) {
        let board = self.work.board.board().cloned();
        for load in self.work.requests.sync(board.as_deref()) {
            self.backend.load_work_request(load);
        }
        let open = &self.work.requests;
        self.work
            .request_focus
            .retain(|id, _| open.cards().iter().any(|card| card.request_id() == id));
        for card in open.cards() {
            self.work
                .request_focus
                .entry(card.request_id().to_string())
                .or_insert_with(|| (cx.focus_handle(), cx.focus_handle()));
        }
    }

    pub(crate) fn finish_work_request_load(
        &mut self,
        load: &WorkRequestLoad,
        result: Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        if self.work.requests.loaded(load, result) {
            cx.notify();
        }
    }

    pub(crate) fn finish_work_answer(
        &mut self,
        request_id: &str,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.work.requests.finish(request_id, result);
        self.refresh_work_board();
        cx.notify();
    }

    pub(crate) fn act_on_work_request(
        &mut self,
        request_id: &str,
        action: WorkRequestAction,
        cx: &mut Context<Self>,
    ) {
        let requests = &mut self.work.requests;
        let answer = match action {
            WorkRequestAction::Answer(answer) => requests.begin(request_id, answer),
            WorkRequestAction::SendTyped => requests.begin_typed(request_id),
            WorkRequestAction::Write(writing) => {
                requests.write(request_id, writing);
                None
            }
            WorkRequestAction::Type(typed) => {
                requests.type_text(request_id, typed);
                None
            }
            WorkRequestAction::Reload => {
                if let Some(load) = requests.reload(request_id) {
                    self.backend.load_work_request(load);
                }
                None
            }
            WorkRequestAction::OpenInBrowser(draft_id) => {
                match requests.write_draft_page(request_id, &draft_id) {
                    Some(page) => cx.open_with_system(&page),
                    None => requests.fail(
                        request_id,
                        "브라우저에서 열지 못했어요. 잠시 뒤 다시 해 주세요.".to_string(),
                    ),
                }
                None
            }
        };
        if let Some((session_id, answer)) = answer {
            self.backend.answer_work_request(
                session_id,
                request_id.to_string(),
                answer.into_response(),
            );
        }
        cx.notify();
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn work_requests(&self) -> &WorkRequestState {
        &self.work.requests
    }

    pub(crate) fn work_card_answers(&self, inbox_id: &str) -> bool {
        self.work_tasks_enabled() && is_work_request_id(inbox_id)
    }

    fn render_work_requests(
        &self,
        viewing: &str,
        in_pm_conversation: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        self.work.request_selection.borrow_mut().begin_frame();
        let app = cx.entity();
        let on_action: WorkRequestHandler = Arc::new(move |request_id, action, cx| {
            app.update(cx, |this, cx| {
                this.act_on_work_request(request_id, action, cx)
            });
        });
        let cards: Vec<_> = self
            .work
            .requests
            .cards()
            .iter()
            .enumerate()
            .filter(|(_, card)| in_pm_conversation || card.session_id.as_deref() == Some(viewing))
            .filter_map(|(index, card)| {
                let (text_focus, input_focus) =
                    self.work.request_focus.get(card.request_id())?.clone();
                let view = WorkRequestView {
                    selection: self.work.request_selection.clone(),
                    text_focus,
                    input_focus,
                    shows_task: in_pm_conversation,
                    index,
                    on_action: Arc::clone(&on_action),
                };
                Some(view.render(card, palette))
            })
            .collect();
        (!cards.is_empty()).then(|| {
            div()
                .id("work-requests")
                .w_full()
                .max_h(px(self.work.requests_height))
                .my(px(space::S2U))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .children(cards),
                )
        })
    }

    pub(crate) fn finish_work_resume(
        &mut self,
        task_id: String,
        result: Result<(), ResumeFailure>,
        cx: &mut Context<Self>,
    ) {
        if self.work.resuming.as_deref() == Some(task_id.as_str()) {
            self.work.resuming = None;
        }
        self.work.resume_error = None;
        match result {
            Ok(()) => {}
            Err(ResumeFailure::NothingToResume(notice)) => {
                self.action_notice = Some((notice.to_string(), false));
            }
            Err(ResumeFailure::Refused(reason)) => {
                self.work.resume_error = Some((task_id, reason.to_string()));
            }
        }
        self.refresh_work_board();
        cx.notify();
    }

    pub(crate) fn archive_card_open(&self) -> bool {
        self.work.archive.card().is_some()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn archive_card(&self) -> Option<&ArchiveCard> {
        self.work.archive.card()
    }

    pub(crate) fn close_archive_card(&mut self, cx: &mut Context<Self>) {
        self.work.archive.close();
        self.schedule_workspace_focus();
        cx.notify();
    }

    pub(crate) fn finish_archive_choice(&mut self, id: &str) {
        if self.work.archive.archived(id) {
            self.pending_delete_confirm_focus = true;
        }
    }

    pub(crate) fn refuse_archive_choice(&mut self, id: &str) {
        self.work.archive.refused(id);
    }

    pub(crate) fn ask_about_unfinished_work(
        &mut self,
        target: ArchiveTarget,
        tasks: Vec<WorkTask>,
    ) {
        self.work.archive.ask(target, tasks);
        self.pending_delete_confirm_focus = true;
    }

    pub(crate) fn act_on_archive_card(&mut self, action: ArchiveAction, cx: &mut Context<Self>) {
        match action {
            ArchiveAction::Choose(choice) => {
                let action = match self.work.archive.choose(choice) {
                    Some(ArchiveTarget::Conversation {
                        project_id,
                        session_id,
                    }) => DeleteConfirmBackendAction::ArchiveSession {
                        project_id,
                        session_id,
                        unfinished: Some(choice),
                    },
                    Some(ArchiveTarget::Project {
                        project_id,
                        is_af_managed,
                    }) => DeleteConfirmBackendAction::RemoveProject {
                        project_id,
                        is_af_managed,
                        stop_work: true,
                    },
                    None => return,
                };
                self.run_delete_action(action, cx);
            }
            ArchiveAction::Close => self.close_archive_card(cx),
            ArchiveAction::OpenArchive => {
                if let Some(ArchiveCard::Done {
                    archive_of: Some(project_id),
                    ..
                }) = self.work.archive.close()
                {
                    self.open_archive_of(project_id, cx);
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn render_archive_modal(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let card = self.work.archive.card()?;
        let app = cx.entity();
        let on_action: ArchiveHandler = Arc::new(move |action, cx| {
            app.update(cx, |this, cx| this.act_on_archive_card(action, cx));
        });
        Some(render_modal_scrim(
            palette,
            render_archive_card(
                card,
                epoch_ms_now(),
                &self.delete_confirm_focus_handle,
                palette,
                &on_action,
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        ))
    }

    fn has_started_work(&self) -> bool {
        self.work
            .board
            .board()
            .is_some_and(|board| board.is_started())
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn work_board(&self) -> Option<&Arc<crate::work_board::WorkBoard>> {
        self.work.board.board()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn unread_pm_answers(&self) -> u64 {
        self.work.board.unread()
    }

    pub(crate) fn needs_review_count(&self) -> usize {
        self.work.board.board().map_or(0, |board| {
            board.count(crate::work_board::WorkState::NeedsReview)
        })
    }

    pub(crate) fn resume_viewed_work(&mut self, cx: &mut Context<Self>) {
        let viewed = self.active_session_id.as_deref().and_then(|viewing| {
            let board = self.work.board.board()?;
            let task = board.task_for_session(viewing)?;
            Some((board.session_id.clone(), task.id.clone()))
        });
        let Some((owner, task_id)) = viewed else {
            return;
        };
        if self.work.resuming.as_ref() == Some(&task_id) {
            return;
        }
        self.work.resuming = Some(task_id.clone());
        self.work.resume_error = None;
        self.backend.resume_work_task(owner, task_id);
        cx.notify();
    }

    pub(crate) fn auto_open_weight(&self, changed_files: usize) -> usize {
        if self.work_tasks_enabled() {
            usize::from(self.has_started_work())
        } else {
            changed_files
        }
    }

    pub(crate) fn stays_on_work_board(&self, next_session: &str) -> bool {
        let owner = self.work.board.owner();
        owner.is_some() && self.work.owners.get(next_session).map(String::as_str) == owner
    }

    pub(crate) fn push_work_view(&mut self, cx: &mut Context<Self>) {
        let view = self.work_tasks_enabled().then(|| WorkPanelView {
            board: self.work.board.board().cloned(),
            viewing: self.active_session_id.clone().unwrap_or_default(),
            unread: self.work.board.unread(),
            todo: latest_todo(&self.thread_pane.read(cx).items),
            error: self.work.board.error().map(str::to_string),
            now_ms: epoch_ms_now(),
            registry: Arc::new(self.provider_registry.clone()),
            run_prs: self.work.run_prs.clone(),
            worktree_branches: self.work.worktree_branches.clone(),
        });
        let in_work_session = view.as_ref().is_some_and(|view| {
            view.board
                .as_ref()
                .is_some_and(|board| board.task_for_session(&view.viewing).is_some())
        });
        let split_disabled_reason = self.split_disabled_reason();
        self.thread_pane.update(cx, |pane, cx| {
            pane.set_in_work_session(in_work_session, cx);
            pane.set_split_disabled_reason(split_disabled_reason, cx);
        });
        self.diff_pane
            .update(cx, |pane, cx| pane.set_work_view(view, cx));
    }

    pub(crate) fn on_work_panel_event(&mut self, event: &WorkPanelEvent, cx: &mut Context<Self>) {
        match event {
            WorkPanelEvent::OpenSession(session) => self.select_session(session.clone(), cx),
            WorkPanelEvent::ShowChanges(session) => {
                if self.active_session_id.as_deref() != Some(session.as_str()) {
                    self.select_session(session.clone(), cx);
                }
                self.diff_pane
                    .update(cx, |pane, cx| pane.set_tab(InspectorTab::Changes, cx));
                self.right_panel.set_diff_open(true);
                self.hydrate_diff_if_needed(cx);
                cx.notify();
            }
            WorkPanelEvent::MergePr(_) => {}
        }
    }

    pub(crate) fn set_work_window(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        self.work.folded_list_height = height * work_panel_layout::FOLDED_LIST_SHARE;
        self.work.requests_height = (height - work_panel_layout::AROUND_REQUESTS_HEIGHT)
            .max(work_panel_layout::REQUESTS_MIN_HEIGHT);
        self.work.narrow =
            self.work_tasks_enabled() && width < work_panel_layout::SIDE_PANEL_MIN_WINDOW;
        let narrow = self.work.narrow;
        self.diff_pane
            .update(cx, |pane, cx| pane.set_work_tab_hidden(narrow, cx));
    }

    pub(crate) fn work_panel_folded(&self, cx: &App) -> bool {
        self.work.narrow && self.diff_pane.read(cx).active_tab == InspectorTab::Work
    }

    pub(crate) fn folded_work_list_visible(&self, cx: &App) -> bool {
        self.work.folded_list_open && self.work_panel_folded(cx) && self.shows_work_cards()
    }

    pub(crate) fn toggle_folded_work_list(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.work_panel_folded(cx) {
            return false;
        }
        if self.shows_work_cards() {
            self.work.folded_list_open = !self.work.folded_list_open;
            cx.notify();
            return true;
        }
        self.unfold_to_changes(cx);
        self.right_panel.set_diff_open(false);
        false
    }

    pub(crate) fn unfold_to_changes(&mut self, cx: &mut Context<Self>) {
        if self.work_panel_folded(cx) {
            self.diff_pane
                .update(cx, |pane, cx| pane.set_tab(InspectorTab::Changes, cx));
        }
    }

    fn shows_work_cards(&self) -> bool {
        self.center_mode == CenterMode::Project
            && self.work_tasks_enabled()
            && self.has_started_work()
            && self.active_session_id.as_deref().is_some_and(|viewing| {
                self.work.board.board().is_some_and(|board| {
                    board.session_id == viewing || board.task_for_session(viewing).is_some()
                })
            })
    }

    pub(crate) fn right_panel_visible(&self, cx: &App) -> bool {
        if self.work_panel_folded(cx) {
            return self.folded_work_list_visible(cx);
        }
        self.right_panel.diff_open && self.right_panel.image_preview.is_none()
    }

    fn work_panel_visible(&self, cx: &App) -> bool {
        self.diff_pane.read(cx).active_tab == InspectorTab::Work && self.right_panel_visible(cx)
    }

    fn open_folded_work_list(&mut self, cx: &mut Context<Self>) {
        let close = self.folded_work_list_visible(cx);
        self.diff_pane
            .update(cx, |pane, cx| pane.set_tab(InspectorTab::Work, cx));
        self.work.folded_list_open = !close;
        cx.notify();
    }

    pub(crate) fn open_work_panel(&mut self, cx: &mut Context<Self>) {
        self.right_panel.close_image_preview();
        if self.work.narrow {
            self.open_folded_work_list(cx);
            return;
        }
        self.right_panel.set_diff_open(true);
        self.diff_manual_override = Some(true);
        self.diff_pane
            .update(cx, |pane, cx| pane.set_tab(InspectorTab::Work, cx));
        self.hydrate_diff_if_needed(cx);
        cx.notify();
    }

    pub(crate) fn retain_plan_cards(&self, batches: &mut Vec<SwarmBatchPresentation>) {
        if let Some(board) = self.work.board.board() {
            let in_pm_conversation =
                self.active_session_id.as_deref() == Some(board.session_id.as_str());
            batches.retain(|batch| in_pm_conversation && plan_card_needs_a_person(batch));
        }
    }

    pub(crate) fn render_work_cards(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.shows_work_cards() {
            return None;
        }
        let board = self.work.board.board()?;
        let viewing = self.active_session_id.as_deref()?;
        let app = cx.entity();
        let frame = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S4U))
            .pt(px(space::S3U));
        let list_open = self.folded_work_list_visible(cx);
        let folded_list = list_open.then(|| {
            div()
                .w_full()
                .h(px(self.work.folded_list_height))
                .mt(px(space::S2U))
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(px(radius::XL))
                .border_1()
                .border_color(rgba(palette.line))
                .child(self.diff_pane.read(cx).work_panel.clone())
        });
        let in_pm_conversation = viewing == board.session_id;
        let requests = (!list_open)
            .then(|| self.render_work_requests(viewing, in_pm_conversation, palette, cx))
            .flatten();
        if in_pm_conversation {
            let fold = self.work.narrow.then_some(list_open);
            return Some(
                frame
                    .child(render_brief_bar(board, fold, palette, move |_, cx| {
                        app.update(cx, |this, cx| this.open_work_panel(cx));
                    }))
                    .children(folded_list)
                    .children(requests),
            );
        }
        let task = board.task_for_session(viewing)?;
        let error = self
            .work
            .resume_error
            .as_ref()
            .filter(|(task_id, _)| *task_id == task.id)
            .map(|(_, message)| message.as_str());
        let busy = self.work.resuming.as_deref() == Some(task.id.as_str());
        let back_to = board.session_id.clone();
        let back_app = app.clone();
        let pm_row_visible = self.work_panel_visible(cx);
        let header = render_work_header(
            task,
            &self.provider_registry,
            self.work.board.unread(),
            busy,
            error,
            palette,
            WorkHeaderActions {
                on_back: (!pm_row_visible).then(|| {
                    Box::new(move |_: &mut Window, cx: &mut App| {
                        back_app.update(cx, |this, cx| this.select_session(back_to.clone(), cx));
                    }) as WorkAction
                }),
                on_resume: Box::new(move |_, cx| {
                    app.update(cx, |this, cx| this.resume_viewed_work(cx));
                }),
            },
        );
        Some(frame.child(header).children(folded_list).children(requests))
    }
}
