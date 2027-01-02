use std::sync::Arc;

use desk_protocol::bot_approval_states::BotApprovalState;
use desk_protocol::{BotApprovalCard, InboxItem, InboxItemStatus, SessionToolApprovalRecord};
use gpui::{Context, Div, div, prelude::*, px, rgb};
use serde_json::Value;

use super::{InboxItemView, InboxPane};
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemePalette, component_size, primary_action_style, radius, space,
    type_scale,
};

const LOST: &str = "연결이 끊겼어요. 현재 승인 상태를 다시 확인하세요.";
const CHECKING: &str = "현재 승인 상태를 다시 확인하고 있어요.";
const CHECK_FAILED: &str = "현재 승인 상태를 확인하지 못했어요. 다시 확인하세요.";
const RECHECK: &str = "다시 연결하고 확인";
const GONE: &str = "목록에서 사라짐";
const TOLD_LIMIT: usize = 3;
const RUN_ENDED: [&str; 4] = [
    "turn_cancelled",
    "estop_active",
    "process_exited",
    "server_restarted",
];

pub const NEEDS_CHECK: StatusBadgeSpec = StatusBadgeSpec {
    glyph: "!",
    label: "상태 확인 필요",
    tone: StatusTone::Needs,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Live,
    Lost,
    Checking,
    CheckFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    key: String,
    title: String,
    bot: bool,
}

#[derive(Debug, Default)]
pub struct InboxConnection {
    phase: Phase,
    was_connected: bool,
    generation: u64,
    round: u64,
    server: Option<Arc<str>>,
    bots_unread: bool,
    tools_unread: bool,
    waiting: Vec<Waiting>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InboxRecheck {
    Read {
        records: Vec<InboxItem>,
        bots: Option<Vec<BotApprovalState>>,
        tools: Option<Vec<SessionToolApprovalRecord>>,
    },
    Failed,
}

impl InboxConnection {
    pub fn is_live(&self) -> bool {
        self.phase == Phase::Live
    }

    pub fn can_recheck(&self) -> bool {
        matches!(self.phase, Phase::Lost | Phase::CheckFailed)
    }

    pub fn notice(&self) -> Option<&'static str> {
        match self.phase {
            Phase::Live => None,
            Phase::Lost => Some(LOST),
            Phase::Checking => Some(CHECKING),
            Phase::CheckFailed => Some(CHECK_FAILED),
        }
    }

    pub fn bots_need_check(&self) -> bool {
        !self.is_live() || self.bots_unread
    }

    pub fn tools_need_check(&self) -> bool {
        !self.is_live() || self.tools_unread
    }

    pub fn mark_tools_loaded(&mut self) {
        self.tools_unread = false;
    }

    fn accept_recheck_tools(
        &mut self,
        tools: Option<Vec<SessionToolApprovalRecord>>,
        apply_tools: bool,
    ) -> Option<Vec<SessionToolApprovalRecord>> {
        if !apply_tools {
            return None;
        }
        self.tools_unread = tools.is_none();
        tools
    }

    pub fn see_server(&mut self, server: Option<Arc<str>>) {
        let Some(server) = server else {
            return;
        };
        if self.server.as_ref().is_some_and(|before| *before != server) {
            self.waiting.clear();
        }
        self.server = Some(server);
    }

    fn check_again(&mut self) -> Option<u64> {
        match self.phase {
            Phase::CheckFailed => Some(self.start_check()),
            Phase::Live if self.bots_unread || self.tools_unread => {
                self.round += 1;
                Some(self.round)
            }
            _ => None,
        }
    }

    fn awaits(&self, round: u64) -> bool {
        round == self.round
            && (self.phase == Phase::Checking
                || (self.is_live() && (self.bots_unread || self.tools_unread)))
    }

    fn take_checked(&mut self, bots_read: bool) -> Vec<Waiting> {
        self.phase = Phase::Live;
        self.bots_unread = !bots_read;
        let (checked, left) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|before| bots_read || !before.bot);
        self.waiting = left;
        checked
    }

    fn start_check(&mut self) -> u64 {
        self.round += 1;
        self.phase = Phase::Checking;
        self.round
    }

    fn sync(&mut self, connected: bool, generation: u64) -> Option<u64> {
        let server_changed = self.generation != generation;
        self.generation = generation;
        if connected {
            self.was_connected = true;
            let again = self.phase == Phase::Lost || (server_changed && !self.is_live());
            again.then(|| self.start_check())
        } else {
            if self.was_connected {
                self.phase = Phase::Lost;
            }
            None
        }
    }
}

