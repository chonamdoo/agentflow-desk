use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{ArchivedSession, DeskError};
use gpui::{
    App, Context, Div, InteractiveElement, MouseButton, ParentElement, StatefulInteractiveElement,
    Styled, div, px, rgb,
};

use super::{DirectoryEntry, GlobalSearchClickHandler, GlobalSearchModal, matching_entries};
use crate::DeskApp;
use crate::backend::{
    BackendController, BackendMsg, UnarchiveQueueState, UnarchiveQueueSummary,
    refresh_connection_snapshot,
};
use crate::reports_pane::local_tz_offset_minutes;
use crate::schedule_pane::local_date_time_from_utc_ms;
use crate::task_pane::normalize_session_title;
use crate::theme::{ThemePalette, space, type_scale};
use crate::ui_components::render_secondary_button;

pub(crate) type RestoreRequest = Rc<dyn Fn(&str, &mut App)>;

pub(super) struct DirectoryRestore {
    request: RestoreRequest,
    refused: HashMap<String, &'static str>,
    restored: Option<String>,
}

impl DirectoryRestore {
    pub(super) fn refusal(&self, id: &str) -> Option<&'static str> {
        self.refused.get(id).copied()
    }

    pub(super) fn restored(&self) -> Option<&str> {
        self.restored.as_deref()
    }
}

impl GlobalSearchModal {
    pub(crate) fn allow_restore(&mut self, request: RestoreRequest, cx: &mut Context<Self>) {
        if let Some(directory) = &mut self.directory {
            directory.restore = Some(DirectoryRestore {
                request,
                refused: HashMap::new(),
                restored: None,
            });
            cx.notify();
        }
    }

    pub(crate) fn restore_entry(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(restore) = self.directory.as_mut().and_then(|d| d.restore.as_mut()) else {
            return;
        };
        if !self.restoring_sessions.insert(id.to_string()) {
            return;
        }
        restore.refused.remove(id);
        restore.restored = None;
        let request = Rc::clone(&restore.request);
        request(id, cx);
        cx.notify();
    }

    pub(crate) fn finish_restore(
        &mut self,
        id: &str,
        result: Result<bool, &'static str>,
        queued: UnarchiveQueueState,
        worktree_removed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.restoring_sessions.remove(id);
        let query = self.query_buffer.text().to_string();
        let Some(directory) = &mut self.directory else {
            return false;
        };
        let Some(restore) = &mut directory.restore else {
            return false;
        };
        let Some(at) = directory.entries.iter().position(|entry| entry.id == id) else {
            return false;
        };
        match result {
            Ok(listed) => {
                let entry = directory.entries.remove(at);
                restore.restored = Some(restored_notice_text(
                    Some(&entry.title),
                    listed,
                    queued,
                    worktree_removed,
                ));
                directory.matches = matching_entries(&directory.entries, &query);
                self.selected_index = self
                    .selected_index
                    .min(directory.matches.len().saturating_sub(1));
            }
            Err(reason) => {
                restore.refused.insert(id.to_string(), reason);
            }
        }
        cx.notify();
        true
    }

    fn open_click(&self, id: &str, cx: &Context<Self>) -> GlobalSearchClickHandler {
        let (modal, id) = (cx.entity(), id.to_string());
        Rc::new(move |window, cx| {
            modal.update(cx, |modal, cx| modal.choose_entry(&id, window, cx));
        })
    }

    fn restore_click(&self, id: &str, cx: &Context<Self>) -> GlobalSearchClickHandler {
        let (modal, id) = (cx.entity(), id.to_string());
        Rc::new(move |_, cx| {
            modal.update(cx, |modal, cx| modal.restore_entry(&id, cx));
        })
    }

    pub(super) fn probe_restore_actions(
        &self,
        clicks: &mut HashMap<&'static str, GlobalSearchClickHandler>,
        cx: &Context<Self>,
    ) {
        clicks.remove("directory-open");
        clicks.remove("directory-restore");
        if let Some(directory) = &self.directory
            && directory.restore.is_some()
            && let Some(entry) = directory.entry(self.selected_index)
        {
            clicks.insert("directory-open", self.open_click(&entry.id, cx));
            clicks.insert("directory-restore", self.restore_click(&entry.id, cx));
        }
    }

