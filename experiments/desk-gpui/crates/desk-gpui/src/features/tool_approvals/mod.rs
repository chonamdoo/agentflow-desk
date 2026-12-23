pub(crate) mod view;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use desk_protocol::tool_approvals::{
    ToolApproval, ToolApprovalDecision, ToolApprovalStatus, ToolInputPart,
};
use desk_protocol::{DeskError, HostMode, ProviderRegistry};
use gpui::{App, Context, Div, FocusHandle};

use self::view::{ToolApprovalCard, ToolApprovalDock, ToolApprovalResult, ToolInputText};
use crate::DeskApp;
use crate::backend::{BackendController, BackendMsg};
use crate::theme::{StatusTone, ThemePalette};
use crate::ui_components::truncate_utf8_chars;

const SHOWN_RESULTS: usize = 3;
const INPUT_TEXT_LIMIT: usize = 20_000;
const OFFLINE_NOTICE: &str =
    "서버와 연결이 끊겨 지금은 답할 수 없어요. 다시 연결되면 답할 수 있어요.";
const VIEW_ONLY_NOTICE: &str =
    "이 기기는 보기만 할 수 있어요. 승인과 거절은 권한이 있는 기기에서 해 주세요.";
const HOST_HOLD_NOTICE: &str =
    "서버가 새 작업을 멈춰 둔 상태라 승인할 수 없어요. 거절은 할 수 있어요.";
const READ_FAILURE: &str = "이 대화의 도구 승인 요청을 불러오지 못했어요.";

