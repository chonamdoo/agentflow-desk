use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use desk_protocol::todo_items::TodoChange;
use desk_protocol::transcript::SessionWorkItem;
use desk_protocol::types::Snapshot;
use gpui::{App, Context};

use crate::DeskApp;
use crate::thread_pane::{ThreadItemView, ThreadRoleKind, can_interrupt_session};
use crate::todo_list::TodoList;
use crate::todo_section::{TodoEvent, TodoView};

const NOT_CONNECTED_KO: &str = "서버와 연결이 끊겼어요. 다시 연결된 뒤 눌러 주세요.";

#[derive(Default)]
pub(crate) struct TodoHost {
    running: HashSet<String>,
    saving: HashMap<u64, String>,
    changes: ChangeLog,
}

#[derive(Default)]
struct ChangeLog {
    session: String,
    read_for: Vec<SessionWorkItem>,
    request: u64,
    loaded: Vec<TodoChange>,
    error: Option<String>,
}

impl ChangeLog {
    fn next_request(&mut self, session: &str, items: &[SessionWorkItem]) -> Option<u64> {
        if self.session != session {
            self.loaded.clear();
            self.error = None;
        } else if self.read_for == items {
            return None;
        }
        self.session = session.to_string();
        self.read_for = items.to_vec();
        self.request += 1;
        (!items.is_empty()).then_some(self.request)
    }

    fn finish(&mut self, request: u64, result: Result<Vec<TodoChange>, String>) -> bool {
        if self.request != request {
            return false;
        }
        match result {
            Ok(changes) => {
                self.loaded = changes;
                self.error = None;
            }
            Err(message) => self.error = Some(message),
        }
        true
    }
}

fn latest_plan(items: &[ThreadItemView]) -> Option<Arc<TodoList>> {
    items.iter().rev().find_map(|item| match &item.role_kind {
        ThreadRoleKind::TodoList(list) => Some(Arc::clone(list)),
        _ => None,
    })
}

impl TodoHost {
    pub(crate) fn index_sessions(&mut self, snapshot: &Snapshot) {
        self.running = snapshot
            .sessions
            .iter()
            .filter(|session| {
                can_interrupt_session(&format!("{:?}", session.status).to_lowercase())
            })
            .map(|session| session.id.clone())
            .collect();
    }
}

impl DeskApp {
    pub(crate) fn todo_view(&mut self, cx: &App) -> TodoView {
        let session = self.active_session_id.clone().unwrap_or_default();
        let pane = self.thread_pane.read(cx);
        if session.is_empty() || pane.session_id.as_deref() != Some(session.as_str()) {
            return TodoView {
                session,
                ..Default::default()
            };
        }
        let items = pane.visible_work_items().to_vec();
        let host = &mut self.work.todo;
        if let Some(request) = host.changes.next_request(&session, &items) {
            self.backend
                .load_work_item_changes(session.clone(), request);
        }
        TodoView {
            plan: latest_plan(&pane.items),
            changes: host.changes.loaded.clone(),
            changes_error: host.changes.error.clone(),
            read_only: pane.is_session_archived(),
            running: host.running.contains(&session),
            session,
            items,
        }
    }

    pub(crate) fn on_todo_event(&mut self, event: &TodoEvent, cx: &mut Context<Self>) {
        let (session, request) = match event {
            TodoEvent::Add { session, todo } => (
                session,
                self.backend.add_work_item(session.clone(), todo.clone()),
            ),
            TodoEvent::Move {
                session,
                item,
                to,
                proof,
            } => (
                session,
                self.backend.transition_work_item(
                    session.clone(),
                    item.clone(),
                    to.status().to_string(),
                    proof.clone(),
                ),
            ),
            TodoEvent::Continue => {
                self.thread_pane
                    .update(cx, |pane, cx| pane.write_unfinished_work_items(cx));
                self.pending_thread_focus = true;
                cx.notify();
                return;
            }
            TodoEvent::ReloadChanges => {
                self.work.todo.changes = ChangeLog {
                    request: self.work.todo.changes.request,
                    ..Default::default()
                };
                self.push_work_view(cx);
                return;
            }
        };
        match request {
            Some(request) => {
                self.work.todo.saving.insert(request, session.clone());
            }
            None => self.finish_todo(session, Err(NOT_CONNECTED_KO.to_string()), cx),
        }
    }