impl InboxPane {
    pub fn actions_blocked(&self) -> bool {
        self.gate_blocked || !self.connection.is_live()
    }

    pub fn bot_actions_blocked(&self) -> bool {
        self.gate_blocked || self.connection.bots_need_check()
    }

    pub fn tool_actions_blocked(&self) -> bool {
        self.gate_blocked || self.connection.tools_need_check()
    }

    pub fn sync_connection(&mut self, connected: bool, generation: u64) -> Option<u64> {
        let was_live = self.connection.is_live();
        let check = self.connection.sync(connected, generation);
        if was_live && !self.connection.is_live() {
            self.busy_item_id = None;
            self.busy_tool_approval_id = None;
            self.bot_action_busy = false;
            self.status_notice = None;
            self.connection.waiting = waiting(&self.open_items, &self.bot_approvals);
        }
        check
    }

    pub fn recheck_again(&mut self) -> Option<u64> {
        self.connection.check_again()
    }

    pub fn finish_recheck(&mut self, round: u64, result: InboxRecheck, apply_tools: bool) -> bool {
        if !self.connection.awaits(round) {
            return false;
        }
        let first = !self.connection.is_live();
        let InboxRecheck::Read {
            records,
            bots,
            tools,
        } = result
        else {
            if first {
                self.connection.phase = Phase::CheckFailed;
            }
            return first;
        };
        if let Some(tools) = self.connection.accept_recheck_tools(tools, apply_tools) {
            self.set_tool_approvals(tools);
        }
        let settled = |id: &str| {
            records
                .iter()
                .any(|record| record.id == id && record.status != InboxItemStatus::Open)
        };
        self.open_items.retain(|item| !settled(&item.id));
        self.malformed_question_ids.retain(|id| !settled(id));
        self.attach_retry.retain_open(&self.open_items);
        if self.question_metas.keys().any(|id| settled(id)) {
            let mut metas = std::mem::take(&mut self.question_metas);
            metas.retain(|id, _| !settled(id));
            self.set_question_metas(metas);
        }
        if self.selected_item_id.as_deref().is_some_and(settled) {
            self.selected_item_id = None;
        }
        let still = waiting(&self.open_items, &self.bot_approvals);
        let ended: Vec<String> = self
            .connection
            .take_checked(bots.is_some())
            .into_iter()
            .filter(|before| !still.iter().any(|now| now.key == before.key))
            .map(|before| {
                let how = if before.bot {
                    bot_outcome(&before.key, bots.as_deref().unwrap_or_default())
                } else {
                    outcome(&before.key, &records)
                };
                format!("‘{}’ {how}", before.title)
            })
            .collect();
        let told = tell(&ended);
        if first {
            self.error_message = None;
            self.bot_action_error = None;
            self.status_notice = told;
        } else if told.is_some() {
            self.status_notice = told;
        }
        true
    }

    pub fn decide(&mut self, item: &InboxItemView, approve: bool) -> bool {
        if self.actions_blocked() || self.is_item_busy(&item.id) {
            return false;
        }
        if approve && self.is_empty_plan_for(item) {
            return false;
        }
        self.busy_item_id = Some(item.id.clone());
        let mut outbound = item.clone();
        if approve
            && crate::thread_pane::is_plan_approval_item(item)
            && desk_protocol::is_empty_plan_body(&desk_protocol::extract_plan_body_from_text(
                &item.body,
            ))
            && let Some(resolved) = self.effective_plan_body_for(item)
        {
            outbound.body = resolved;
        }
        (self.on_decide)(outbound, approve);
        true
    }

    pub fn cancel(&mut self, item: &InboxItemView) -> bool {
        if self.actions_blocked() || self.is_item_busy(&item.id) {
            return false;
        }
        self.busy_item_id = Some(item.id.clone());
        if let Some(cb) = &self.on_cancel {
            cb(item.clone());
        } else {
            (self.on_decide)(item.clone(), false);
        }
        true
    }

    pub fn begin_bot_action(&mut self) -> bool {
        if self.bot_actions_blocked() || self.bot_action_busy {
            return false;
        }
        self.bot_action_busy = true;
        true
    }

    pub fn dismiss(&mut self, item_id: &str) -> bool {
        if self.actions_blocked() || self.is_item_busy(item_id) {
            return false;
        }
        self.busy_item_id = Some(item_id.to_string());
        (self.on_dismiss)(item_id.to_string());
        true
    }
}

