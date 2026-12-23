use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use desk_protocol::{DeskClient, DeskError};
use gpui::{Context, Div, InteractiveElement, MouseButton};

use crate::backend::{BackendController, BackendMsg};
use crate::theme::ThemePalette;
use crate::ui_components::render_modal_scrim;
use crate::work_archive::{
    AnsweredQuestion, ArchiveAction, ArchiveHandler, ArchiveTarget, LeftWork, UnfinishedWork,
    render_archive_card,
};
use crate::work_board::{PM_ROLE, WorkBoard, WorkTask};
use crate::work_host::epoch_ms_now;
use crate::{DeleteConfirmBackendAction, DeskApp};

const READ_LIMIT: Duration = Duration::from_secs(3);

async fn read_conversation(
    client: &DeskClient,
    session: &str,
    archived: bool,
    found: &mut Vec<WorkTask>,
) -> bool {
    let answer = match client.session_work_tasks(session).await {
        Ok(answer) => answer,
        Err(err) => return matches!(err, DeskError::HttpStatus { status: 404, .. }),
    };
    let Some(board) = WorkBoard::from_wire(&answer) else {
        return false;
    };
    for mut task in board.tasks.into_iter().filter(WorkTask::is_left_open) {
        task.parent_archived = archived;
        found.push(task);
    }
    true
}

async fn read_unfinished_work(
    client: &DeskClient,
    target: &ArchiveTarget,
    conversations: &[String],
    found: &mut Vec<WorkTask>,
) -> bool {
    let mut all_read = true;
    for session in conversations {
        all_read &= read_conversation(client, session, false, found).await;
    }
    let ArchiveTarget::Project { project_id, .. } = target else {
        return all_read;
    };
    let mut pages = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = client
            .archived_sessions_page(project_id, cursor.as_deref())
            .await;
        let Ok((sessions, next)) = page else {
            return false;
        };
        for session in sessions.iter().filter(|session| session.role == PM_ROLE) {
            all_read &= read_conversation(client, &session.id, true, found).await;
        }
        cursor = next.filter(|next| pages.insert(next.clone()));
        if cursor.is_none() {
            return all_read;
        }
    }
}