    pub(super) fn render_restore_actions(
        &self,
        ix: usize,
        id: &str,
        palette: &'static ThemePalette,
        cx: &Context<Self>,
    ) -> Div {
        let label = if self.restoring_sessions.contains(id) {
            "되돌리는 중…"
        } else {
            "보관 해제"
        };
        let (open, restore) = (self.open_click(id, cx), self.restore_click(id, cx));
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(
                render_secondary_button(("directory-open", ix), "열기", palette)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        open(window, cx);
                    }),
            )
            .child(
                render_secondary_button(("directory-restore", ix), label, palette)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        restore(window, cx);
                    }),
            )
    }
}

pub(super) fn render_restored_note(text: String, palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S4U))
        .py(px(space::S2U))
        .bg(palette.tint_bg(palette.done))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg))
        .child(text)
}

pub(crate) fn archived_entry(archived: ArchivedSession) -> DirectoryEntry {
    let detail = archived_detail(&archived, local_tz_offset_minutes());
    let session = archived.session;
    let title = session
        .title
        .filter(|title| !title.trim().is_empty())
        .unwrap_or(session.purpose);
    DirectoryEntry {
        id: session.id,
        title: if title.trim().is_empty() {
            "대화 세션".into()
        } else {
            normalize_session_title(&title)
        },
        detail,
    }
}

fn archived_detail(archived: &ArchivedSession, tz_offset_minutes: i32) -> String {
    let session = &archived.session;
    let when = session
        .archived_at
        .as_deref()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| {
            let (date, _, _) =
                local_date_time_from_utc_ms(at.timestamp_millis(), tz_offset_minutes);
            format!("{}월 {}일에 보관", date.month, date.day)
        });
    [
        when,
        Some(session.provider.clone()),
        archived
            .worktree_removed()
            .then(|| "작업 폴더는 정리됨".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn refusal_reason(err: &DeskError) -> &'static str {
    match err {
        DeskError::Transport(_) | DeskError::SessionRevoked => {
            "서버에 연결하지 못했어요. 연결을 확인하고 다시 눌러 주세요."
        }
        _ if err.is_read_only_device() => "보기 전용으로 연결돼 있어서 되돌릴 수 없어요.",
        _ => match err.api_error_code().as_deref() {
            Some("worktree_identity_mismatch") => {
                "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요."
            }
            Some("worktree_retiring") => "작업 폴더를 정리하고 있어요. 잠시 뒤에 다시 눌러 주세요.",
            Some("session_not_found") => "이 대화를 찾을 수 없어요. 보관함을 다시 열어 주세요.",
            _ => "되돌리지 못했어요. 잠시 뒤에 다시 눌러 주세요.",
        },
    }
}

pub(crate) fn restored_notice_text(
    title: Option<&str>,
    listed: bool,
    queued: UnarchiveQueueState,
    worktree_removed: bool,
) -> String {
    let head = match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(name) => format!("{name} 대화를 되돌렸어요."),
        None => "대화를 되돌렸어요.".to_string(),
    };
    let place = if listed {
        " 대화 목록에서 열 수 있어요."
    } else {
        ""
    };
    let folder = if worktree_removed {
        " 이미 삭제한 작업 폴더는 복원되지 않아요."
    } else {
        ""
    };
    let tail = match queued {
        UnarchiveQueueState::Unknown => {
            " 대기 중인 메시지 상태를 확인하지 못했어요. 대화에서 직접 확인해 주세요.".to_string()
        }
        UnarchiveQueueState::Loaded(q) if q.held > 0 && q.held >= q.total => format!(
            " 멈춘 말 {}건은 자동 전송되지 않아요. 대화에서 지금 보내거나 지울 수 있어요.",
            q.held
        ),
        UnarchiveQueueState::Loaded(q) if q.held > 0 => format!(
            " 대기 중인 말 {}건 중 멈춘 말 {}건은 자동 전송되지 않아요. 대화에서 지금 보내거나 지울 수 있어요.",
            q.total, q.held
        ),
        UnarchiveQueueState::Loaded(q) if q.total > 0 => format!(
            " 대기 중인 말 {}건은 진행 중인 답이 없어 자동 전송되지 않아요. 대화에서 지금 보내거나 지울 수 있어요.",
            q.total
        ),
        UnarchiveQueueState::Loaded(_) => String::new(),
    };
    format!("{head}{place}{folder}{tail}")
}