#[derive(Debug, Clone)]
pub(crate) enum ToolApprovalMsg {
    Changed {
        session_id: String,
    },
    Listed {
        session_id: String,
        ticket: u64,
        result: Result<Vec<ToolApproval>, String>,
    },
    Answered {
        approval_id: String,
        result: Result<ToolApproval, AnswerFailure>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AnswerFailure {
    ViewOnly,
    NotSaved(String),
}

impl AnswerFailure {
    fn from_error(err: &DeskError) -> Self {
        let code = err.api_error_code();
        let reason = match code.as_deref() {
            Some("mobile_tool_risk_blocked") => {
                "이 기기에서는 위험도가 높은 요청을 승인할 수 없어요. 서버를 켠 컴퓨터에서 승인해 주세요."
            }
            Some("approval_already_decided" | "approval_expired" | "tool_approval_not_found") => {
                "답을 보내기 전에 이 요청이 먼저 끝났어요."
            }
            Some("approval_action_hash_mismatch") => {
                "요청 내용이 바뀌었어요. 내용을 다시 확인해 주세요."
            }
            Some("estop_active") => "긴급 정지 중이라 승인할 수 없어요.",
            Some("host_boot_hold" | "global_hold_active" | "boot_hold_active") => HOST_HOLD_NOTICE,
            _ if err.is_forbidden() => return Self::ViewOnly,
            Some(code) => {
                return Self::NotSaved(format!(
                    "답을 저장하지 못했어요. 다시 눌러 주세요. ({code})"
                ));
            }
            None => "답을 저장하지 못했어요. 연결을 확인하고 다시 눌러 주세요.",
        };
        Self::NotSaved(reason.to_string())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ApprovalFocus {
    pub deny: FocusHandle,
    pub approve: FocusHandle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    Offline,
    ViewOnly,
    Host,
}

impl Hold {
    fn notice(self) -> &'static str {
        match self {
            Self::Offline => OFFLINE_NOTICE,
            Self::ViewOnly => VIEW_ONLY_NOTICE,
            Self::Host => HOST_HOLD_NOTICE,
        }
    }

    fn allows(self, decision: ToolApprovalDecision) -> bool {
        self == Self::Host && decision == ToolApprovalDecision::Deny
    }
}

#[derive(Default)]
pub(crate) struct ToolApprovals {
    session_id: Option<String>,
    connection: u64,
    ticket: u64,
    rows: Vec<ToolApproval>,
    current_turn: Option<String>,
    seen_waiting: HashSet<String>,
    answered_here: HashSet<String>,
    sending: HashMap<String, ToolApprovalDecision>,
    failures: HashMap<String, String>,
    focus: HashMap<String, ApprovalFocus>,
    read_error: Option<String>,
    view_only: bool,
}

impl ToolApprovals {
    fn follow(&mut self, session_id: Option<&str>, connection: u64) -> bool {
        if self.connection == connection && self.session_id.as_deref() == session_id {
            return false;
        }
        *self = Self {
            session_id: session_id.map(str::to_string),
            connection,
            ticket: self.ticket,
            view_only: self.view_only && self.connection == connection,
            seen_waiting: std::mem::take(&mut self.seen_waiting),
            answered_here: std::mem::take(&mut self.answered_here),
            ..Self::default()
        };
        true
    }

    fn next_read(&mut self) -> Option<(String, u64)> {
        let session_id = self.session_id.clone()?;
        self.ticket += 1;
        Some((session_id, self.ticket))
    }

    fn accept(
        &mut self,
        session_id: &str,
        ticket: u64,
        result: Result<Vec<ToolApproval>, String>,
    ) -> bool {
        if self.session_id.as_deref() != Some(session_id) || self.ticket != ticket {
            return false;
        }
        match result {
            Ok(mut rows) => {
                rows.sort_by(|a, b| {
                    (&a.created_at, &a.approval_id).cmp(&(&b.created_at, &b.approval_id))
                });
                let waiting: HashSet<String> = rows
                    .iter()
                    .filter(|row| row.is_pending())
                    .map(|row| row.approval_id.clone())
                    .collect();
                self.failures.retain(|id, _| waiting.contains(id));
                self.focus.retain(|id, _| waiting.contains(id));
                self.seen_waiting.extend(waiting);
                self.rows = rows;
                self.read_error = None;
            }
            Err(reason) => self.read_error = Some(reason),
        }
        true
    }

    fn settle(&mut self, approval_id: &str, result: Result<ToolApproval, AnswerFailure>) {
        self.sending.remove(approval_id);
        match result {
            Ok(updated) => {
                self.answered_here.insert(approval_id.to_string());
                self.failures.remove(approval_id);
                if let Some(row) = self
                    .rows
                    .iter_mut()
                    .find(|row| row.approval_id == approval_id)
                {
                    *row = updated;
                }
            }
            Err(AnswerFailure::ViewOnly) => self.view_only = true,
            Err(AnswerFailure::NotSaved(reason)) => {
                self.failures.insert(approval_id.to_string(), reason);
            }
        }
    }

    pub(crate) fn turn_moved(&mut self, session_id: &str, turn_id: &str) {
        if self.session_id.as_deref() == Some(session_id) {
            self.current_turn = Some(turn_id.trim().to_string());
        }
    }

    pub(crate) fn focus_of(&self, approval_id: &str) -> Option<&ApprovalFocus> {
        self.focus.get(approval_id)
    }

    fn dock(&self, hold: Option<Hold>, providers: &ProviderRegistry) -> ToolApprovalDock {
        let can = |row: &ToolApproval, decision| {
            !self.sending.contains_key(&row.approval_id)
                && hold.is_none_or(|hold| hold.allows(decision))
        };
        let cards = self
            .rows
            .iter()
            .filter(|row| row.is_pending())
            .map(|row| ToolApprovalCard {
                approval_id: row.approval_id.clone(),
                tool: row.tool_name.clone(),
                provider: providers.display_name(&row.provider),
                risk: risk_label(&row.risk_level),
                risk_tone: risk_tone(&row.risk_level),
                input: input_texts(row),
                folder: row.execution_cwd.clone(),
                timing: answer_window(row),
                notice: hold
                    .map(|hold| hold.notice().to_string())
                    .or_else(|| self.failures.get(&row.approval_id).cloned()),
                can_approve: can(row, ToolApprovalDecision::Approve),
                can_deny: can(row, ToolApprovalDecision::Deny),
                sending: self.sending.get(&row.approval_id).copied(),
            })
            .collect();
        ToolApprovalDock {
            cards,
            results: self.results(),
            read_error: self.read_error.clone(),
        }
    }

    fn results(&self) -> Vec<ToolApprovalResult> {
        let Some(newest) = self.rows.last().map(|row| row.turn_id.as_str()) else {
            return Vec::new();
        };
        if self
            .current_turn
            .as_deref()
            .is_some_and(|now| now != newest)
        {
            return Vec::new();
        }
        let mut ended: Vec<_> = self
            .rows
            .iter()
            .filter(|row| {
                !row.is_pending()
                    && row.turn_id == newest
                    && self.seen_waiting.contains(&row.approval_id)
            })
            .map(|row| {
                let here = self.answered_here.contains(&row.approval_id)
                    || self.sending.contains_key(&row.approval_id);
                let (text, tone) = outcome(row, here);
                ToolApprovalResult {
                    approval_id: row.approval_id.clone(),
                    tool: row.tool_name.clone(),
                    text,
                    tone,
                }
            })
            .collect();
        ended.split_off(ended.len().saturating_sub(SHOWN_RESULTS))
    }
}

fn risk_label(raw: &str) -> String {
    match raw.trim() {
        "low" => "위험도 낮음".to_string(),
        "medium" => "위험도 보통".to_string(),
        "high" => "위험도 높음".to_string(),
        "critical" => "위험도 매우 높음".to_string(),
        "" => "위험도 모름".to_string(),
        other => format!("위험도 {other}"),
    }
}

fn risk_tone(raw: &str) -> StatusTone {
    match raw.trim() {
        "low" => StatusTone::Idle,
        "medium" => StatusTone::Needs,
        _ => StatusTone::Failed,
    }
}

fn input_texts(row: &ToolApproval) -> Vec<ToolInputText> {
    row.input_lines()
        .into_iter()
        .map(|line| {
            let shown = truncate_utf8_chars(&line.text, INPUT_TEXT_LIMIT);
            let cut = (shown.len() < line.text.len()).then(|| {
                format!(
                    "앞 {INPUT_TEXT_LIMIT}자만 보여요. 전체는 {}자예요.",
                    line.text.chars().count()
                )
            });
            ToolInputText {
                label: match line.part {
                    ToolInputPart::Command => "명령".to_string(),
                    ToolInputPart::Path => "파일".to_string(),
                    ToolInputPart::Other if line.key.is_empty() => "내용".to_string(),
                    ToolInputPart::Other => line.key,
                },
                text: shown.to_string(),
                cut,
            }
        })
        .collect()
}

fn span_label(seconds: i64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds}초"),
        (minutes, 0) => format!("{minutes}분"),
        (minutes, seconds) => format!("{minutes}분 {seconds}초"),
    }
}

fn answer_window(row: &ToolApproval) -> Option<String> {
    let asked = chrono::DateTime::parse_from_rfc3339(&row.created_at).ok()?;
    let until = chrono::DateTime::parse_from_rfc3339(&row.expires_at).ok()?;
    let millis = (until - asked).num_milliseconds();
    (millis > 0).then(|| {
        format!(
            "{}에 요청했어요. {} 안에 답하지 않으면 자동으로 거절돼요.",
            asked.with_timezone(&chrono::Local).format("%H:%M:%S"),
            span_label(millis.div_euclid(1000) + i64::from(millis % 1000 != 0))
        )
    })
}

fn outcome(row: &ToolApproval, here: bool) -> (String, StatusTone) {
    let (text, tone) = match row.status {
        ToolApprovalStatus::Approved | ToolApprovalStatus::Consumed if here => {
            ("승인했어요", StatusTone::Done)
        }
        ToolApprovalStatus::Approved | ToolApprovalStatus::Consumed => {
            ("다른 곳에서 먼저 승인했어요", StatusTone::Done)
        }
        ToolApprovalStatus::Denied if here => ("거절했어요", StatusTone::Failed),
        ToolApprovalStatus::Denied => ("다른 곳에서 먼저 거절했어요", StatusTone::Failed),
        ToolApprovalStatus::Expired => match row.decision_reason.as_deref().map(str::trim) {
            None | Some("" | "expired") => ("답이 없어 자동으로 거절됐어요", StatusTone::Idle),
            Some("estop_active") => ("긴급 정지로 거절됐어요", StatusTone::Failed),
            Some("turn_cancelled" | "process_exited") => {
                ("작업이 멈춰 거절됐어요", StatusTone::Idle)
            }
            Some("server_restarted") => ("서버가 다시 시작돼 거절됐어요", StatusTone::Idle),
            Some(other) => {
                return (format!("자동으로 거절됐어요 ({other})"), StatusTone::Idle);
            }
        },
        ToolApprovalStatus::Pending | ToolApprovalStatus::Unknown => {
            ("처리 상태를 확인하지 못했어요", StatusTone::Idle)
        }
    };
    (text.to_string(), tone)
}

fn route_is_missing(err: &DeskError) -> bool {
    matches!(
        err,
        DeskError::HttpStatus {
            status: 404 | 405 | 501,
            ..
        }
    )
}

impl BackendController {
    fn read_tool_approvals(&self, session_id: String, ticket: u64) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let result = match client.list_session_tool_approvals(&session_id).await {
                Ok(rows) => Ok(rows),
                Err(err) if route_is_missing(&err) => Ok(Vec::new()),
                Err(_) => Err(READ_FAILURE.to_string()),
            };
            let msg = ToolApprovalMsg::Listed {
                session_id,
                ticket,
                result,
            };
            let _ = tx.send(BackendMsg::ToolApproval(msg)).await;
        });
    }

    fn answer_tool_approval(&self, approval: ToolApproval, decision: ToolApprovalDecision) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .decide_session_tool_approval(&approval, decision)
                    .await
                    .map_err(|err| AnswerFailure::from_error(&err)),
                None => Err(AnswerFailure::NotSaved(OFFLINE_NOTICE.to_string())),
            };
            let msg = ToolApprovalMsg::Answered {
                approval_id: approval.approval_id,
                result,
            };
            let _ = tx.send(BackendMsg::ToolApproval(msg)).await;
        });
    }
}

