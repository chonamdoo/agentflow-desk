use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use desk_protocol::DeskClient;
use gpui::{Context, Div, InteractiveElement, MouseButton};

use crate::backend::{BackendController, BackendMsg};
use crate::theme::ThemePalette;
use crate::ui_components::render_modal_scrim;
use crate::work_archive::{
    AnsweredQuestion, ArchiveAction, ArchiveCard, ArchiveHandler, ArchiveTarget, UnfinishedWork,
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
) {
    let Ok(answer) = client.session_work_tasks(session).await else {
        return;
    };
    let tasks = WorkBoard::from_wire(&answer).map_or_else(Vec::new, |board| board.tasks);
    for mut task in tasks.into_iter().filter(WorkTask::is_left_open) {
        task.parent_archived = archived;
        found.push(task);
    }
}

async fn read_unfinished_work(
    client: &DeskClient,
    target: &ArchiveTarget,
    conversations: &[String],
    found: &mut Vec<WorkTask>,
) {
    for session in conversations {
        read_conversation(client, session, false, found).await;
    }
    let ArchiveTarget::Project { project_id, .. } = target else {
        return;
    };
    let mut pages = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = client
            .archived_sessions_page(project_id, cursor.as_deref())
            .await;
        let Ok((sessions, next)) = page else {
            return;
        };
        for session in sessions.iter().filter(|session| session.role == PM_ROLE) {
            read_conversation(client, &session.id, true, found).await;
        }
        cursor = next.filter(|next| pages.insert(next.clone()));
        if cursor.is_none() {
            return;
        }
    }
}

impl BackendController {
    fn find_unfinished_work(&self, target: ArchiveTarget, conversations: Vec<String>) {
        let client = self.current_desk_client();
        let generation = self.connection_generation();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let mut tasks = Vec::new();
            if let Some(client) = client {
                let reading = read_unfinished_work(&client, &target, &conversations, &mut tasks);
                let _ = tokio::time::timeout(READ_LIMIT, reading).await;
            }
            let _ = tx
                .send(BackendMsg::UnfinishedWorkFound {
                    target,
                    generation,
                    tasks,
                })
                .await;
        });
    }
}

fn may_hold_work(
    target: &ArchiveTarget,
    open_board: Option<&WorkBoard>,
    conversations: &[(String, String)],
) -> bool {
    let ArchiveTarget::Conversation { session_id, .. } = target else {
        return true;
    };
    match open_board.filter(|board| board.session_id == *session_id) {
        Some(board) => board.tasks.iter().any(WorkTask::is_left_open),
        None => conversations
            .iter()
            .any(|(_, session)| session == session_id),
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
    pub(crate) fn archive_card(&self) -> Option<&ArchiveCard> {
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

    pub(crate) fn asks_about_work_first(&mut self, action: &DeleteConfirmBackendAction) -> bool {
        let Some(target) = target_of(action).filter(|_| self.work_tasks_enabled()) else {
            return false;
        };
        if !may_hold_work(&target, self.work.board.board(), &self.work.conversations) {
            return false;
        }
        if self.work.archive.start_reading(&target) {
            let conversations = self.work_conversations(&target);
            self.backend.find_unfinished_work(target, conversations);
        }
        true
    }

    pub(crate) fn finish_reading_work(
        &mut self,
        target: ArchiveTarget,
        generation: u64,
        tasks: Vec<WorkTask>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.backend.connection_generation() {
            if self.work.archive.stop_reading(&target) {
                let notice = "서버 연결이 바뀌어서 그대로 뒀어요. 다시 눌러 주세요.";
                self.action_notice = Some((notice.to_string(), true));
                cx.notify();
            }
            return;
        }
        match self.work.archive.found(target, tasks) {
            Some(target) => self.run_delete_action(leaving(target, false), cx),
            None => self.show_archive_card(cx),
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
                if let Some(ArchiveCard::Done {
                    archive_of: Some(project_id),
                    ..
                }) = self.work.archive.close()
                {
                    self.open_archive_of(project_id, cx);
                }
                self.show_archive_card(cx);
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

    async fn read(target: ArchiveTarget, conversations: &[&str]) -> (Vec<(String, bool)>, String) {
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
                let (status, body) = match answer(path) {
                    Some(body) => (200, body.to_string()),
                    None => (404, json!({"error": {"code": "not_found"}}).to_string()),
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
        read_unfinished_work(&client, &target, &conversations, &mut found).await;
        server.abort();
        let found = found
            .into_iter()
            .map(|task| (task.id, task.parent_archived))
            .collect();
        let asked = asked.lock().expect("asked").clone();
        (found, asked)
    }

    #[tokio::test]
    async fn a_conversation_counts_only_its_own_open_work() {
        let target = ArchiveTarget::Conversation {
            project_id: "p-1".into(),
            session_id: "open".into(),
        };
        let (found, asked) = read(target.clone(), &["open"]).await;
        assert_eq!(found, [("going".to_string(), false)]);
        assert!(!asked.contains("archived"), "{asked}");
        let (unreadable, _) = read(target, &["gone"]).await;
        assert!(unreadable.is_empty(), "an unreadable list asks nothing");
    }

    #[tokio::test]
    async fn a_project_counts_the_work_of_its_archived_conversations_too() {
        let target = ArchiveTarget::Project {
            project_id: "p-1".into(),
            is_af_managed: false,
        };
        let (found, asked) = read(target, &["gone", "open"]).await;
        assert_eq!(
            found,
            [
                ("going".to_string(), false),
                ("asking".to_string(), true),
                ("queued".to_string(), true)
            ]
        );
        assert!(!asked.contains("helper"), "{asked}");
    }

    #[test]
    fn a_conversation_that_cannot_hold_work_leaves_at_once() {
        let conversation = |session: &str| ArchiveTarget::Conversation {
            project_id: "p-1".into(),
            session_id: session.into(),
        };
        let board = |tasks: &[(&str, &str, Value)]| {
            WorkBoard::from_wire(&work("open", tasks)).expect("a board")
        };
        let known = [("p-1".to_string(), "open".to_string())];
        let quiet = board(&[
            ("finished", "done", Value::Null),
            ("held", "paused", json!("user")),
        ]);
        let busy = board(&[("going", "running", Value::Null)]);
        assert!(!may_hold_work(&conversation("helper"), Some(&busy), &known));
        assert!(!may_hold_work(&conversation("open"), Some(&quiet), &known));
        assert!(may_hold_work(&conversation("open"), Some(&busy), &known));
        assert!(may_hold_work(&conversation("open"), None, &known));
        let project = ArchiveTarget::Project {
            project_id: "p-1".into(),
            is_af_managed: false,
        };
        assert!(may_hold_work(&project, Some(&quiet), &[]));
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