fn request_restore(backend: &BackendController, session_id: String) {
    let (client, tx) = backend.scoped_client();
    let Some(client) = client else {
        let _ = tx.try_send(BackendMsg::SessionUnarchived {
            session_id,
            session_title: None,
            worktree_removed: false,
            result: Err("서버에 연결한 뒤 다시 눌러 주세요."),
            queued: UnarchiveQueueState::Loaded(UnarchiveQueueSummary::default()),
        });
        return;
    };
    let ui_tx = backend.ui_tx.clone();
    let realtime = backend.shared_realtime_slot();
    let current = Arc::clone(&backend.realtime_gen);
    backend.runtime.spawn(async move {
        let (session_title, worktree_removed, result, queued) =
            match client.unarchive_session(&session_id).await {
                Ok(resp) => {
                    let worktree_removed = resp.session.worktree_removed();
                    let title = resp
                        .session
                        .session
                        .title
                        .filter(|t| !t.trim().is_empty())
                        .or_else(|| {
                            let purpose = resp.session.session.purpose.trim();
                            (!purpose.is_empty()).then(|| purpose.to_string())
                        });
                    let queued = match client.list_session_queue(&session_id).await {
                        Ok(msgs) => UnarchiveQueueState::Loaded(UnarchiveQueueSummary {
                            total: msgs.len(),
                            held: msgs.iter().filter(|m| m.is_held()).count(),
                        }),
                        Err(_) => UnarchiveQueueState::Unknown,
                    };
                    refresh_connection_snapshot(
                        &client,
                        &realtime,
                        &ui_tx,
                        Some((&current, tx.connection())),
                    )
                    .await;
                    (title, worktree_removed, Ok(()), queued)
                }
                Err(err) => (
                    None,
                    false,
                    Err(refusal_reason(&err)),
                    UnarchiveQueueState::Loaded(UnarchiveQueueSummary::default()),
                ),
            };
        let _ = tx
            .send(BackendMsg::SessionUnarchived {
                session_id,
                session_title,
                worktree_removed,
                result,
                queued,
            })
            .await;
    });
}

impl DeskApp {
    pub(crate) fn allow_archive_restore(&self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        self.global_search_modal.update(cx, |modal, cx| {
            modal.allow_restore(
                Rc::new(move |id: &str, _: &mut App| request_restore(&backend, id.to_string())),
                cx,
            );
        });
    }

