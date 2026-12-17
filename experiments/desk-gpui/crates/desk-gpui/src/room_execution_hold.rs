use super::{BotsPane, HostMode, RoomMessage, RoomSummary, ThemePalette, room_is_terminal};
use crate::room_outbox::Session;
use crate::ui_components::{
    render_muted_note_panel, render_secondary_button, render_wrap_row_between,
};
use desk_protocol::rooms::RoomExecutionStatus;
use gpui::{Context, Div, Entity, div, prelude::*};
use std::sync::Arc;

pub struct Request {
    pub(crate) room_id: String,
    pub(crate) session: Session,
    pub(crate) client_id: String,
    pub(crate) resume: Option<String>,
    operation: Arc<()>,
}

#[derive(Default)]
pub(super) enum Hold {
    #[default]
    Check,
    Waiting {
        operation: Arc<()>,
        resume: bool,
    },
    Reserved,
    Ready(String),
    Accepted,
    Retry,
}

impl Hold {
    fn begin(&mut self, resume: bool) -> Option<(Arc<()>, Option<String>)> {
        let token = match (&*self, resume) {
            (Self::Ready(token), true) => Some(token.clone()),
            (Self::Check | Self::Reserved | Self::Retry, false) => None,
            _ => return None,
        };
        let operation = Arc::new(());
        *self = Self::Waiting {
            operation: operation.clone(),
            resume,
        };
        Some((operation, token))
    }

    fn finish(&mut self, operation: &Arc<()>, result: Option<RoomExecutionStatus>) -> bool {
        let Self::Waiting {
            operation: current,
            resume,
        } = self
        else {
            return false;
        };
        if !Arc::ptr_eq(operation, current) {
            return false;
        }
        *self = match result {
            Some(RoomExecutionStatus::Accepted) => Self::Accepted,
            Some(RoomExecutionStatus::Resumable(token)) if !*resume => Self::Ready(token),
            Some(RoomExecutionStatus::Reserved) if !*resume => Self::Reserved,
            _ => Self::Retry,
        };
        matches!(self, Self::Accepted)
    }
}

impl BotsPane {
    fn hold_session(&self, id: &str, client_id: &str) -> Option<&Session> {
        let detail = self.room_details.get(id)?;
        let delivery = self.room_deliveries.get(id)?;
        let session = delivery.session.as_ref()?;
        if !self.connected
            || self.estop_active
            || self.host_mode != HostMode::Normal
            || self.busy
            || self.selection.active_room_id() != Some(id)
            || self.is_room_archived(id)
            || delivery.suspended
            || delivery.sending
            || !session.online
            || room_is_terminal(&detail.room)
            || !session.matches_scope(detail.room.room_send_scope.as_deref())
            || !detail.messages.iter().any(|msg| {
                msg.held_client_message_id.as_deref() == Some(client_id)
                    && (msg.room_id.is_empty() || msg.room_id == id)
            })
        {
            return None;
        }
        Some(session)
    }

    pub(crate) fn finish_hold(
        &mut self,
        req: Request,
        result: Option<RoomExecutionStatus>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(delivery) = self.room_deliveries.get_mut(&req.room_id)
            && delivery
                .session
                .as_ref()
                .is_some_and(|s| s.generation == req.session.generation && s.matches(&req.session))
            && let Some(state) = delivery.holds.get_mut(&req.client_id)
        {
            let accepted = state.finish(&req.operation, result);
            cx.notify();
            if accepted
                && self.connected
                && self.selection.active_room_id() == Some(req.room_id.as_str())
            {
                return Some(req.room_id);
            }
        }
        None
    }