impl DeskApp {
    pub(crate) fn sync_tool_approvals(&mut self) {
        let connection = self.backend.connection_generation();
        if self
            .tool_approvals
            .follow(self.active_session_id.as_deref(), connection)
        {
            self.read_tool_approvals();
        }
    }

    pub(crate) fn read_tool_approvals(&mut self) {
        if let Some((session_id, ticket)) = self.tool_approvals.next_read() {
            self.backend.read_tool_approvals(session_id, ticket);
        }
    }

    pub(crate) fn on_tool_approval_msg(&mut self, msg: ToolApprovalMsg, cx: &mut Context<Self>) {
        match msg {
            ToolApprovalMsg::Changed { session_id } => {
                if self.active_session_id.as_deref() == Some(session_id.as_str()) {
                    self.read_tool_approvals();
                }
                return;
            }
            ToolApprovalMsg::Listed {
                session_id,
                ticket,
                result,
            } => {
                if !self.tool_approvals.accept(&session_id, ticket, result) {
                    return;
                }
                let state = &mut self.tool_approvals;
                for row in state.rows.iter().filter(|row| row.is_pending()) {
                    state
                        .focus
                        .entry(row.approval_id.clone())
                        .or_insert_with(|| ApprovalFocus {
                            deny: cx.focus_handle().tab_stop(true),
                            approve: cx.focus_handle().tab_stop(true),
                        });
                }
            }
            ToolApprovalMsg::Answered {
                approval_id,
                result,
            } => {
                self.pending_thread_focus |= result.is_ok();
                self.tool_approvals.settle(&approval_id, result);
                self.read_tool_approvals();
            }
        }
        cx.notify();
    }