    pub(crate) fn finish_archive_restore(
        &mut self,
        session_id: &str,
        session_title: Option<String>,
        worktree_removed: bool,
        result: Result<(), &'static str>,
        queued: UnarchiveQueueState,
        cx: &mut Context<Self>,
    ) {
        let listed = result.is_ok()
            && self
                .task_pane
                .update(cx, |pane, cx| pane.show_session(session_id, cx));
        let shown = self.global_search_modal.update(cx, |modal, cx| {
            modal.finish_restore(
                session_id,
                result.map(|()| listed),
                queued,
                worktree_removed,
                cx,
            )
        });
        if !shown {
            match result {
                Err(reason) => {
                    self.action_notice = Some((reason.to_string(), true));
                    cx.notify();
                }
                Ok(()) => {
                    let needs_notice = worktree_removed
                        || match queued {
                            UnarchiveQueueState::Unknown => true,
                            UnarchiveQueueState::Loaded(q) => q.total > 0,
                        };
                    if needs_notice {
                        let normalized = session_title
                            .as_deref()
                            .map(normalize_session_title)
                            .filter(|t| !t.trim().is_empty());
                        let is_warning = matches!(queued, UnarchiveQueueState::Unknown);
                        self.action_notice = Some((
                            restored_notice_text(
                                normalized.as_deref(),
                                listed,
                                queued,
                                worktree_removed,
                            ),
                            is_warning,
                        ));
                        cx.notify();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;
    use serde_json::json;

    fn refused(status: u16, body: serde_json::Value) -> DeskError {
        DeskError::HttpStatus {
            status,
            message: body.to_string(),
        }
    }

    fn archived(extra: serde_json::Value) -> ArchivedSession {
        let mut session = json!({
            "id": "s-1", "projectId": "p", "role": "agent", "status": "archived",
            "provider": "later-provider", "title": "봄 모집 안내",
            "archivedAt": "2026-12-18T20:00:00.000Z"
        });
        if let (Some(session), Some(extra)) = (session.as_object_mut(), extra.as_object()) {
            session.extend(extra.clone());
        }
        serde_json::from_value(session).unwrap()
    }

    #[test]
    fn a_restore_answer_from_the_previous_server_never_reaches_the_next_one() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let (ui_tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime, ui_tx);
        request_restore(&backend, "s-1".to_string());
        let answer = rx.try_recv().unwrap();
        backend.realtime_gen.fetch_add(1, Ordering::AcqRel);
        let now = backend.connection_generation();
        assert!(answer.for_connection(now).is_none());

        request_restore(&backend, "s-1".to_string());
        assert!(matches!(
            rx.try_recv().unwrap().for_connection(now),
            Some(BackendMsg::SessionUnarchived { session_id, result: Err(_), .. }) if session_id == "s-1"
        ));
    }

    #[test]
    fn a_refused_restore_says_why_in_plain_words() {
        for (err, reason) in [
            (
                refused(
                    409,
                    json!({"error": {"code": "worktree_identity_mismatch"}}),
                ),
                "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.",
            ),
            (
                refused(409, json!({"error": {"code": "worktree_retiring"}})),
                "작업 폴더를 정리하고 있어요. 잠시 뒤에 다시 눌러 주세요.",
            ),
            (
                refused(404, json!({"error": {"code": "session_not_found"}})),
                "이 대화를 찾을 수 없어요. 보관함을 다시 열어 주세요.",
            ),
            (
                refused(
                    403,
                    json!({"error": {
                        "code": "forbidden",
                        "message": "This endpoint is not permitted for this mobile session."
                    }}),
                ),
                "보기 전용으로 연결돼 있어서 되돌릴 수 없어요.",
            ),
            (
                refused(500, json!({"error": {"code": "something_new"}})),
                "되돌리지 못했어요. 잠시 뒤에 다시 눌러 주세요.",
            ),
            (
                DeskError::Transport("refused".into()),
                "서버에 연결하지 못했어요. 연결을 확인하고 다시 눌러 주세요.",
            ),
        ] {
            assert_eq!(refusal_reason(&err), reason);
        }
    }

    #[test]
    fn an_archived_row_tells_the_local_day_the_provider_and_the_removed_folder() {
        assert_eq!(
            archived_detail(&archived(json!({})), 0),
            "12월 18일에 보관 · later-provider"
        );
        assert_eq!(
            archived_detail(
                &archived(json!({"worktreeRemovedAt": "2026-12-19T00:00:00.000Z"})),
                9 * 60
            ),
            "12월 19일에 보관 · later-provider · 작업 폴더는 정리됨"
        );
        let entry = archived_entry(archived(json!({"title": " ", "purpose": "모집 문구"})));
        assert_eq!(
            (entry.id.as_str(), entry.title.as_str()),
            ("s-1", "모집 문구")
        );
    }

    #[test]
    fn restored_notice_includes_held_and_idle_queue_guidance() {
        assert_eq!(
            restored_notice_text(
                Some("봄 안내"),
                true,
                UnarchiveQueueState::Loaded(UnarchiveQueueSummary { total: 0, held: 0 }),
                false,
            ),
            "봄 안내 대화를 되돌렸어요. 대화 목록에서 열 수 있어요."
        );
        assert_eq!(
            restored_notice_text(
                Some("봄 안내"),
                true,
                UnarchiveQueueState::Loaded(UnarchiveQueueSummary { total: 0, held: 0 }),
                true,
            ),
            "봄 안내 대화를 되돌렸어요. 대화 목록에서 열 수 있어요. 이미 삭제한 작업 폴더는 복원되지 않아요."
        );
        assert_eq!(
            restored_notice_text(
                None,
                false,
                UnarchiveQueueState::Loaded(UnarchiveQueueSummary { total: 0, held: 0 }),
                false,
            ),
            "대화를 되돌렸어요."
        );
        let unknown = restored_notice_text(None, true, UnarchiveQueueState::Unknown, false);
        assert!(unknown.starts_with("대화를 되돌렸어요."));
        assert!(!unknown.contains("대화 대화"));
        assert!(unknown.contains("대기 중인 메시지 상태를 확인하지 못했어요"));
        let all_held = restored_notice_text(
            Some("봄 안내"),
            true,
            UnarchiveQueueState::Loaded(UnarchiveQueueSummary { total: 2, held: 2 }),
            false,
        );
        assert!(all_held.contains("멈춘 말 2건"));
        assert!(all_held.contains("자동 전송되지 않아요"));
        let mixed = restored_notice_text(
            Some("봄 안내"),
            false,
            UnarchiveQueueState::Loaded(UnarchiveQueueSummary { total: 3, held: 1 }),
            false,
        );
        assert!(mixed.contains("대기 중인 말 3건 중 멈춘 말 1건"));
        assert!(mixed.contains("자동 전송되지 않아요"));
        let pending = restored_notice_text(
            Some("봄 안내"),
            true,
            UnarchiveQueueState::Loaded(UnarchiveQueueSummary { total: 1, held: 0 }),
            false,
        );
        assert!(pending.contains("대기 중인 말 1건"));
        assert!(pending.contains("진행 중인 답이 없어 자동 전송되지 않아요"));
    }
}