    pub(super) fn render_execution_hold(
        &self,
        room: &RoomSummary,
        msg: &RoomMessage,
        index: usize,
        palette: &'static ThemePalette,
        pane: Entity<Self>,
    ) -> Option<Div> {
        let client_id = msg.held_client_message_id.clone()?;
        let id = room.room_id.clone();
        let state = self
            .room_deliveries
            .get(&id)
            .and_then(|d| d.holds.get(&client_id));
        if matches!(state, Some(Hold::Accepted)) {
            return None;
        }
        let mut row = render_wrap_row_between().child(
            div()
                .flex_1()
                .min_w_0()
                .child("보낸 사람 정보를 확인된 계정으로 수정해 자동 실행을 보류했어요."),
        );
        if matches!(state, Some(Hold::Waiting { .. })) {
            row = row.child("처리 중…");
        } else if let Some(session) = self.hold_session(&id, &client_id).cloned()
            && let Some(send) = self.on_hold.clone()
        {
            let resume = matches!(state, Some(Hold::Ready(_)));
            let label = if resume {
                "다시 실행"
            } else {
                "상태 확인"
            };
            row = row.child(
                render_secondary_button(("execution-hold", index), label, palette)
                    .tab_index(0)
                    .focus(|s| s.border_color(palette.active_border()))
                    .on_click(move |_, _, cx| {
                        pane.update(cx, |this, cx| {
                            let Some(current) = this.hold_session(&id, &client_id) else {
                                return;
                            };
                            if session.generation != current.generation || !session.matches(current)
                            {
                                return;
                            }
                            if let Some(delivery) = this.room_deliveries.get_mut(&id)
                                && let Some((operation, token)) = delivery
                                    .holds
                                    .entry(client_id.clone())
                                    .or_default()
                                    .begin(resume)
                            {
                                send(Request {
                                    room_id: id.clone(),
                                    client_id: client_id.clone(),
                                    session: session.clone(),
                                    operation,
                                    resume: token,
                                });
                                cx.notify();
                            }
                        });
                    }),
            );
        }
        let mut panel = render_muted_note_panel(palette).child(row);
        if matches!(state, Some(Hold::Reserved)) {
            panel = panel.child("실행을 준비하고 있어요.");
        } else if matches!(state, Some(Hold::Retry)) {
            panel = panel.child("실행 여부를 확인할 수 없어요. 상태를 다시 확인해 주세요.");
        }
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_and_failed_resume_require_a_fresh_check() {
        let mut hold = Hold::default();
        let (check, _) = hold.begin(false).unwrap();
        assert!(!hold.finish(&check, Some(RoomExecutionStatus::Reserved)));
        assert!(matches!(hold, Hold::Reserved));
        assert!(hold.begin(true).is_none());
        let (check, _) = hold.begin(false).unwrap();
        hold.finish(&check, Some(RoomExecutionStatus::Resumable("once".into())));
        let (resume, _) = hold.begin(true).unwrap();
        assert!(!hold.finish(
            &resume,
            Some(RoomExecutionStatus::Resumable("stale".into()))
        ));
        assert!(matches!(hold, Hold::Retry));
        assert!(hold.begin(true).is_none());
        let (check, _) = hold.begin(false).unwrap();
        assert!(hold.finish(&check, Some(RoomExecutionStatus::Accepted)));
        assert!(!hold.finish(&check, Some(RoomExecutionStatus::Accepted)));
    }

    #[test]
    fn double_click_and_late_status_never_trigger_resume() {
        let mut hold = Hold::default();
        assert!(hold.begin(true).is_none());
        let (first, token) = hold.begin(false).unwrap();
        assert!(token.is_none());
        assert!(hold.begin(false).is_none());
        hold.finish(&first, Some(RoomExecutionStatus::Resumable("one".into())));
        assert!(hold.begin(false).is_none());
        let (next, token) = hold.begin(true).unwrap();
        assert_eq!(token.as_deref(), Some("one"));
        assert!(hold.begin(true).is_none());
        hold.finish(&first, Some(RoomExecutionStatus::Resumable("old".into())));
        assert!(hold.begin(true).is_none());
        hold.finish(&next, None);
        assert!(hold.begin(true).is_none());
        let (check, token) = hold.begin(false).unwrap();
        assert!(token.is_none());
        hold.finish(&check, Some(RoomExecutionStatus::Accepted));
        assert!(hold.begin(false).is_none());
        assert!(hold.begin(true).is_none());
    }
}
