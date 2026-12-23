use desk_protocol::{Session, Snapshot};
use gpui::Context;

use crate::backend::{BackendMsg, ConnectionMode};
use crate::{CenterMode, DeskApp, ProjectOverview};

pub(crate) struct StartConversation {
    pub(crate) opening: bool,
    newest_first: Vec<String>,
    auto_opened: Option<Place>,
}

#[derive(Debug, PartialEq, Eq)]
struct Place {
    project_id: Option<String>,
    session_id: Option<String>,
}

impl StartConversation {
    pub(crate) fn new(bench_enabled: bool) -> Self {
        Self {
            opening: !bench_enabled,
            newest_first: Vec::new(),
            auto_opened: None,
        }
    }

    fn still_shows_auto_opened(&self, now: &Place) -> bool {
        self.auto_opened.as_ref() == Some(now)
    }

    pub(crate) fn first_screen(bench_enabled: bool) -> CenterMode {
        if bench_enabled {
            CenterMode::Home
        } else {
            CenterMode::WorkspaceEmpty
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkspaceEmptyState {
    Opening,
    WaitingForServer,
    NoProjects,
    PickProject,
}

pub(crate) fn workspace_empty_subtitle(state: WorkspaceEmptyState) -> &'static str {
    match state {
        WorkspaceEmptyState::Opening => "마지막 대화를 여는 중이에요.",
        WorkspaceEmptyState::WaitingForServer => "서버에 연결하면 마지막 대화를 열어요.",
        WorkspaceEmptyState::NoProjects => "시작하려면 프로젝트를 추가하세요.",
        WorkspaceEmptyState::PickProject => "시작하려면 사이드바에서 프로젝트를 선택하세요.",
    }
}

fn newest_first(sessions: &[Session]) -> Vec<String> {
    let mut sessions: Vec<&Session> = sessions.iter().collect();
    sessions.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.created_at.cmp(&a.created_at))
    });
    sessions
        .into_iter()
        .map(|session| session.id.clone())
        .collect()
}

fn last_project_conversation(
    projects: &[ProjectOverview],
    newest_first: &[String],
) -> Option<String> {
    newest_first
        .iter()
        .find(|id| {
            projects
                .iter()
                .any(|project| project.primary_session_id.as_ref() == Some(*id))
        })
        .cloned()
}

impl DeskApp {
    pub(crate) fn remember_newest_conversations(&mut self, snapshot: Option<&Snapshot>) {
        self.start_conversation.newest_first =
            snapshot.map_or_else(Vec::new, |snap| newest_first(&snap.sessions));
    }

    fn open_place(&self) -> Place {
        Place {
            project_id: self.active_project_id.clone(),
            session_id: self.active_session_id.clone(),
        }
    }

    pub(crate) fn reopen_after_moving_to(&mut self, next: &ConnectionMode) {
        self.start_conversation.opening |= !self.bench_enabled
            && self.connection_mode.remote_destination() != next.remote_destination();
    }

    pub(crate) fn shows_auto_opened_conversation(&self) -> bool {
        self.center_mode == CenterMode::Project
            && self
                .start_conversation
                .still_shows_auto_opened(&self.open_place())
    }

    pub(crate) fn workspace_empty_state(&self) -> WorkspaceEmptyState {
        if self.start_conversation.opening {
            if self.server_error.is_some() {
                WorkspaceEmptyState::WaitingForServer
            } else {
                WorkspaceEmptyState::Opening
            }
        } else if self.projects.is_empty() {
            WorkspaceEmptyState::NoProjects
        } else {
            WorkspaceEmptyState::PickProject
        }
    }

    pub(crate) fn open_last_conversation(&mut self, cx: &mut Context<Self>) {
        if self.start_conversation.opening {
            self.center_mode = CenterMode::WorkspaceEmpty;
            self.last_workspace_mode = CenterMode::WorkspaceEmpty;
            self.sync_sidebar_selection(cx);
            cx.notify();
            return;
        }
        let session_slot = self.session_slot.clone();
        let last = last_project_conversation(&self.projects, &self.start_conversation.newest_first);
        if let Some(sid) = last {
            self.select_session(sid, cx);
        } else if let Some(pid) = self.projects.first().map(|p| p.id.clone()) {
            self.handle_backend_msg(BackendMsg::SelectProject(pid), &session_slot, cx);
        } else {
            self.enter_workspace_empty(&session_slot, cx);
            cx.notify();
        }
    }

    pub(crate) fn open_startup_conversation(&mut self, ready: bool, cx: &mut Context<Self>) {
        if !ready || !self.start_conversation.opening {
            return;
        }
        self.start_conversation.opening = false;
        let mode = self.center_mode;
        if matches!(mode, CenterMode::Home | CenterMode::Project) {
            return;
        }
        let keeps_focus = mode != CenterMode::WorkspaceEmpty || self.root_modal_open();
        let focus_requested = self.pending_thread_focus;
        let requested = self.args.session_id.clone().filter(|sid| {
            self.active_session_id.as_ref() == Some(sid) && self.sessions_meta.contains_key(sid)
        });
        match requested {
            Some(sid) => self.select_session(sid, cx),
            None => self.open_last_conversation(cx),
        }
        self.start_conversation.auto_opened = Some(self.open_place());
        if mode != CenterMode::WorkspaceEmpty {
            self.center_mode = mode;
            self.sync_sidebar_selection(cx);
        }
        if keeps_focus {
            self.pending_thread_focus = focus_requested;
        } else {
            self.schedule_workspace_focus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_conversation_is_the_newest_visible_conversation_of_any_project() {
        let session = |id: &str, provider: &str, updated_at: &str| -> Session {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "provider": provider,
                "status": "idle",
                "createdAt": "2026-12-01T00:00:00.000Z",
                "updatedAt": updated_at,
            }))
            .expect("session")
        };
        let project = |id: &str, primary: Option<&str>| ProjectOverview {
            id: id.to_string(),
            name: id.to_string(),
            branch: None,
            is_af_managed: false,
            held: false,
            working_count: 0,
            merge_ready_count: 0,
            pending_confirm_count: 0,
            primary_session_id: primary.map(str::to_string),
            tasks: Vec::new(),
        };
        let sessions = [
            session("older", "claude", "2026-12-20T00:00:00.000Z"),
            session(
                "newest",
                "local-llm-added-later",
                "2026-12-22T00:00:00.000Z",
            ),
            session("home", "codex", "2026-12-23T00:00:00.000Z"),
        ];
        let order = newest_first(&sessions);
        let projects = [
            project("p-empty", None),
            project("p-old", Some("older")),
            project("p-new", Some("newest")),
        ];
        assert_eq!(
            last_project_conversation(&projects, &order).as_deref(),
            Some("newest")
        );
        assert_eq!(last_project_conversation(&projects[..1], &order), None);
        assert_eq!(
            last_project_conversation(&projects[..2], &order).as_deref(),
            Some("older"),
            "a conversation that was just archived must not open"
        );
    }

    #[test]
    fn another_empty_project_is_not_the_one_the_app_opened() {
        let draft = |project: &str| Place {
            project_id: Some(project.to_string()),
            session_id: None,
        };
        let mut start = StartConversation::new(false);
        assert!(!start.still_shows_auto_opened(&draft("alpha")));
        start.auto_opened = Some(draft("alpha"));
        assert!(start.still_shows_auto_opened(&draft("alpha")));
        assert!(!start.still_shows_auto_opened(&draft("beta")));
    }
}