    fn tool_approval_hold(&self) -> Option<Hold> {
        if !self.surface_state.connection.connected || self.backend.is_session_revoked() {
            Some(Hold::Offline)
        } else if self.tool_approvals.view_only {
            Some(Hold::ViewOnly)
        } else if self.surface_state.host_mode.mode != HostMode::Normal {
            Some(Hold::Host)
        } else {
            None
        }
    }

    pub(crate) fn decide_tool_approval(
        &mut self,
        approval_id: &str,
        decision: ToolApprovalDecision,
        cx: &mut Context<Self>,
    ) {
        let blocked = self
            .tool_approval_hold()
            .is_some_and(|hold| !hold.allows(decision));
        if blocked || self.tool_approvals.sending.contains_key(approval_id) {
            return;
        }
        let Some(approval) = self
            .tool_approvals
            .rows
            .iter()
            .find(|row| row.approval_id == approval_id && row.is_pending())
            .cloned()
        else {
            return;
        };
        self.tool_approvals.failures.remove(approval_id);
        self.tool_approvals
            .sending
            .insert(approval_id.to_string(), decision);
        self.backend.answer_tool_approval(approval, decision);
        cx.notify();
    }

    pub(crate) fn tool_approval_dock(&self) -> ToolApprovalDock {
        self.tool_approvals
            .dock(self.tool_approval_hold(), &self.provider_registry)
    }

    pub(crate) fn render_tool_approval_dock(
        &self,
        palette: &'static ThemePalette,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let app = cx.weak_entity();
        let retry = app.clone();
        view::render_tool_approval_dock(
            &self.tool_approval_dock(),
            view::DockFrame {
                viewport_height,
                palette,
                focus: &|id| self.tool_approvals.focus_of(id).cloned(),
                on_decide: Rc::new(move |id: &str, decision, cx: &mut App| {
                    let _ = app.update(cx, |app, cx| app.decide_tool_approval(id, decision, cx));
                }),
                on_retry: Rc::new(move |cx: &mut App| {
                    let _ = retry.update(cx, |app, _| app.read_tool_approvals());
                }),
            },
        )
    }
}

#[cfg(test)]
mod tests;