impl BackendController {
    fn find_unfinished_work(&self, target: ArchiveTarget, conversations: Vec<String>) {
        let client = self.current_desk_client();
        let generation = self.connection_generation();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let mut left = LeftWork::default();
            if let Some(client) = client {
                let reading =
                    read_unfinished_work(&client, &target, &conversations, &mut left.tasks);
                left.all_read = tokio::time::timeout(READ_LIMIT, reading)
                    .await
                    .unwrap_or(false);
            }
            let _ = tx
                .send(BackendMsg::UnfinishedWorkFound {
                    target,
                    generation,
                    left,
                })
                .await;
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KnownWork {
    Nothing,
    Unfinished,
    NotRead,
}

fn known_work(
    session_id: &str,
    open_board: Option<&WorkBoard>,
    conversations: &[(String, String)],
) -> KnownWork {
    match open_board.filter(|board| board.session_id == session_id) {
        Some(board) if board.tasks.iter().any(WorkTask::is_left_open) => KnownWork::Unfinished,
        None if conversations
            .iter()
            .any(|(_, session)| session == session_id) =>
        {
            KnownWork::NotRead
        }
        Some(_) | None => KnownWork::Nothing,
    }
}

fn leaving(target: ArchiveTarget, stop_work: bool) -> DeleteConfirmBackendAction {
    match target {
        ArchiveTarget::Conversation {
            project_id,
            session_id,
        } => DeleteConfirmBackendAction::ArchiveSession {
            project_id,
            session_id,
            stop_work,
        },
        ArchiveTarget::Project {
            project_id,
            is_af_managed,
        } => DeleteConfirmBackendAction::RemoveProject {
            project_id,
            is_af_managed,
            stop_work,
        },
    }
}

fn target_of(action: &DeleteConfirmBackendAction) -> Option<ArchiveTarget> {
    match action {
        DeleteConfirmBackendAction::ArchiveSession {
            project_id,
            session_id,
            ..
        } => Some(ArchiveTarget::Conversation {
            project_id: project_id.clone(),
            session_id: session_id.clone(),
        }),
        DeleteConfirmBackendAction::RemoveProject {
            project_id,
            is_af_managed,
            ..
        } => Some(ArchiveTarget::Project {
            project_id: project_id.clone(),
            is_af_managed: *is_af_managed,
        }),
        DeleteConfirmBackendAction::DeleteBot { .. } => None,
    }
}

impl DeskApp {
    pub(crate) fn archive_card_open(&self) -> bool {
        self.work.archive.card().is_some()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn archive_card(&self) -> Option<&crate::work_archive::ArchiveCard> {
        self.work.archive.card()
    }

    fn work_conversations(&self, target: &ArchiveTarget) -> Vec<String> {
        match target {
            ArchiveTarget::Conversation { session_id, .. } => vec![session_id.clone()],
            ArchiveTarget::Project { project_id, .. } => self
                .work
                .conversations
                .iter()
                .filter(|(project, _)| project == project_id)
                .map(|(_, session)| session.clone())
                .collect(),
        }
    }

    pub(crate) fn asks_about_work_first(
        &mut self,
        action: &DeleteConfirmBackendAction,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = target_of(action).filter(|_| self.work_tasks_enabled()) else {
            return false;
        };
        let mut leaves_now = None;
        if let ArchiveTarget::Conversation {
            project_id,
            session_id,
        } = &target
        {
            let open_board = self.work.board.board().map(Arc::as_ref);
            match known_work(session_id, open_board, &self.work.conversations) {
                KnownWork::Nothing => return false,
                KnownWork::Unfinished => {}
                KnownWork::NotRead => leaves_now = Some((project_id.clone(), session_id.clone())),
            }
        }
        if self.work.archive.start_reading(&target) {
            let conversations = self.work_conversations(&target);
            self.backend.find_unfinished_work(target, conversations);
            if let Some((project_id, session_id)) = leaves_now {
                self.hide_archiving_session(&project_id, &session_id, cx);
            }
        }
        true
    }

    fn show_again(&mut self, target: &ArchiveTarget, cx: &mut Context<Self>) {
        let ArchiveTarget::Conversation { session_id, .. } = target else {
            return;
        };
        if self.pending_archiving_session_ids.remove(session_id) {
            let rollback = self.pending_archiving_session_snapshots.remove(session_id);
            self.bring_back_session(session_id, rollback, cx);
        }
    }

    pub(crate) fn finish_reading_work(
        &mut self,
        target: ArchiveTarget,
        generation: u64,
        left: LeftWork,
        cx: &mut Context<Self>,
    ) {
        if generation != self.backend.connection_generation() {
            if self.work.archive.stop_reading(&target) {
                self.show_again(&target, cx);
                let notice = "서버 연결이 바뀌어서 그대로 뒀어요. 다시 눌러 주세요.";
                self.action_notice = Some((notice.to_string(), true));
                cx.notify();
            }
            return;
        }
        let asked = self
            .work
            .archive
            .is_reading(&target)
            .then(|| target.clone());
        match self.work.archive.found(target, left) {
            Some(target) => self.run_delete_action(leaving(target, false), cx),
            None => {
                if let Some(target) = asked {
                    self.show_again(&target, cx);
                }
                self.show_archive_card(cx);
            }
        }
    }

    fn show_archive_card(&mut self, cx: &mut Context<Self>) {
        self.pending_delete_confirm_focus |= self.archive_card_open();
        cx.notify();
    }

    pub(crate) fn close_archive_card(&mut self, cx: &mut Context<Self>) {
        self.work.archive.close();
        self.leave_archive_card(cx);
    }

    fn leave_archive_card(&mut self, cx: &mut Context<Self>) {
        if self.archive_card_open() {
            self.show_archive_card(cx);
        } else if let Some(project_id) = self.work.archive.archive_to_open() {
            if !self.open_archive_of(project_id, cx) {
                let notice = "열린 창을 닫은 뒤 프로젝트의 보관함을 열어 주세요.";
                self.action_notice = Some((notice.to_string(), false));
            }
            cx.notify();
        } else {
            self.schedule_workspace_focus();
            cx.notify();
        }
    }

    pub(crate) fn finish_archive_choice(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.work.archive.archived(id) {
            self.show_archive_card(cx);
        }
    }

    pub(crate) fn refuse_archive_choice(&mut self, id: &str) -> Option<AnsweredQuestion> {
        self.work.archive.refused(id)
    }

    pub(crate) fn force_project_removal(&mut self, cx: &mut Context<Self>) {
        let Some(blocked) = self
            .project_delete_blocker
            .as_mut()
            .filter(|blocked| !blocked.retrying)
        else {
            return;
        };
        blocked.retrying = true;
        let project_id = blocked.project_id.clone();
        let is_af_managed = blocked.is_af_managed;
        let stop_work = self.work.archive.answer_again(blocked.answered.clone());
        self.pending_removing_project_id = Some(project_id.clone());
        self.backend
            .remove_project_with_force(project_id, is_af_managed, stop_work);
        cx.notify();
    }

    pub(crate) fn ask_about_work_that_goes_on(
        &mut self,
        id: &str,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.work.archive.not_stopped(id, count) {
            let conversations = self.work_conversations(&target);
            self.backend.find_unfinished_work(target, conversations);
            self.show_archive_card(cx);
        }
    }

    pub(crate) fn act_on_archive_card(&mut self, action: ArchiveAction, cx: &mut Context<Self>) {
        match action {
            ArchiveAction::Choose(choice) => {
                if let Some(target) = self.work.archive.choose(choice) {
                    let stop_work = choice == UnfinishedWork::Stop;
                    self.run_delete_action(leaving(target, stop_work), cx);
                    self.show_archive_card(cx);
                }
            }
            ArchiveAction::Close => self.close_archive_card(cx),
            ArchiveAction::OpenArchive => {
                self.work.archive.open_archive();
                self.leave_archive_card(cx);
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
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use desk_protocol::DeskConfig;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn work(session: &str, tasks: &[(&str, &str, Value)]) -> Value {
        let tasks: Vec<_> = tasks
            .iter()
            .map(|(id, status, reason)| {
                json!({"id": id, "title": id, "status": status, "reason": reason,
                    "provider": "someone-new"})
            })
            .collect();
        json!({"schema": "desk-work-tasks/1", "sessionId": session, "tasks": tasks})
    }

    fn archived(id: &str, role: &str) -> Value {
        json!({"id": id, "projectId": "p-1", "role": role, "status": "archived",
            "archivedAt": "2026-12-23T00:00:00Z", "title": id})
    }

    fn answer(path: &str) -> Option<Value> {
        let first_page = "/api/projects/p-1/sessions/archived";
        Some(match path {
            "/api/sessions/open/work-tasks" => work(
                "open",
                &[
                    ("going", "running", Value::Null),
                    ("finished", "done", Value::Null),
                    ("held", "paused", json!("user")),
                ],
            ),
            "/api/sessions/old/work-tasks" => {
                work("old", &[("asking", "needs_review", json!("question"))])
            }
            "/api/sessions/older/work-tasks" => {
                work("older", &[("queued", "waiting", json!("slot"))])
            }
            path if path.starts_with(first_page) && path.contains("cursor=") => {
                json!({"sessions": [archived("older", "pm")], "nextCursor": "again"})
            }
            path if path.starts_with(first_page) => json!({
                "sessions": [archived("old", "pm"), archived("helper", "agent")],
                "nextCursor": "again"
            }),
            _ => return None,
        })
    }

    async fn read(
        target: ArchiveTarget,
        conversations: &[&str],
    ) -> (Vec<(String, bool)>, bool, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("address");
        let asked = Arc::new(Mutex::new(String::new()));
        let asked_there = Arc::clone(&asked);
        let server = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let size = stream.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..size]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default();
                asked_there.lock().expect("asked").push_str(path);
                let status = if path.contains("/broken/") { 500 } else { 404 };
                let (status, body) = match answer(path) {
                    Some(body) => (200, body.to_string()),
                    None => (status, json!({"error": {"code": "none"}}).to_string()),
                };
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len(),
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        let config = DeskConfig::new(format!("http://{addr}"), "test-token").expect("config");
        let client = DeskClient::new(config).expect("client");
        let conversations: Vec<_> = conversations.iter().map(ToString::to_string).collect();
        let mut found = Vec::new();
        let all_read = read_unfinished_work(&client, &target, &conversations, &mut found).await;
        server.abort();
        let found = found
            .into_iter()
            .map(|task| (task.id, task.parent_archived))
            .collect();
        let asked = asked.lock().expect("asked").clone();
        (found, all_read, asked)
    }

    #[tokio::test]
    async fn a_conversation_counts_only_its_own_open_work() {
        let target = ArchiveTarget::Conversation {
            project_id: "p-1".into(),
            session_id: "open".into(),
        };
        let (found, all_read, asked) = read(target.clone(), &["open"]).await;
        assert_eq!(found, [("going".to_string(), false)]);
        assert!(all_read);
        assert!(!asked.contains("archived"), "{asked}");
        let (without_work, all_read, _) = read(target.clone(), &["gone"]).await;
        assert!(without_work.is_empty() && all_read);
        let (unreadable, all_read, _) = read(target, &["broken"]).await;
        assert!(unreadable.is_empty() && !all_read);
    }

    #[tokio::test]
    async fn a_list_that_could_not_be_read_makes_the_count_a_minimum() {
        let target = ArchiveTarget::Project {
            project_id: "p-1".into(),
            is_af_managed: false,
        };
        let (found, all_read, _) = read(target, &["broken", "open"]).await;
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(!all_read);
        let unlisted = ArchiveTarget::Project {
            project_id: "p-2".into(),
            is_af_managed: false,
        };
        let (found, all_read, _) = read(unlisted, &["open"]).await;
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(!all_read, "archived conversations were not read");
    }

    #[tokio::test]
    async fn a_project_counts_the_work_of_its_archived_conversations_too() {
        let target = ArchiveTarget::Project {
            project_id: "p-1".into(),
            is_af_managed: false,
        };
        let (found, all_read, asked) = read(target, &["gone", "open"]).await;
        assert_eq!(
            found,
            [
                ("going".to_string(), false),
                ("asking".to_string(), true),
                ("queued".to_string(), true)
            ]
        );
        assert!(all_read);
        assert!(!asked.contains("helper"), "{asked}");
    }

    #[test]
    fn only_unfinished_work_on_the_open_board_keeps_a_conversation_in_place() {
        let board = |tasks: &[(&str, &str, Value)]| {
            WorkBoard::from_wire(&work("open", tasks)).expect("a board")
        };
        let known = [("p-1".to_string(), "open".to_string())];
        let quiet = board(&[
            ("finished", "done", Value::Null),
            ("held", "paused", json!("user")),
        ]);
        let busy = board(&[("going", "running", Value::Null)]);
        for (session, open_board, wanted) in [
            ("helper", Some(&busy), KnownWork::Nothing),
            ("open", Some(&quiet), KnownWork::Nothing),
            ("open", Some(&busy), KnownWork::Unfinished),
            ("open", None, KnownWork::NotRead),
        ] {
            assert_eq!(known_work(session, open_board, &known), wanted, "{session}");
        }
        let other = [("p-1".to_string(), "other".to_string())];
        assert_eq!(known_work("other", Some(&busy), &other), KnownWork::NotRead);
    }

    #[test]
    fn an_answer_goes_back_to_the_same_target() {
        for action in [
            DeleteConfirmBackendAction::ArchiveSession {
                project_id: "p-1".into(),
                session_id: "pm".into(),
                stop_work: true,
            },
            DeleteConfirmBackendAction::RemoveProject {
                project_id: "p-1".into(),
                is_af_managed: true,
                stop_work: true,
            },
        ] {
            let target = target_of(&action).expect("a target");
            assert_eq!(leaving(target, true), action);
        }
        let bot = DeleteConfirmBackendAction::DeleteBot {
            bot_id: "bot".into(),
        };
        assert_eq!(target_of(&bot), None);
    }
}
