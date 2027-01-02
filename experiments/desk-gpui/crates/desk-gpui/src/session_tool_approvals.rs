use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use desk_protocol::{
    ApprovalOutcome, DeskError, FoldedApprovalDecision, FoldedApprovalRecord, Session,
    SessionToolApprovalRecord, ToolApprovalStatus,
};
use serde_json::Value;

use crate::inbox_pane::InboxItemView;
use crate::thread_pane::login_again::{SECRET_MASK, is_secret_flag, is_secret_key, mask_secrets};

const ITEM_PREFIX: &str = "tool-approval:";
const AF_SESSION_PREFIX: &str = "af:";
const BODY_CHAR_LIMIT: usize = 4000;
const COMMAND_KEYS: [&str; 2] = ["command", "cmd"];
const PATH_KEYS: [&str; 4] = ["file_path", "path", "filePath", "notebook_path"];

const OFFLINE: &str = "연결이 끊겼어요. 다시 연결되면 현재 승인 상태를 확인해요.";
const SIGNED_OUT: &str = "로그인이 풀렸어요. 다시 로그인한 뒤 승인할 수 있어요.";
const READ_ONLY: &str = "보기 전용이라 승인하거나 거절할 수 없어요.";
const FULL_STOP: &str = "전체 정지 중이에요. 정지를 풀기 전에는 승인할 수 없어요.";
const HOST_HOLD: &str = "서버가 새 작업을 받지 않는 상태예요. 지금은 승인할 수 없어요.";
const CHECKING: &str = "현재 승인 상태를 확인하고 있어요.";
const SENDING: &str = "답을 보내고 있어요.";
const LOAD_FAILED: &str = "승인 요청을 불러오지 못했어요. 잠시 뒤 다시 확인해요.";
const OUTCOME_UNKNOWN: &str = "답이 저장됐는지 확인하지 못했어요. 다시 보내지 않았어요.";
const MOBILE_RISK: &str = "이 기기에서는 위험한 요청을 승인할 수 없어요.";
const EMPTY_PLAN_APPROVAL: &str =
    "계획 내용이 비어 있어 승인할 수 없어요. 고쳐 달라고 하거나 그만두기를 선택해 주세요.";
const DECIDE_FAILED: &str = "답을 저장하지 못했어요. 상태를 확인한 뒤 다시 눌러 주세요.";
pub(crate) const TRUNCATED_NOTICE: &str =
    "내용이 길어 일부를 줄였어요. 전체 보기를 눌러 끝까지 확인한 뒤 승인할 수 있어요.";
pub(crate) const HIDDEN_BIDI_NOTICE: &str = desk_protocol::HIDDEN_BIDI_NOTICE_KO;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolApprovalDecisionKind {
    Approve,
    Deny,
    RevisePlan,
    StopPlan,
}

impl ToolApprovalDecisionKind {
    pub const fn is_approve(self) -> bool {
        matches!(self, Self::Approve)
    }

    pub const fn wire_decision(self) -> &'static str {
        if self.is_approve() { "approve" } else { "deny" }
    }

    pub const fn wire_reason(self) -> Option<&'static str> {
        match self {
            Self::Approve | Self::Deny => None,
            Self::RevisePlan => Some("계획을 수정해 주세요."),
            Self::StopPlan => Some("사용자가 계획 승인을 중단했습니다."),
        }
    }
}

