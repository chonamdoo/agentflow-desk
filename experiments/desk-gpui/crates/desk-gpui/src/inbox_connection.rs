use desk_protocol::{BotApprovalCard, InboxItem, InboxItemStatus};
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
const TOLD_LIMIT: usize = 3;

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
}

#[derive(Debug, Default)]
pub struct InboxConnection {
    phase: Phase,
    was_connected: bool,
    generation: u64,
    round: u64,
    waiting: Vec<Waiting>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InboxRecheck {
    Read(Vec<InboxItem>),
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

    pub fn sync_connection(&mut self, connected: bool, generation: u64) -> Option<u64> {
        let was_live = self.connection.is_live();
        let check = self.connection.sync(connected, generation);
        if was_live && !self.connection.is_live() {
            self.busy_item_id = None;
            self.status_notice = None;
            self.connection.waiting = waiting(&self.open_items, &self.bot_approvals);
        }
        check
    }

    pub fn recheck_again(&mut self) -> Option<u64> {
        (self.connection.phase == Phase::CheckFailed).then(|| self.connection.start_check())
    }

    pub fn finish_recheck(&mut self, round: u64, result: InboxRecheck) -> bool {
        if round != self.connection.round || self.connection.phase != Phase::Checking {
            return false;
        }
        let InboxRecheck::Read(records) = result else {
            self.connection.phase = Phase::CheckFailed;
            return true;
        };
        let settled = |id: &str| {
            records
                .iter()
                .any(|record| record.id == id && record.status != InboxItemStatus::Open)
        };
        self.open_items.retain(|item| !settled(&item.id));
        if self.selected_item_id.as_deref().is_some_and(settled) {
            self.selected_item_id = None;
        }
        let still = waiting(&self.open_items, &self.bot_approvals);
        let ended: Vec<String> = std::mem::take(&mut self.connection.waiting)
            .into_iter()
            .filter(|before| !still.iter().any(|now| now.key == before.key))
            .map(|before| format!("‘{}’ {}", before.title, outcome(&before.key, &records)))
            .collect();
        self.connection.phase = Phase::Live;
        self.error_message = None;
        self.bot_action_error = None;
        self.status_notice = tell(&ended);
        true
    }

    pub fn decide(&mut self, item: &InboxItemView, approve: bool) -> bool {
        if self.actions_blocked() || self.is_item_busy(&item.id) {
            return false;
        }
        self.busy_item_id = Some(item.id.clone());
        (self.on_decide)(item.clone(), approve);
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
        });
    let cards = cards.iter().map(|card| Waiting {
        key: if card.approval_id.is_empty() {
            card.card_id.clone()
        } else {
            card.approval_id.clone()
        },
        title: card.bot_name.clone(),
    });
    items.chain(cards).collect()
}

fn outcome(key: &str, records: &[InboxItem]) -> &'static str {
    let Some(record) = records
        .iter()
        .find(|record| record.id == key || record.item_id.as_deref() == Some(key))
    else {
        return "목록에서 사라짐";
    };
    if record.status == InboxItemStatus::Dismissed {
        return "숨김";
    }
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
        (Some("expired"), _, _) => "시간 지남",
        (Some("answer"), _, _) => "답변함",
        (Some("cancel"), _, _) => "취소됨",
        (_, Some("approve" | "allow_once" | "allow_session"), _) | (_, None, Some(true)) => {
            "승인됨"
        }
        (_, Some("deny" | "decline" | "changes_requested"), _) | (_, None, Some(false)) => "거절됨",
        _ => "처리됨",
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
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> Option<Div> {
    let notice = pane.connection.notice()?;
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
            .when(pane.connection.can_recheck(), |row| {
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