    fn finish_todo(&self, session: &str, result: Result<(), String>, cx: &mut Context<Self>) {
        let panel = self.diff_pane.read(cx).work_panel.clone();
        let todo = panel.read(cx).todo.clone();
        todo.update(cx, |todo, cx| todo.finish(session, result, cx));
    }

    pub(crate) fn finish_todo_request(
        &mut self,
        request: u64,
        error: Option<&String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.work.todo.saving.remove(&request) else {
            return false;
        };
        let result = error.map_or(Ok(()), |message| Err(message.clone()));
        self.finish_todo(&session, result, cx);
        true
    }

    pub(crate) fn finish_todo_changes(
        &mut self,
        request: u64,
        result: Result<Vec<TodoChange>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.work.todo.changes.finish(request, result) {
            self.push_work_view(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn items(status: &str) -> Vec<SessionWorkItem> {
        vec![
            serde_json::from_value(json!({
                "id": "wi", "sessionId": "s", "originTurnSeq": 1, "title": "t", "status": status
            }))
            .expect("work item"),
        ]
    }

    fn change(title: &str) -> TodoChange {
        TodoChange {
            work_item_id: "wi".into(),
            action: "created".into(),
            to_status: None,
            title: title.into(),
        }
    }

    #[test]
    fn the_newest_list_an_ai_wrote_is_used_whoever_wrote_it() {
        let row = |text: &str| {
            let list = TodoList::from_item(
                &json!({
                    "kind": "todo_list", "status": "in_progress", "provider": "someone-new",
                    "todos": [{"text": text, "status": "a-new-state"}]
                }),
                false,
            )
            .expect("list");
            ThreadItemView {
                id: text.into(),
                badge: list.title(),
                body: list.plain_text(),
                role_kind: ThreadRoleKind::TodoList(Arc::new(list)),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            }
        };
        assert_eq!(latest_plan(&[]), None);
        let plan = latest_plan(&[row("먼저"), row("나중")]).expect("plan");
        assert_eq!(plan.entries[0].text, "나중");
        assert_eq!(plan.title(), "할 일 0/1");
    }

    #[test]
    fn changes_are_read_again_only_when_the_list_or_the_conversation_changed() {
        let mut log = ChangeLog::default();
        let first = log.next_request("s-1", &items("open"));
        assert!(first.is_some());
        assert_eq!(log.next_request("s-1", &items("open")), None);
        let second = log.next_request("s-1", &items("blocked"));
        assert!(second > first);
        assert!(log.next_request("s-2", &items("blocked")) > second);
        assert_eq!(log.next_request("s-3", &[]), None);
    }

    #[test]
    fn a_late_answer_for_another_conversation_is_not_shown() {
        let mut log = ChangeLog::default();
        let old = log.next_request("s-1", &items("open")).expect("request");
        let new = log.next_request("s-2", &items("open")).expect("request");
        assert!(!log.finish(old, Ok(vec![change("다른 대화")])));
        assert!(log.loaded.is_empty());
        assert!(log.finish(new, Ok(vec![change("이 대화")])));
        assert_eq!(log.loaded, [change("이 대화")]);
        let again = log.next_request("s-2", &items("blocked")).expect("request");
        assert!(log.finish(again, Err("못 읽음".into())));
        assert_eq!(log.error.as_deref(), Some("못 읽음"));
        log.next_request("s-3", &[]);
        assert!(log.loaded.is_empty() && log.error.is_none());
    }
}