pub(crate) fn mask_secrets_text(raw: &str) -> String {
    mask_secrets(raw)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToolApprovalGate {
    pub connected: bool,
    pub signed_out: bool,
    pub archived: bool,
    pub read_only: bool,
    pub full_stop: bool,
    pub host_hold: bool,
    pub af_bound: bool,
}

pub fn is_af_bound(session: &Session) -> bool {
    session.id.starts_with(AF_SESSION_PREFIX)
        || session
            .af_run
            .as_deref()
            .is_some_and(|run| !run.trim().is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolApprovalLoad {
    pub session_id: String,
    pub request: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolApprovalFailure {
    Unreachable,
    SignedOut,
    ReadOnly,
    FullStop,
    HostHold,
    MobileRisk,
    EmptyPlanApproval,
    Settled,
    Unsupported,
    Rejected,
}

impl From<&DeskError> for ToolApprovalFailure {
    fn from(error: &DeskError) -> Self {
        let code = error.api_error_code();
        match (error, code.as_deref()) {
            (DeskError::SessionRevoked, _) => Self::SignedOut,
            (_, Some("tool_approval_actor_forbidden")) => Self::ReadOnly,
            (_, Some("mobile_tool_risk_blocked")) => Self::MobileRisk,
            (_, Some("empty_plan_approval")) => Self::EmptyPlanApproval,
            _ if error.is_empty_plan_approval() => Self::EmptyPlanApproval,
            (_, Some("estop_active")) => Self::FullStop,
            (_, Some("host_boot_hold")) => Self::HostHold,
            (
                _,
                Some(
                    "approval_already_decided"
                    | "approval_expired"
                    | "approval_action_hash_mismatch"
                    | "tool_approval_not_found",
                ),
            ) => Self::Settled,
            _ if error.is_read_only_device() => Self::ReadOnly,
            (DeskError::HttpStatus { status: 401, .. }, _) => Self::SignedOut,
            (
                DeskError::HttpStatus {
                    status: 404 | 405, ..
                },
                _,
            ) => Self::Unsupported,
            (DeskError::HttpStatus { status, .. }, _) if *status < 500 => Self::Rejected,
            _ => Self::Unreachable,
        }
    }
}

#[derive(Debug, Default)]
pub struct ToolApprovals {
    session_id: Option<String>,
    generation: u64,
    gate: ToolApprovalGate,
    pending: Vec<SessionToolApprovalRecord>,
    deciding: HashSet<String>,
    shared_deciding: Arc<Mutex<HashSet<String>>>,
    answered: HashSet<String>,
    unconfirmed: HashSet<String>,
    expanded: HashSet<String>,
    notices: HashMap<String, &'static str>,
    load_notice: Option<&'static str>,
    latest_request: u64,
    verified: bool,
    read_only: bool,
    session_plan_body: Option<String>,
    session_plans_by_turn: HashMap<String, String>,
    has_turn_scoped_plans: bool,
}

impl ToolApprovals {
    pub fn set_shared_deciding(&mut self, shared: Arc<Mutex<HashSet<String>>>) {
        self.shared_deciding = shared;
    }

    pub fn set_session_plan_context(
        &mut self,
        latest_turn_plan: Option<String>,
        plans_by_turn: HashMap<String, String>,
        turn_scoped: bool,
    ) {
        self.session_plan_body =
            latest_turn_plan.filter(|text| !desk_protocol::is_empty_plan_body(text));
        self.session_plans_by_turn = plans_by_turn
            .into_iter()
            .filter(|(k, v)| !k.trim().is_empty() && !desk_protocol::is_empty_plan_body(v))
            .collect();
        self.has_turn_scoped_plans = turn_scoped;
    }

    fn fallback_plan_for_record(&self, record: &SessionToolApprovalRecord) -> Option<&str> {
        if self.has_turn_scoped_plans && !record.turn_id.trim().is_empty() {
            return self
                .session_plans_by_turn
                .get(record.turn_id.trim())
                .map(String::as_str);
        }
        self.session_plan_body.as_deref()
    }

    pub fn sync(
        &mut self,
        session_id: Option<&str>,
        generation: u64,
        gate: ToolApprovalGate,
    ) -> Option<ToolApprovalLoad> {
        let session_changed = self.session_id.as_deref() != session_id;
        let server_changed = self.generation != generation;
        if session_changed || server_changed {
            let before = std::mem::take(self);
            self.session_id = session_id.map(str::to_string);
            self.generation = generation;
            self.latest_request = before.latest_request + 1;
            self.shared_deciding = before.shared_deciding;
            if !server_changed {
                self.deciding = before.deciding;
                self.answered = before.answered;
                self.unconfirmed = before.unconfirmed;
                self.read_only = before.read_only;
            }
        }
        let was_reachable = self.gate.connected && !self.gate.signed_out;
        let reachable = gate.connected && !gate.signed_out;
        self.gate = gate;
        if !reachable {
            if was_reachable {
                self.latest_request += 1;
            }
            self.verified = false;
            return None;
        }
        if was_reachable {
            return None;
        }
        self.reload()
    }

    pub fn reload(&mut self) -> Option<ToolApprovalLoad> {
        let session_id = self.session_id.clone()?;
        if !self.gate.connected || self.gate.signed_out {
            return None;
        }
        self.latest_request += 1;
        Some(ToolApprovalLoad {
            session_id,
            request: self.latest_request,
        })
    }

    pub fn retry_failed_load(&mut self) -> Option<ToolApprovalLoad> {
        (self.load_notice == Some(LOAD_FAILED))
            .then(|| self.reload())
            .flatten()
    }

    pub fn reload_for(&mut self, session_id: &str) -> Option<ToolApprovalLoad> {
        (self.session_id.as_deref() == Some(session_id))
            .then(|| self.reload())
            .flatten()
    }

    pub fn clear_for_disconnect(&mut self) {
        self.latest_request += 1;
        self.pending.clear();
        if let Ok(mut shared) = self.shared_deciding.lock() {
            for id in &self.deciding {
                shared.remove(id);
            }
        }
        self.deciding.clear();
        self.expanded.clear();
        self.notices.clear();
        self.load_notice = None;
        self.verified = false;
        self.gate.connected = false;
    }

    pub fn loaded(
        &mut self,
        load: &ToolApprovalLoad,
        result: Result<Vec<SessionToolApprovalRecord>, ToolApprovalFailure>,
    ) -> Vec<FoldedApprovalRecord> {
        if load.request != self.latest_request
            || self.session_id.as_deref() != Some(load.session_id.as_str())
        {
            return Vec::new();
        }
        let records = match result {
            Ok(records) => records,
            Err(ToolApprovalFailure::Unsupported) => {
                self.verified = true;
                self.load_notice = None;
                return Vec::new();
            }
            Err(ToolApprovalFailure::ReadOnly) => {
                self.read_only = true;
                self.load_notice = Some(READ_ONLY);
                return Vec::new();
            }
            Err(ToolApprovalFailure::SignedOut) => {
                self.load_notice = Some(SIGNED_OUT);
                return Vec::new();
            }
            Err(_) => {
                self.load_notice = Some(LOAD_FAILED);
                return Vec::new();
            }
        };
        self.verified = true;
        self.load_notice = None;
        let mut next: Vec<SessionToolApprovalRecord> = records
            .iter()
            .filter(|record| record.status == ToolApprovalStatus::Pending)
            .filter(|record| record.session_id == load.session_id)
            .cloned()
            .collect();
        next.reverse();
        for sending in self
            .pending
            .iter()
            .filter(|old| self.deciding.contains(&old.approval_id))
        {
            if next
                .iter()
                .all(|record| record.approval_id != sending.approval_id)
            {
                next.push(sending.clone());
            }
        }
        let settled = self
            .pending
            .iter()
            .filter(|old| next.iter().all(|new| new.approval_id != old.approval_id))
            .filter(|old| !self.answered.contains(&old.approval_id))
            .map(|old| {
                let now = records
                    .iter()
                    .find(|record| record.approval_id == old.approval_id);
                settled_without_answer(old, now, self.unconfirmed.contains(&old.approval_id))
            })
            .collect();
        self.expanded
            .retain(|id| next.iter().any(|record| &record.approval_id == id));
        self.notices
            .retain(|id, _| next.iter().any(|record| &record.approval_id == id));
        self.pending = next;
        settled
    }

    pub fn is_expanded(&self, item_id: &str) -> bool {
        self.pending
            .iter()
            .find(|record| item_id_of(&record.approval_id) == item_id)
            .map(|record| self.expanded.contains(&record.approval_id))
            .unwrap_or_else(|| self.expanded.contains(item_id))
    }

    pub fn toggle_expanded(&mut self, item_id: &str) -> bool {
        let key = self
            .pending
            .iter()
            .find(|record| item_id_of(&record.approval_id) == item_id)
            .map(|record| record.approval_id.clone())
            .unwrap_or_else(|| item_id.to_string());
        if !self.expanded.insert(key.clone()) {
            self.expanded.remove(&key);
        }
        true
    }

    pub fn begin(&mut self, item_id: &str, approve: bool) -> Option<SessionToolApprovalRecord> {
        if self.gate_reason().is_some() || (approve && self.stop_reason().is_some()) {
            return None;
        }
        let record = self
            .pending
            .iter()
            .find(|record| item_id_of(&record.approval_id) == item_id)?;
        if approve
            && (self.is_body_truncated(record)
                || is_tool_approval_empty_plan_with_fallback(
                    record,
                    self.fallback_plan_for_record(record),
                ))
        {
            return None;
        }
        let record = record.clone();
        if let Ok(mut shared) = self.shared_deciding.lock() {
            if shared.contains(&record.approval_id)
                || !self.deciding.insert(record.approval_id.clone())
            {
                return None;
            }
            shared.insert(record.approval_id.clone());
        } else if !self.deciding.insert(record.approval_id.clone()) {
            return None;
        }
        self.notices.remove(&record.approval_id);
        Some(record)
    }

    pub fn decided(
        &mut self,
        approval: &SessionToolApprovalRecord,
        result: Result<SessionToolApprovalRecord, ToolApprovalFailure>,
    ) -> (Option<FoldedApprovalRecord>, Option<ToolApprovalLoad>) {
        let id = approval.approval_id.as_str();
        if let Ok(mut shared) = self.shared_deciding.lock() {
            shared.remove(id);
        }
        if !self.deciding.remove(id) {
            return (None, None);
        }
        let open_here = self.session_id.as_deref() == Some(approval.session_id.as_str());
        let failure = match result {
            Ok(saved) => {
                self.answered.insert(id.to_string());
                if !open_here {
                    return (None, None);
                }
                self.pending.retain(|record| record.approval_id != id);
                self.latest_request += 1;
                let approved = matches!(
                    saved.status,
                    ToolApprovalStatus::Approved | ToolApprovalStatus::Consumed
                );
                let folded = match saved.status {
                    ToolApprovalStatus::Approved
                    | ToolApprovalStatus::Consumed
                    | ToolApprovalStatus::Denied => FoldedApprovalRecord::from_inline_decision(
                        item_id_of(id),
                        title_of(&saved, true),
                        approved,
                    ),
                    _ => settled_without_answer(approval, Some(&saved), true),
                };
                return (Some(folded), self.reload());
            }
            Err(failure) => failure,
        };
        let notice = match failure {
            ToolApprovalFailure::ReadOnly => {
                self.read_only = true;
                None
            }
            ToolApprovalFailure::Unreachable => {
                self.unconfirmed.insert(id.to_string());
                None
            }
            ToolApprovalFailure::Settled => None,
            ToolApprovalFailure::SignedOut => Some(SIGNED_OUT),
            ToolApprovalFailure::FullStop => Some(FULL_STOP),
            ToolApprovalFailure::HostHold => Some(HOST_HOLD),
            ToolApprovalFailure::MobileRisk => Some(MOBILE_RISK),
            ToolApprovalFailure::EmptyPlanApproval => Some(EMPTY_PLAN_APPROVAL),
            ToolApprovalFailure::Unsupported | ToolApprovalFailure::Rejected => Some(DECIDE_FAILED),
        };
        if !open_here {
            return (None, None);
        }
        if let Some(notice) = notice {
            self.notices.insert(id.to_string(), notice);
        }
        self.verified = false;
        (None, self.reload())
    }

    pub fn shows(&self, session_id: Option<&str>) -> bool {
        session_id.is_some()
            && self.session_id.as_deref() == session_id
            && (!self.pending.is_empty() || self.load_notice.is_some())
    }

    pub fn load_notice(&self) -> Option<&'static str> {
        self.load_notice.filter(|_| self.pending.is_empty())
    }

    pub fn cards(&self) -> Vec<ToolApprovalCard> {
        let gate_reason = self.gate_reason();
        let stop_reason = self.stop_reason();
        let read_only = self.is_read_only_view();
        let shared = self.shared_deciding.lock().ok();
        self.pending
            .iter()
            .map(|record| {
                let in_flight = self.deciding.contains(&record.approval_id)
                    || shared
                        .as_ref()
                        .is_some_and(|ids| ids.contains(&record.approval_id));
                let sending = in_flight.then_some(SENDING);
                let blocked = gate_reason.or(sending);
                let unconfirmed = self
                    .unconfirmed
                    .contains(&record.approval_id)
                    .then_some(OUTCOME_UNKNOWN);
                let expanded = self.expanded.contains(&record.approval_id);
                let (item, preview_state) = view_of(record, read_only, expanded);
                let has_hidden_bidi = has_hidden_bidi_chars(record, read_only);
                let is_plan = is_plan_tool_approval_record(record);
                let raw_input_plan = is_plan
                    .then(|| desk_protocol::extract_plan_body_from_tool_input(&record.tool_input))
                    .flatten();
                let plan_body_from_input = raw_input_plan
                    .as_deref()
                    .is_some_and(|text| !desk_protocol::is_empty_plan_body(text));
                let fallback_plan = self.fallback_plan_for_record(record);
                let raw_plan_body = if is_plan {
                    if plan_body_from_input {
                        raw_input_plan
                    } else {
                        fallback_plan.map(str::to_string).or(raw_input_plan)
                    }
                } else {
                    None
                };
                let plan_body = raw_plan_body.map(|text| {
                    if should_show_server_text(record, read_only) {
                        text
                    } else {
                        mask_secrets(&text)
                    }
                });
                let is_empty_plan =
                    is_tool_approval_empty_plan_with_fallback(record, fallback_plan);
                let security_warning = record.security_warning_text().map(|raw| {
                    let text = if should_show_server_text(record, read_only) {
                        raw.to_string()
                    } else {
                        mask_secrets(raw)
                    };
                    desk_protocol::format_visible_bidi_and_invisible(&text)
                });
                let has_hidden_bidi = has_hidden_bidi
                    || record
                        .security_warning_text()
                        .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
                    || plan_body
                        .as_deref()
                        .is_some_and(desk_protocol::contains_visible_bidi_or_invisible);
                let unblocked = blocked.is_none() && stop_reason.is_none();
                ToolApprovalCard {
                    item,
                    expires_at: Some(record.expires_at.clone()),
                    can_approve: unblocked && !preview_state.is_truncated() && !is_empty_plan,
                    can_reject: blocked.is_none(),
                    notice: blocked
                        .or(stop_reason)
                        .or_else(|| self.notices.get(&record.approval_id).copied())
                        .or(unconfirmed),
                    preview_state,
                    show_truncated_notice: unblocked && preview_state.is_truncated(),
                    has_hidden_bidi,
                    security_warning,
                    is_plan,
                    is_empty_plan,
                    plan_body,
                    plan_body_from_input,
                }
            })
            .collect()
    }

    fn is_read_only_view(&self) -> bool {
        self.read_only || self.gate.read_only || self.gate.archived
    }

    fn is_body_truncated(&self, record: &SessionToolApprovalRecord) -> bool {
        body_of(
            record,
            self.is_read_only_view(),
            self.expanded.contains(&record.approval_id),
        )
        .1
        .is_truncated()
    }

    fn gate_reason(&self) -> Option<&'static str> {
        let gate = self.gate;
        if !gate.connected {
            Some(OFFLINE)
        } else if gate.signed_out {
            Some(SIGNED_OUT)
        } else if self.read_only || gate.read_only || gate.archived {
            Some(READ_ONLY)
        } else if let Some(notice) = self.load_notice {
            Some(notice)
        } else if !self.verified {
            Some(CHECKING)
        } else {
            None
        }
    }

    fn stop_reason(&self) -> Option<&'static str> {
        if self.gate.host_hold {
            Some(HOST_HOLD)
        } else if self.gate.full_stop && !self.gate.af_bound {
            Some(FULL_STOP)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyPreviewState {
    Full,
    Truncated { hidden_chars: usize },
    Expanded,
}

impl BodyPreviewState {
    pub const fn is_truncated(self) -> bool {
        matches!(self, Self::Truncated { .. })
    }

    pub const fn shows_toggle(self) -> bool {
        !matches!(self, Self::Full)
    }

    pub const fn toggle_label(self) -> &'static str {
        match self {
            Self::Expanded => "줄여 보기",
            Self::Full | Self::Truncated { .. } => "전체 보기",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolApprovalCard {
    pub item: InboxItemView,
    pub expires_at: Option<String>,
    pub can_approve: bool,
    pub can_reject: bool,
    pub notice: Option<&'static str>,
    pub preview_state: BodyPreviewState,
    pub show_truncated_notice: bool,
    pub has_hidden_bidi: bool,
    pub security_warning: Option<String>,
    pub is_plan: bool,
    pub is_empty_plan: bool,
    pub plan_body: Option<String>,
    pub plan_body_from_input: bool,
}

impl ToolApprovalCard {
    pub fn from_inbox(item: InboxItemView, notice: Option<&'static str>) -> Self {
        let is_plan = crate::thread_pane::is_plan_approval_item(&item);
        let plan_body = is_plan.then(|| desk_protocol::extract_plan_body_from_text(&item.body));
        let is_empty_plan = is_plan
            && plan_body
                .as_deref()
                .is_none_or(desk_protocol::is_empty_plan_body);
        let has_hidden_bidi = desk_protocol::contains_visible_bidi_or_invisible(&item.title)
            || desk_protocol::contains_visible_bidi_or_invisible(&item.body)
            || plan_body
                .as_deref()
                .is_some_and(desk_protocol::contains_visible_bidi_or_invisible);
        Self {
            item,
            expires_at: None,
            can_approve: notice.is_none() && !is_empty_plan,
            can_reject: notice.is_none(),
            notice,
            preview_state: BodyPreviewState::Full,
            show_truncated_notice: false,
            has_hidden_bidi,
            security_warning: None,
            is_plan,
            is_empty_plan,
            plan_body,
            plan_body_from_input: false,
        }
    }
}

pub(crate) fn is_plan_tool_approval_record(record: &SessionToolApprovalRecord) -> bool {
    let lower = record.tool_name.trim().to_ascii_lowercase();
    lower == "exitplanmode"
        || lower == "exit_plan_mode"
        || lower.contains("exitplanmode")
        || lower.contains("plan approval")
        || lower.contains("계획 승인")
        || lower.contains("계획 준비")
}

pub(crate) fn is_tool_approval_empty_plan_with_fallback(
    record: &SessionToolApprovalRecord,
    fallback_plan: Option<&str>,
) -> bool {
    if !is_plan_tool_approval_record(record) {
        return false;
    }
    if let Some(body) = desk_protocol::extract_plan_body_from_tool_input(&record.tool_input)
        && !desk_protocol::is_empty_plan_body(&body)
    {
        return false;
    }
    fallback_plan.is_none_or(desk_protocol::is_empty_plan_body)
}

pub(crate) fn time_left_ko(expires_at: &str, now_ms: i64) -> Option<String> {
    let left_ms = crate::usage_overlay::parse_rfc3339_ms(expires_at)? - now_ms;
    match (left_ms + 999).div_euclid(1_000) {
        ..=0 => None,
        seconds @ 1..60 => Some(format!("{seconds}초 남음")),
        seconds => Some(format!("{}분 남음", seconds / 60)),
    }
}

pub(crate) fn can_begin_inbox_tool_approval_with_turn_plans(
    records: &[SessionToolApprovalRecord],
    expanded_ids: &HashSet<String>,
    approval_id: &str,
    read_only: bool,
    approve: bool,
    session_plans: &HashMap<String, String>,
    session_plans_by_turn: &HashMap<String, HashMap<String, String>>,
    turn_scoped_sessions: &HashSet<String>,
) -> bool {
    let Some(record) = records
        .iter()
        .find(|record| record.approval_id == approval_id)
    else {
        return false;
    };
    if !approve {
        return true;
    }
    let fallback_plan =
        if turn_scoped_sessions.contains(&record.session_id) && !record.turn_id.trim().is_empty() {
            session_plans_by_turn
                .get(&record.session_id)
                .and_then(|turns| turns.get(record.turn_id.trim()))
                .map(String::as_str)
        } else {
            session_plans.get(&record.session_id).map(String::as_str)
        };
    if is_tool_approval_empty_plan_with_fallback(record, fallback_plan) {
        return false;
    }
    !body_of(record, read_only, expanded_ids.contains(approval_id))
        .1
        .is_truncated()
}

#[cfg(test)]
pub(crate) fn can_begin_inbox_tool_approval_with_plans(
    records: &[SessionToolApprovalRecord],
    expanded_ids: &HashSet<String>,
    approval_id: &str,
    read_only: bool,
    approve: bool,
    session_plans: &HashMap<String, String>,
) -> bool {
    let empty_turns = HashMap::new();
    let empty_scoped = HashSet::new();
    can_begin_inbox_tool_approval_with_turn_plans(
        records,
        expanded_ids,
        approval_id,
        read_only,
        approve,
        session_plans,
        &empty_turns,
        &empty_scoped,
    )
}

#[cfg(test)]
pub(crate) fn can_begin_inbox_tool_approval(
    records: &[SessionToolApprovalRecord],
    expanded_ids: &HashSet<String>,
    approval_id: &str,
    read_only: bool,
    approve: bool,
) -> bool {
    let empty = HashMap::new();
    can_begin_inbox_tool_approval_with_plans(
        records,
        expanded_ids,
        approval_id,
        read_only,
        approve,
        &empty,
    )
}

pub fn is_tool_approval_item(item_id: &str) -> bool {
    item_id.starts_with(ITEM_PREFIX)
}

fn item_id_of(approval_id: &str) -> String {
    format!("{ITEM_PREFIX}{approval_id}")
}

fn settled_without_answer(
    old: &SessionToolApprovalRecord,
    now: Option<&SessionToolApprovalRecord>,
    sent_here: bool,
) -> FoldedApprovalRecord {
    let item_id = item_id_of(&old.approval_id);
    let title = title_of(now.unwrap_or(old), true);
    let handled = if sent_here {
        title.clone()
    } else {
        format!("다른 기기에서 처리 · {title}")
    };
    let Some(now) = now else {
        return FoldedApprovalRecord::with_outcome(
            item_id,
            title,
            FoldedApprovalDecision::Unknown,
            ApprovalOutcome::OutcomeUnknown,
        );
    };
    match now.status {
        ToolApprovalStatus::Approved | ToolApprovalStatus::Consumed => {
            FoldedApprovalRecord::from_inline_decision(item_id, handled, true)
        }
        ToolApprovalStatus::Denied => {
            FoldedApprovalRecord::from_inline_decision(item_id, handled, false)
        }
        ToolApprovalStatus::Expired => {
            let reason = match now.decision_reason.as_deref() {
                Some("expired") => Some("승인 시간 지남"),
                Some("provider_timeout") => Some("시간이 지나 CLI가 취소"),
                Some("tool_ended") => Some("도구가 먼저 끝남"),
                Some("estop_active") => Some("전체 정지"),
                Some("turn_cancelled") => Some("대화 멈춤"),
                Some("server_restarted") => Some("서버 다시 시작"),
                Some("process_exited") => Some("실행이 먼저 끝남"),
                _ => None,
            };
            FoldedApprovalRecord::with_outcome(
                item_id,
                title,
                FoldedApprovalDecision::Unknown,
                ApprovalOutcome::not_run(reason.map(str::to_string)),
            )
        }
        ToolApprovalStatus::Pending | ToolApprovalStatus::Unknown => {
            FoldedApprovalRecord::with_outcome(
                item_id,
                title,
                FoldedApprovalDecision::Unknown,
                ApprovalOutcome::OutcomeUnknown,
            )
        }
    }
}

pub(crate) fn displayed_tool_name(record: &SessionToolApprovalRecord, read_only: bool) -> String {
    let raw = if should_show_server_text(record, read_only) {
        record.tool_name.clone()
    } else {
        mask_secrets(&record.tool_name)
    };
    desk_protocol::format_visible_bidi_and_invisible(&raw)
}

fn title_of(record: &SessionToolApprovalRecord, read_only: bool) -> String {
    format!(
        "{} · 위험도 {}",
        displayed_tool_name(record, read_only),
        record.risk_level.label_ko()
    )
}

fn view_of(
    record: &SessionToolApprovalRecord,
    read_only: bool,
    expanded: bool,
) -> (InboxItemView, BodyPreviewState) {
    let (body, preview_state) = body_of(record, read_only, expanded);
    let view = InboxItemView {
        id: item_id_of(&record.approval_id),
        kind: "approval".to_string(),
        status: "open".to_string(),
        priority: record.risk_level.as_str().to_string(),
        title: title_of(record, read_only),
        body,
        project_id: record.project_id.clone(),
        session_id: Some(record.session_id.clone()),
        request_id: Some(record.request_id.clone()),
        is_factory_paused: false,
    };
    (view, preview_state)
}

pub(crate) fn mask_tool_input_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let masked = map
                .iter()
                .map(|(key, val)| {
                    let next = if is_secret_key(key) {
                        Value::String(SECRET_MASK.to_string())
                    } else {
                        mask_tool_input_value(val)
                    };
                    (key.clone(), next)
                })
                .collect();
            Value::Object(masked)
        }
        Value::Array(items) => {
            let mut hide_next = false;
            let mut masked = Vec::with_capacity(items.len());
            for item in items {
                if hide_next {
                    hide_next = item.as_str().is_some_and(is_secret_flag);
                    masked.push(Value::String(SECRET_MASK.to_string()));
                } else if let Value::String(text) = item {
                    if is_secret_flag(text) {
                        masked.push(Value::String(text.clone()));
                        hide_next = true;
                    } else {
                        masked.push(Value::String(mask_secrets(text)));
                    }
                } else {
                    masked.push(mask_tool_input_value(item));
                }
            }
            Value::Array(masked)
        }
        Value::String(text) => Value::String(mask_secrets(text)),
        other => other.clone(),
    }
}

pub(crate) fn preview_with_limit(text: &str, expanded: bool) -> (String, BodyPreviewState) {
    let total = text.chars().count();
    if total <= BODY_CHAR_LIMIT {
        return (text.to_string(), BodyPreviewState::Full);
    }
    if expanded {
        return (text.to_string(), BodyPreviewState::Expanded);
    }
    let hidden_chars = total - BODY_CHAR_LIMIT;
    let head: String = text.chars().take(BODY_CHAR_LIMIT).collect();
    (
        format!("{head}\n… 줄인 {hidden_chars}자"),
        BodyPreviewState::Truncated { hidden_chars },
    )
}

#[cfg(test)]
pub(crate) fn truncate_preview(text: &str) -> String {
    preview_with_limit(text, false).0
}

#[cfg(test)]
pub(crate) fn format_tool_input_preview(value: &Value) -> String {
    let masked = mask_tool_input_value(value);
    let raw = serde_json::to_string(&masked).unwrap_or_default();
    truncate_preview(&raw)
}

fn should_show_server_text(record: &SessionToolApprovalRecord, read_only: bool) -> bool {
    record.status == ToolApprovalStatus::Pending && !read_only
}

fn raw_body_text(record: &SessionToolApprovalRecord, read_only: bool) -> String {
    let mut lines: Vec<String> = record.notice.iter().cloned().collect();
    let masked;
    let input = if should_show_server_text(record, read_only) {
        &record.tool_input
    } else {
        masked = mask_tool_input_value(&record.tool_input);
        &masked
    };
    match input {
        Value::Object(fields) => {
            let text = |key: &&str| fields.get(*key).and_then(Value::as_str);
            lines.extend(
                COMMAND_KEYS
                    .iter()
                    .filter_map(text)
                    .map(|v| format!("$ {v}")),
            );
            lines.extend(
                PATH_KEYS
                    .iter()
                    .filter_map(text)
                    .map(|v| format!("파일: {v}")),
            );
            for (key, value) in fields {
                let shown =
                    COMMAND_KEYS.contains(&key.as_str()) || PATH_KEYS.contains(&key.as_str());
                if shown && value.is_string() {
                    continue;
                }
                lines.push(match value.as_str() {
                    Some(plain) => format!("{key}: {plain}"),
                    None => format!("{key}: {value}"),
                });
            }
        }
        Value::Null => {}
        other => lines.push(other.to_string()),
    }
    if let Some(cwd) = record.execution_cwd.as_deref() {
        lines.push(format!("실행 폴더: {}", mask_secrets(cwd)));
    }
    lines.join("\n")
}

pub(crate) fn has_hidden_bidi_chars(record: &SessionToolApprovalRecord, read_only: bool) -> bool {
    let raw_name = if should_show_server_text(record, read_only) {
        record.tool_name.clone()
    } else {
        mask_secrets(&record.tool_name)
    };
    desk_protocol::contains_visible_bidi_or_invisible(&raw_name)
        || desk_protocol::contains_visible_bidi_or_invisible(&raw_body_text(record, read_only))
}

pub(crate) fn body_of(
    record: &SessionToolApprovalRecord,
    read_only: bool,
    expanded: bool,
) -> (String, BodyPreviewState) {
    let visible =
        desk_protocol::format_visible_bidi_and_invisible(&raw_body_text(record, read_only));
    preview_with_limit(&visible, expanded)
}

#[cfg(test)]
#[path = "session_tool_approvals_tests.rs"]
mod tests;