fn waiting(items: &[InboxItemView], cards: &[BotApprovalCard]) -> Vec<Waiting> {
    let items = items
        .iter()
        .filter(|item| item.is_actionable())
        .map(|item| Waiting {
            key: item.id.clone(),
            title: item.title.clone(),
            bot: false,
        });
    let cards = cards.iter().map(|card| Waiting {
        key: if card.approval_id.is_empty() {
            card.card_id.clone()
        } else {
            card.approval_id.clone()
        },
        title: card.bot_name.clone(),
        bot: true,
    });
    items.chain(cards).collect()
}

fn outcome(key: &str, records: &[InboxItem]) -> &'static str {
    let Some(record) = records
        .iter()
        .find(|record| record.id == key || record.item_id.as_deref() == Some(key))
    else {
        return GONE;
    };
    let resolution = record.resolution.as_ref();
    let text = |name: &str| {
        resolution
            .and_then(|value| value.get(name))
            .and_then(Value::as_str)
    };
    let approved = resolution
        .and_then(|value| value.get("approved"))
        .and_then(Value::as_bool);
    match (text("kind"), text("decision"), approved) {
        (Some("expired"), _, _)
            if text("reason").is_some_and(|reason| RUN_ENDED.contains(&reason)) =>
        {
            "실행이 멈춰 닫힘"
        }
        (Some("expired"), _, _) => "시간 지남",
        (Some("answer"), _, _) => "답변함",
        (Some("cancel"), _, _) => "취소됨",
        (_, Some("approve" | "allow_once" | "allow_session"), _) | (_, None, Some(true)) => {
            "승인됨"
        }
        (_, Some("deny" | "decline" | "changes_requested"), _) | (_, None, Some(false)) => "거절됨",
        _ if record.status == InboxItemStatus::Dismissed => "숨김",
        _ => "처리됨",
    }
}

fn bot_outcome(key: &str, states: &[BotApprovalState]) -> &'static str {
    let state = states.iter().find(|state| state.approval_id == key);
    match state.map(|state| state.status.as_str()) {
        Some("approved" | "consumed") => "승인됨",
        Some("denied") => "거절됨",
        Some("void") => "취소됨",
        Some("pending" | "expired") => "시간 지남",
        _ => GONE,
    }
}

fn tell(ended: &[String]) -> Option<String> {
    let shown = ended.get(..TOLD_LIMIT.min(ended.len()))?;
    if shown.is_empty() {
        return None;
    }
    let rest = match ended.len() - shown.len() {
        0 => String::new(),
        more => format!(" 외 {more}건"),
    };
    Some(format!(
        "연결이 끊긴 동안 끝난 요청: {}{rest}",
        shown.join(", ")
    ))
}

pub fn render_recheck(
    id: impl Into<gpui::ElementId>,
    pane: &InboxPane,
    for_bot: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> Option<Div> {
    let connection = &pane.connection;
    let only_unread = for_bot && connection.is_live() && connection.bots_need_check();
    render_recheck_inner(id, pane, only_unread, palette, cx)
}

pub fn render_tool_recheck(
    id: impl Into<gpui::ElementId>,
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> Option<Div> {
    let connection = &pane.connection;
    let only_unread = connection.is_live() && connection.tools_need_check();
    render_recheck_inner(id, pane, only_unread, palette, cx)
}

fn render_recheck_inner(
    id: impl Into<gpui::ElementId>,
    pane: &InboxPane,
    only_unread: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> Option<Div> {
    let connection = &pane.connection;
    let notice = if only_unread {
        CHECK_FAILED
    } else {
        connection.notice()?
    };
    let (action_bg, action_fg) = primary_action_style(palette, true);
    Some(
        div()
            .when_some(pane.layout_probe.clone(), |row, probe| {
                row.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(button) = children.get(1).copied()
                    {
                        map.insert("inbox-recheck", button);
                    }
                })
            })
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .child(
                div()
                    .max_w_full()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg2))
                    .child(notice),
            )
            .when(only_unread || connection.can_recheck(), |row| {
                row.child(
                    div()
                        .id(id)
                        .h(px(component_size::INLINE_ACTION_HEIGHT))
                        .flex_shrink_0()
                        .px(px(space::S3U))
                        .rounded(px(radius::MD))
                        .bg(action_bg)
                        .hover(|s| s.shadow(palette.lift_2()))
                        .shadow(palette.lift_1())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(action_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            (this.on_recheck)();
                            cx.notify();
                        }))
                        .child(RECHECK),
                )
            }),
    )
}

#[cfg(test)]
#[path = "inbox_connection_tests.rs"]
mod tests;
