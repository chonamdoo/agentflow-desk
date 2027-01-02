use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use desk_protocol::orchestration::swarm_batches::{SwarmDecision, validate_swarm_action_key};
use desk_protocol::orchestration::{
    SwarmBatchDecisionAction, SwarmBatchDecisionResponse, SwarmBatchDetail, SwarmBatchListResponse,
    SwarmBatchRealtimeEvent, SwarmBatchRetryResponse, SwarmBatchSliceDetail, SwarmBatchSliceStatus,
    SwarmBatchState, SwarmBatchWarning,
};
use desk_protocol::{
    DeskError, HostMode, InboxItem, InboxItemKind, InboxItemStatus, validate_question_schema,
    validate_session_question_identifier,
};

use crate::features::workflows::plan_workflow::{PlanWorkflowText, explain_plan_refusal};
use crate::session_question_card::SessionQuestionMeta;
use crate::theme::StatusTone;
use crate::ui_components::nara::NaraDisplayLang;

const MAX_OBSERVED_BATCHES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwarmActionGuardInput {
    pub connected: bool,
    pub host_mode: HostMode,
    pub can_start_work: bool,
    pub bots_estop: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmActionNotice {
    pub message: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SwarmActionNoticeSource {
    DecisionDispatch {
        code: String,
        message: String,
        started_count: usize,
    },
    RetryDispatch {
        code: String,
        message: String,
        retried: usize,
        preserved: usize,
        unknown: usize,
    },
    PlanRefusal {
        code: String,
        raw: String,
        after_approval: bool,
    },
}

fn format_retry_summary(
    retried: usize,
    preserved: usize,
    unknown: usize,
    lang: NaraDisplayLang,
) -> String {
    match lang {
        NaraDisplayLang::Ko => {
            format!("재시도 {retried}건 · 유지 {preserved}건 · 확인 필요 {unknown}건")
        }
        NaraDisplayLang::En => {
            format!("Retried {retried} · Preserved {preserved} · Needs check {unknown}")
        }
    }
}

impl SwarmActionNoticeSource {
    fn format(&self, lang: NaraDisplayLang) -> SwarmActionNotice {
        let message = match self {
            Self::DecisionDispatch {
                code,
                message,
                started_count,
            } => {
                let detail = explain_plan_refusal(code, message, true, lang)
                    .unwrap_or_else(|| message.clone());
                match lang {
                    NaraDisplayLang::Ko => format!(
                        "일부 작업 시작에 실패했어요 ({code}): {detail} (시작됨 {started_count}건)"
                    ),
                    NaraDisplayLang::En => format!(
                        "Some tasks failed to start ({code}): {detail} (started {started_count})"
                    ),
                }
            }
            Self::RetryDispatch {
                code,
                message,
                retried,
                preserved,
                unknown,
            } => {
                let summary = format_retry_summary(*retried, *preserved, *unknown, lang);
                let detail = explain_plan_refusal(code, message, true, lang)
                    .unwrap_or_else(|| message.clone());
                match lang {
                    NaraDisplayLang::Ko => {
                        format!("재시도 중 오류가 발생했어요 ({code}): {detail} · {summary}")
                    }
                    NaraDisplayLang::En => format!("Retry failed ({code}): {detail} · {summary}"),
                }
            }
            Self::PlanRefusal {
                code,
                raw,
                after_approval,
            } => explain_plan_refusal(code, raw, *after_approval, lang)
                .unwrap_or_else(|| raw.clone()),
        };
        SwarmActionNotice {
            message,
            is_error: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmDecisionRequest {
    pub project_id: String,
    pub batch_id: String,
    pub plan_sha: String,
    pub action: SwarmBatchDecisionAction,
    pub generation: u64,
    pub compositions_shown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmRetryRequest {
    pub project_id: String,
    pub batch_id: String,
    pub plan_sha: String,
    pub slice_refs: Vec<String>,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwarmRealtimeEffect {
    RefreshActiveProject {
        project_id: String,
        generation: u64,
        epoch: u64,
    },
    IgnoredDifferentProject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedSliceQuestion {
    pub(crate) meta: SessionQuestionMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwarmBadgePresentation {
    pub glyph: &'static str,
    pub label: &'static str,
    pub tone: StatusTone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmSlicePresentation {
    pub slice_ref: String,
    pub slice_id: String,
    pub title: String,
    pub badge: SwarmBadgePresentation,
    pub waiting_for_answer: bool,
    pub owned_paths: Vec<String>,
    pub actual_changed_paths: Vec<String>,
    pub attempt_count: u32,
    pub acceptance_command: String,
    pub model_summary: String,
    pub workflow: Option<PlanWorkflowText>,
    pub af_run_id: Option<String>,
    pub retryable: bool,
    pub selected_for_retry: bool,
    pub unknown_submission: bool,
    pub scope_drift_count: usize,
    pub linked_questions: Vec<LinkedSliceQuestion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmBatchPresentation {
    pub batch_id: String,
    pub plan_sha: String,
    pub state: SwarmBatchState,
    pub title: &'static str,
    pub badge: SwarmBadgePresentation,
    pub is_proposed: bool,
    pub can_approve: bool,
    pub can_reject: bool,
    pub integration_ready: bool,
    pub integration_label: &'static str,
    pub integration_tone: StatusTone,
    pub completion_withheld_reason: Option<String>,
    pub unknown_count: usize,
    pub excluded_cancelled_count: usize,
    pub bulk_retry_refs: Vec<String>,
    pub selected_retry_refs: Vec<String>,
    pub slices: Vec<SwarmSlicePresentation>,
    pub unlinked_open_project_questions: usize,
    pub warnings: Vec<SwarmBatchWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ObservedBatchRecord {
    batch_id: String,
    plan_sha: String,
    state: SwarmBatchState,
    seq: u64,
    from_realtime: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct OpenProjectQuestionKey {
    inbox_id: String,
    session_id: String,
    request_id: String,
    item_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct SwarmBatchesState {
    active_project_id: Option<String>,
    project_generation: u64,
    sync_epoch_by_project: HashMap<String, u64>,
    observed_by_project: HashMap<String, Vec<ObservedBatchRecord>>,
    batches: Vec<SwarmBatchDetail>,
    selected_batch_id: Option<String>,
    selected_retry_refs_by_key: HashMap<String, BTreeSet<String>>,
    pm_override_retry_refs_by_key: HashMap<String, BTreeSet<String>>,
    in_flight_batches: BTreeSet<String>,
    loading: bool,
    unsupported_server: bool,
    load_error: Option<String>,
    display_lang: NaraDisplayLang,
    action_notice: Option<SwarmActionNotice>,
    action_notice_source: Option<SwarmActionNoticeSource>,
    latest_applied_list_epoch: u64,
    realtime_refresh_required_epoch: Option<u64>,
    question_refresh_in_flight_epoch: Option<u64>,
    pending_question_refresh: bool,
    last_synced_question_keys: Option<BTreeSet<OpenProjectQuestionKey>>,
}

fn extract_af_body_triple(item: &InboxItem) -> Option<(&str, &str, &str)> {
    let body = item
        .resolution
        .as_ref()?
        .get("af")?
        .get("body")?
        .as_object()?;
    let project = body.get("project").and_then(serde_json::Value::as_str)?;
    let run = body.get("run").and_then(serde_json::Value::as_str)?;
    let action_key = body.get("action_key").and_then(serde_json::Value::as_str)?;
    Some((project, run, action_key))
}

fn parse_valid_project_af_decision(project_id: &str, item: &InboxItem) -> Option<SwarmDecision> {
    if !item.is_af_managed()
        || item.kind != InboxItemKind::Question
        || item.status != InboxItemStatus::Open
        || item.project_id.as_deref() != Some(project_id)
    {
        return None;
    }
    let decision = SwarmDecision::from_inbox(item)?;
    if decision.inbox_id != item.id || decision.project_id != project_id {
        return None;
    }
    validate_session_question_identifier(&decision.inbox_id, "inboxId").ok()?;
    validate_session_question_identifier(&decision.run_id, "afRunId").ok()?;
    validate_swarm_action_key(&decision.action_key)?;
    if decision.prompt.id != "decision" {
        return None;
    }
    validate_question_schema(std::slice::from_ref(&decision.prompt)).ok()?;
    Some(decision)
}

fn decision_to_question_meta(item: &InboxItem, decision: &SwarmDecision) -> SessionQuestionMeta {
    SessionQuestionMeta {
        inbox_id: item.id.clone(),
        session_id: decision.run_id.clone(),
        request_id: decision.action_key.clone(),
        item_id: decision.action_key.clone(),
        title: item.title.clone(),
        body: item.body.clone().unwrap_or_default(),
        questions: vec![decision.prompt.clone()],
    }
}

fn collect_open_project_question_keys(
    project_id: &str,
    inbox: &[InboxItem],
) -> BTreeSet<OpenProjectQuestionKey> {
    let Ok(project_id) = validate_session_question_identifier(project_id, "projectId") else {
        return BTreeSet::new();
    };
    let mut keys = BTreeSet::new();
    for item in inbox {
        let Some(decision) = parse_valid_project_af_decision(project_id, item) else {
            continue;
        };
        keys.insert(OpenProjectQuestionKey {
            inbox_id: decision.inbox_id,
            session_id: decision.run_id,
            request_id: decision.action_key.clone(),
            item_id: decision.action_key,
        });
    }
    keys
}

fn batch_selection_key(project_id: &str, batch_id: &str) -> String {
    format!("{project_id}::{batch_id}")
}

fn is_unsupported_error(err: &DeskError) -> bool {
    matches!(
        err,
        DeskError::HttpStatus {
            status: 404 | 405 | 501,
            ..
        }
    )
}

fn is_detail_not_found_error(err: &DeskError) -> bool {
    matches!(err, DeskError::HttpStatus { status: 404, .. })
}

fn is_detail_unsupported_error(err: &DeskError) -> bool {
    matches!(
        err,
        DeskError::HttpStatus {
            status: 405 | 501,
            ..
        }
    )
}

fn allows_batch_retry(state: SwarmBatchState) -> bool {
    matches!(
        state,
        SwarmBatchState::Active | SwarmBatchState::PartialFailure | SwarmBatchState::Conflict
    )
}

fn extract_error_code_and_message(message: &str) -> Option<(String, String)> {
    let val = serde_json::from_str::<serde_json::Value>(message).ok()?;
    let code = val
        .get("code")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("code"))
                .and_then(serde_json::Value::as_str)
        })?;
    let raw = val
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| val.get("message").and_then(serde_json::Value::as_str))
        .unwrap_or_default();
    Some((code.to_string(), raw.to_string()))
}

fn extract_plan_refusal(err: &DeskError, after_approval: bool) -> Option<(String, String, bool)> {
    let DeskError::HttpStatus { message, .. } = err else {
        return None;
    };
    let (code, raw) = extract_error_code_and_message(message)?;
    explain_plan_refusal(&code, &raw, after_approval, NaraDisplayLang::Ko)?;
    Some((code, raw, after_approval))
}

pub fn format_swarm_error_ko(err: &DeskError) -> String {
    match err {
        DeskError::SessionRevoked => "인증이 만료되어 요청을 보낼 수 없어요.".to_string(),
        DeskError::HttpStatus { status, message } => {
            if let Some((code, raw)) = extract_error_code_and_message(message) {
                if let Some(text) = explain_plan_refusal(&code, &raw, false, NaraDisplayLang::Ko) {
                    return text;
                }
                match code.as_str() {
                    "owner_required" => {
                        return "소유자 권한이 있는 요청만 승인·거절·재시도할 수 있어요."
                            .to_string();
                    }
                    "plan_sha_mismatch" => {
                        return "계획이 변경되어 오래된 요청을 거절했어요. 최신 계획을 다시 확인해 주세요."
                            .to_string();
                    }
                    "plan_already_consumed" => {
                        return "이미 처리된 계획이에요. 최신 상태를 다시 확인해 주세요."
                            .to_string();
                    }
                    "slice_status_unknown" => {
                        return "제출 여부가 확정되지 않은 작업은 서버 확인 전까지 재전송할 수 없어요."
                            .to_string();
                    }
                    "slice_already_succeeded" => {
                        return "이미 완료되었거나 실행 중인 작업은 다시 시작하지 않아요."
                            .to_string();
                    }
                    "scope_measurement_degraded" => {
                        return "범위 측정이 불안정해 실행과 통합을 보류했어요.".to_string();
                    }
                    "estop_active" | "global_hold_active" | "boot_hold_active" => {
                        return "안전 보류가 활성화되어 실행을 중단했어요.".to_string();
                    }
                    "safe_read_only" | "readonly_forbidden" => {
                        return "읽기 전용 상태에서는 실행할 수 없어요.".to_string();
                    }
                    _ => {}
                }
            }
            match *status {
                403 => "권한이 없어 요청이 거절되었어요.".to_string(),
                404 | 405 | 501 => "이 서버는 묶음 작업 API를 지원하지 않아요.".to_string(),
                409 => "상태가 변경되어 요청을 처리할 수 없어요. 새로고침해 주세요.".to_string(),
                503 => "서버가 현재 작업을 시작할 수 없는 상태예요.".to_string(),
                code => format!("서버 요청에 실패했어요 (HTTP {code})."),
            }
        }
        DeskError::InvalidConfig(msg) => format!("잘못된 요청이에요: {msg}"),
        DeskError::Transport(_) => {
            "서버와 연결할 수 없어요. 연결 상태를 확인해 주세요.".to_string()
        }
        DeskError::Protocol(_) | DeskError::Decode(_) => {
            "서버 응답 형식을 확인할 수 없어요.".to_string()
        }
        _ => "묶음 작업 요청을 처리하지 못했어요.".to_string(),
    }
}

fn should_accept_observation(
    prev: Option<&ObservedBatchRecord>,
    next: &ObservedBatchRecord,
    read_epoch: Option<u64>,
) -> bool {
    let Some(prev) = prev else {
        return true;
    };
    if prev.state == SwarmBatchState::Rejected {
        return false;
    }
    if prev.state != SwarmBatchState::Proposed && next.state == SwarmBatchState::Proposed {
        return false;
    }
    if !next.from_realtime && read_epoch.is_some_and(|epoch| epoch < prev.seq) {
        return false;
    }
    true
}

fn record_observation(records: &mut Vec<ObservedBatchRecord>, next: ObservedBatchRecord) {
    records.retain(|entry| entry.batch_id != next.batch_id);
    records.push(next);
    while records.len() > MAX_OBSERVED_BATCHES {
        if let Some(idx) = records
            .iter()
            .position(|entry| entry.state != SwarmBatchState::Rejected)
        {
            records.remove(idx);
        } else {
            records.remove(0);
        }
    }
}

fn reconcile_batch_with_observation(
    mut batch: SwarmBatchDetail,
    obs: Option<&ObservedBatchRecord>,
    read_epoch: Option<u64>,
) -> SwarmBatchDetail {
    let Some(obs) = obs else {
        return batch;
    };
    if obs.state == SwarmBatchState::Rejected && batch.state != SwarmBatchState::Rejected {
        batch.state = SwarmBatchState::Rejected;
        return batch;
    }
    if batch.state == SwarmBatchState::Proposed && obs.state != SwarmBatchState::Proposed {
        batch.state = obs.state;
        return batch;
    }
    if obs.from_realtime
        && read_epoch.is_some_and(|epoch| epoch < obs.seq)
        && obs.state != SwarmBatchState::Proposed
        && batch.state != obs.state
    {
        batch.state = obs.state;
    }
    batch
}

pub enum SwarmReviseFinishOutcome {
    Applied(Option<(String, u64, u64)>),
    Failed(String),
    Stale,
}

impl SwarmBatchesState {
    pub fn active_project_id(&self) -> Option<&str> {
        self.active_project_id.as_deref()
    }

    pub fn project_generation(&self) -> u64 {
        self.project_generation
    }

    pub fn sync_epoch(&self, project_id: &str) -> u64 {
        self.sync_epoch_by_project
            .get(project_id)
            .copied()
            .unwrap_or(0)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn batches(&self) -> &[SwarmBatchDetail] {
        &self.batches
    }

    pub fn visible_batches(&self) -> Vec<&SwarmBatchDetail> {
        let mut visible: Vec<&SwarmBatchDetail> = self
            .batches
            .iter()
            .filter(|batch| {
                batch.state.is_visible_in_review() && batch.state != SwarmBatchState::Completed
            })
            .collect();
        visible.extend(
            self.batches
                .iter()
                .filter(|batch| batch.state == SwarmBatchState::Completed),
        );
        visible
    }

    pub fn selected_batch_id(&self) -> Option<&str> {
        self.selected_batch_id.as_deref()
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn is_unsupported_server(&self) -> bool {
        self.unsupported_server
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn action_notice(&self) -> Option<&SwarmActionNotice> {
        self.action_notice.as_ref()
    }

    pub fn set_display_lang(&mut self, lang: NaraDisplayLang) -> bool {
        if self.display_lang == lang {
            return false;
        }
        self.display_lang = lang;
        if let Some(source) = &self.action_notice_source {
            self.action_notice = Some(source.format(lang));
        }
        true
    }

    fn clear_action_notice(&mut self) {
        self.action_notice = None;
        self.action_notice_source = None;
    }

    fn set_plain_action_notice(&mut self, message: String, is_error: bool) {
        self.action_notice = Some(SwarmActionNotice { message, is_error });
        self.action_notice_source = None;
    }

    fn set_sourced_action_notice(&mut self, source: SwarmActionNoticeSource) {
        self.action_notice = Some(source.format(self.display_lang));
        self.action_notice_source = Some(source);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn has_in_flight(&self) -> bool {
        !self.in_flight_batches.is_empty()
    }

    pub fn reset_for_connection(&mut self) {
        self.project_generation = self.project_generation.saturating_add(1);
        self.sync_epoch_by_project.clear();
        self.observed_by_project.clear();
        self.batches.clear();
        self.selected_batch_id = None;
        self.selected_retry_refs_by_key.clear();
        self.pm_override_retry_refs_by_key.clear();
        self.in_flight_batches.clear();
        self.loading = false;
        self.unsupported_server = false;
        self.load_error = None;
        self.clear_action_notice();
        self.latest_applied_list_epoch = 0;
        self.realtime_refresh_required_epoch = None;
        self.question_refresh_in_flight_epoch = None;
        self.pending_question_refresh = false;
        self.last_synced_question_keys = None;
    }

    pub fn select_project(&mut self, project_id: Option<String>) -> Option<(String, u64, u64)> {
        let normalized = project_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        if self.active_project_id == normalized {
            return None;
        }
        self.project_generation = self.project_generation.saturating_add(1);
        self.active_project_id = normalized.clone();
        self.batches.clear();
        self.selected_batch_id = None;
        self.in_flight_batches.clear();
        self.unsupported_server = false;
        self.load_error = None;
        self.clear_action_notice();
        self.latest_applied_list_epoch = 0;
        self.realtime_refresh_required_epoch = None;
        self.question_refresh_in_flight_epoch = None;
        self.pending_question_refresh = false;
        self.last_synced_question_keys = None;
        if let Some(pid) = normalized {
            self.loading = true;
            let epoch = self.bump_epoch(&pid);
            Some((pid, self.project_generation, epoch))
        } else {
            self.loading = false;
            None
        }
    }

    pub fn begin_refresh_active(&mut self) -> Option<(String, u64, u64)> {
        let pid = self.active_project_id.clone()?;
        let epoch = self.bump_epoch(&pid);
        self.loading = true;
        self.question_refresh_in_flight_epoch = None;
        self.pending_question_refresh = false;
        Some((pid, self.project_generation, epoch))
    }

    pub fn seed_open_question_keys(&mut self, inbox: &[InboxItem]) {
        self.last_synced_question_keys = self
            .active_project_id
            .as_deref()
            .map(|pid| collect_open_project_question_keys(pid, inbox));
    }

    pub fn sync_open_questions(
        &mut self,
        inbox: &[InboxItem],
        connected: bool,
    ) -> Option<(String, u64, u64)> {
        let pid = self.active_project_id.clone()?;
        let next_keys = collect_open_project_question_keys(&pid, inbox);
        let changed = match self.last_synced_question_keys.as_ref() {
            Some(prev) => prev != &next_keys,
            None => !next_keys.is_empty(),
        };
        self.last_synced_question_keys = Some(next_keys);
        if !changed || !connected || self.unsupported_server {
            return None;
        }
        if self.loading || self.question_refresh_in_flight_epoch.is_some() {
            self.pending_question_refresh = true;
            return None;
        }
        let epoch = self.bump_epoch(&pid);
        self.question_refresh_in_flight_epoch = Some(epoch);
        Some((pid, self.project_generation, epoch))
    }

    pub fn take_pending_question_refresh(&mut self, connected: bool) -> Option<(String, u64, u64)> {
        if !self.pending_question_refresh {
            return None;
        }
        self.pending_question_refresh = false;
        if !connected
            || self.unsupported_server
            || self.loading
            || self.question_refresh_in_flight_epoch.is_some()
            || self.load_error.is_some()
        {
            return None;
        }
        let pid = self.active_project_id.clone()?;
        let epoch = self.bump_epoch(&pid);
        self.question_refresh_in_flight_epoch = Some(epoch);
        Some((pid, self.project_generation, epoch))
    }

    pub fn select_batch(&mut self, batch_id: &str) {
        let trimmed = batch_id.trim();
        if trimmed.is_empty() {
            return;
        }
        if self
            .batches
            .iter()
            .any(|b| b.batch_id == trimmed && b.state.is_visible_in_review())
        {
            self.selected_batch_id = Some(trimmed.to_string());
        }
    }

    pub fn toggle_retry_slice_ref(&mut self, batch_id: &str, slice_ref: &str) -> bool {
        self.toggle_retry_slice_ref_with_override(batch_id, slice_ref, None)
    }

    pub fn toggle_retry_slice_ref_with_override(
        &mut self,
        batch_id: &str,
        slice_ref: &str,
        retryable_override: Option<bool>,
    ) -> bool {
        let Some(project_id) = self.active_project_id.clone() else {
            return false;
        };
        let trimmed_ref = slice_ref.trim();
        if trimmed_ref.is_empty() {
            return false;
        }
        let Some(batch) = self.batches.iter().find(|b| b.batch_id == batch_id) else {
            return false;
        };
        let Some(slice) = batch
            .slices
            .iter()
            .find(|s| s.slice_ref.trim() == trimmed_ref)
        else {
            return false;
        };
        let allowed = match retryable_override {
            Some(v) => v,
            None => allows_batch_retry(batch.state) && slice.is_retry_eligible(),
        };
        if !allowed {
            return false;
        }
        let key = batch_selection_key(&project_id, batch_id);
        let set = self
            .selected_retry_refs_by_key
            .entry(key.clone())
            .or_default();
        if !set.remove(trimmed_ref) {
            set.insert(trimmed_ref.to_string());
            if retryable_override == Some(true) {
                self.pm_override_retry_refs_by_key
                    .entry(key)
                    .or_default()
                    .insert(trimmed_ref.to_string());
            }
        } else if let Some(overrides) = self.pm_override_retry_refs_by_key.get_mut(&key) {
            overrides.remove(trimmed_ref);
        }
        true
    }

    pub fn active_selected_retry_refs_by_batch(&self) -> HashMap<String, BTreeSet<String>> {
        let Some(project_id) = self.active_project_id.as_deref() else {
            return HashMap::new();
        };
        let mut out = HashMap::new();
        for batch in &self.batches {
            let key = batch_selection_key(project_id, &batch.batch_id);
            if let Some(selected) = self.selected_retry_refs_by_key.get(&key)
                && !selected.is_empty()
            {
                out.insert(batch.batch_id.clone(), selected.clone());
            }
        }
        out
    }

    pub fn selected_retry_refs_for(&self, batch: &SwarmBatchDetail) -> Vec<String> {
        if !allows_batch_retry(batch.state) {
            return Vec::new();
        }
        let Some(project_id) = self.active_project_id.as_deref() else {
            return Vec::new();
        };
        let key = batch_selection_key(project_id, &batch.batch_id);
        let Some(selected) = self.selected_retry_refs_by_key.get(&key) else {
            return Vec::new();
        };
        batch
            .slices
            .iter()
            .filter(|s| s.is_retry_eligible())
            .filter_map(|s| {
                let r = s.slice_ref.trim();
                selected.contains(r).then(|| r.to_string())
            })
            .collect()
    }

    pub fn apply_list_result(
        &mut self,
        project_id: &str,
        generation: u64,
        read_epoch: u64,
        result: Result<SwarmBatchListResponse, DeskError>,
    ) -> bool {
        if self.active_project_id.as_deref() != Some(project_id)
            || generation != self.project_generation
            || read_epoch < self.latest_applied_list_epoch
        {
            return false;
        }
        self.latest_applied_list_epoch = read_epoch;
        self.loading = false;
        if self
            .question_refresh_in_flight_epoch
            .is_some_and(|in_flight| read_epoch >= in_flight)
        {
            self.question_refresh_in_flight_epoch = None;
        }
        match result {
            Ok(response) => {
                if self
                    .realtime_refresh_required_epoch
                    .is_some_and(|required| read_epoch >= required)
                {
                    self.realtime_refresh_required_epoch = None;
                }
                self.unsupported_server = false;
                self.load_error = None;
                let observed = self
                    .observed_by_project
                    .entry(project_id.to_string())
                    .or_default();
                let mut reconciled = Vec::with_capacity(response.batches.len());
                for batch in response.batches {
                    let existing = observed
                        .iter()
                        .find(|entry| entry.batch_id == batch.batch_id);
                    let next_batch =
                        reconcile_batch_with_observation(batch, existing, Some(read_epoch));
                    if next_batch.state != SwarmBatchState::Proposed {
                        let candidate = ObservedBatchRecord {
                            batch_id: next_batch.batch_id.clone(),
                            plan_sha: next_batch.plan_sha.clone(),
                            state: next_batch.state,
                            seq: read_epoch,
                            from_realtime: false,
                        };
                        let prev = observed
                            .iter()
                            .find(|entry| entry.batch_id == candidate.batch_id);
                        if should_accept_observation(prev, &candidate, Some(read_epoch)) {
                            record_observation(observed, candidate);
                        }
                    }
                    reconciled.push(next_batch);
                }
                self.batches = reconciled;
                self.prune_retry_selections(project_id);
                self.ensure_valid_selected_batch();
            }
            Err(err) => {
                self.pending_question_refresh = false;
                self.question_refresh_in_flight_epoch = None;
                if is_unsupported_error(&err) {
                    self.unsupported_server = true;
                    self.batches.clear();
                }
                self.load_error = Some(format_swarm_error_ko(&err));
            }
        }
        true
    }

    pub fn apply_detail_result(
        &mut self,
        project_id: &str,
        batch_id: &str,
        generation: u64,
        read_epoch: u64,
        result: Result<SwarmBatchDetail, DeskError>,
    ) -> bool {
        if self.active_project_id.as_deref() != Some(project_id)
            || generation != self.project_generation
            || read_epoch < self.latest_applied_list_epoch
        {
            return false;
        }
        match result {
            Ok(detail) => {
                if detail.batch_id != batch_id {
                    return false;
                }
                self.unsupported_server = false;
                self.load_error = None;
                let observed = self
                    .observed_by_project
                    .entry(project_id.to_string())
                    .or_default();
                let existing = observed
                    .iter()
                    .find(|entry| entry.batch_id == detail.batch_id);
                let next_detail =
                    reconcile_batch_with_observation(detail, existing, Some(read_epoch));
                if let Some(slot) = self
                    .batches
                    .iter_mut()
                    .find(|existing| existing.batch_id == next_detail.batch_id)
                {
                    *slot = next_detail;
                } else {
                    self.batches.push(next_detail);
                }
                self.prune_retry_selections(project_id);
                self.ensure_valid_selected_batch();
            }
            Err(err) => {
                if is_detail_not_found_error(&err) {
                    self.batches
                        .retain(|existing| existing.batch_id != batch_id);
                    let key = batch_selection_key(project_id, batch_id);
                    self.selected_retry_refs_by_key.remove(&key);
                    self.pm_override_retry_refs_by_key.remove(&key);
                    self.ensure_valid_selected_batch();
                    self.set_plain_action_notice(
                        "요청한 작업 묶음을 찾을 수 없어요. 최신 목록을 확인해 주세요.".to_string(),
                        true,
                    );
                } else {
                    if is_detail_unsupported_error(&err) {
                        self.unsupported_server = true;
                    }
                    self.load_error = Some(format_swarm_error_ko(&err));
                }
            }
        }
        true
    }

    pub fn apply_realtime_event(&mut self, event: &SwarmBatchRealtimeEvent) -> SwarmRealtimeEffect {
        let seq = self.bump_epoch(&event.project_id);
        let observed = self
            .observed_by_project
            .entry(event.project_id.clone())
            .or_default();
        let candidate = ObservedBatchRecord {
            batch_id: event.batch_id.clone(),
            plan_sha: event.plan_sha.clone(),
            state: event.state,
            seq,
            from_realtime: true,
        };
        let prev = observed
            .iter()
            .find(|entry| entry.batch_id == candidate.batch_id);
        let effective = if should_accept_observation(prev, &candidate, None) {
            record_observation(observed, candidate.clone());
            candidate
        } else if let Some(prev) = prev {
            prev.clone()
        } else {
            candidate
        };

        if self.active_project_id.as_deref() != Some(event.project_id.as_str()) {
            return SwarmRealtimeEffect::IgnoredDifferentProject;
        }

        self.realtime_refresh_required_epoch = Some(
            self.realtime_refresh_required_epoch
                .map_or(seq, |prev_req| prev_req.max(seq)),
        );

        if effective.state != SwarmBatchState::Proposed {
            for batch in &mut self.batches {
                if batch.batch_id == event.batch_id {
                    let updated = reconcile_batch_with_observation(
                        batch.clone(),
                        Some(&effective),
                        Some(seq.saturating_sub(1)),
                    );
                    *batch = updated;
                }
            }
        }
        self.ensure_valid_selected_batch();
        SwarmRealtimeEffect::RefreshActiveProject {
            project_id: event.project_id.clone(),
            generation: self.project_generation,
            epoch: seq,
        }
    }

    pub fn can_mutate(&self, guard: SwarmActionGuardInput) -> Result<(), &'static str> {
        if !guard.connected {
            return Err("오프라인 상태에서는 묶음 작업을 실행할 수 없어요.");
        }
        if guard.host_mode != HostMode::Normal {
            return Err("읽기 전용 또는 점검 모드에서는 묶음 작업을 실행할 수 없어요.");
        }
        if !guard.can_start_work || guard.bots_estop {
            return Err("안전 보류 또는 읽기 전용 상태에서는 실행할 수 없어요.");
        }
        if self.unsupported_server {
            return Err("이 서버는 묶음 작업 실행을 지원하지 않아요.");
        }
        if self.loading
            || self.load_error.is_some()
            || self.realtime_refresh_required_epoch.is_some()
        {
            return Err("최신 상태를 불러온 뒤 다시 시도해 주세요.");
        }
        if !self.in_flight_batches.is_empty() {
            return Err("이미 처리 중인 묶음 작업 요청이 있어요.");
        }
        Ok(())
    }

    pub fn begin_decision(
        &mut self,
        batch_id: &str,
        plan_sha: &str,
        action: SwarmBatchDecisionAction,
        guard: SwarmActionGuardInput,
    ) -> Result<SwarmDecisionRequest, &'static str> {
        self.can_mutate(guard)?;
        let project_id = self
            .active_project_id
            .clone()
            .ok_or("활성 프로젝트가 없어요.")?;
        let batch = self
            .batches
            .iter()
            .find(|b| b.batch_id == batch_id)
            .ok_or("대상 계획을 찾을 수 없어요.")?;
        if batch.state != SwarmBatchState::Proposed {
            return Err("이미 결정된 계획에는 다시 승인하거나 거절할 수 없어요.");
        }
        if batch.plan_sha != plan_sha || plan_sha.trim().is_empty() {
            return Err("오래된 계획이에요. 최신 계획을 새로고침한 뒤 다시 시도해 주세요.");
        }
        if action == SwarmBatchDecisionAction::Approve
            && (batch.slices.is_empty()
                || batch.slices.iter().any(|s| {
                    !s.has_non_empty_task()
                        || s.task
                            .as_deref()
                            .is_some_and(desk_protocol::is_empty_plan_body)
                }))
        {
            return Err("작업 설명이 비어 있는 조각이 있어 승인할 수 없어요.");
        }
        self.in_flight_batches.insert(batch_id.to_string());
        self.action_notice = None;
        self.action_notice_source = None;
        Ok(SwarmDecisionRequest {
            project_id,
            batch_id: batch.batch_id.clone(),
            plan_sha: batch.plan_sha.clone(),
            action,
            generation: self.project_generation,
            compositions_shown: action == SwarmBatchDecisionAction::Approve
                && batch.slices.iter().any(|s| s.composition.is_some()),
        })
    }

    pub fn finish_decision(
        &mut self,
        project_id: &str,
        batch_id: &str,
        action: SwarmBatchDecisionAction,
        generation: u64,
        result: Result<SwarmBatchDecisionResponse, DeskError>,
    ) -> Option<(String, u64, u64)> {
        if self.active_project_id.as_deref() != Some(project_id)
            || generation != self.project_generation
        {
            return None;
        }
        self.in_flight_batches.remove(batch_id);
        match result {
            Ok(resp) => {
                let started_count = resp
                    .slices
                    .iter()
                    .filter(|s| {
                        s.af_run_id
                            .as_deref()
                            .is_some_and(|id| !id.trim().is_empty())
                    })
                    .count();
                if let Some(dispatch_err) = resp.dispatch_error {
                    self.set_sourced_action_notice(SwarmActionNoticeSource::DecisionDispatch {
                        code: dispatch_err.code,
                        message: dispatch_err.message,
                        started_count,
                    });
                } else if action == SwarmBatchDecisionAction::Reject {
                    self.set_plain_action_notice(
                        "제안된 작업 묶음을 거절했어요.".to_string(),
                        false,
                    );
                } else {
                    self.set_plain_action_notice(
                        format!("승인 완료 · 작업 {started_count}건을 시작했어요."),
                        false,
                    );
                }
            }
            Err(err) => {
                if let Some((code, raw, after_approval)) = extract_plan_refusal(&err, false) {
                    self.set_sourced_action_notice(SwarmActionNoticeSource::PlanRefusal {
                        code,
                        raw,
                        after_approval,
                    });
                } else {
                    self.set_plain_action_notice(format_swarm_error_ko(&err), true);
                }
            }
        }
        self.begin_refresh_active()
    }

    pub fn begin_retry(
        &mut self,
        batch_id: &str,
        explicit_refs: Option<Vec<String>>,
        guard: SwarmActionGuardInput,
    ) -> Result<SwarmRetryRequest, &'static str> {
        self.can_mutate(guard)?;
        let project_id = self
            .active_project_id
            .clone()
            .ok_or("활성 프로젝트가 없어요.")?;
        let batch = self
            .batches
            .iter()
            .find(|b| b.batch_id == batch_id)
            .ok_or("대상 묶음을 찾을 수 없어요.")?;
        if !allows_batch_retry(batch.state) {
            return Err("현재 상태에서는 재시도할 수 없어요.");
        }
        let requested_refs = match explicit_refs {
            Some(refs) => refs,
            None => self.selected_retry_refs_for(batch),
        };
        let mut cleaned = Vec::new();
        let mut seen = BTreeSet::new();
        for raw in requested_refs {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("재시도할 작업 식별자가 비어 있어요.");
            }
            if seen.insert(trimmed.to_string()) {
                cleaned.push(trimmed.to_string());
            }
        }
        if cleaned.is_empty() {
            return Err("재시도할 실패 작업을 하나 이상 선택해 주세요.");
        }
        let eligible_refs: BTreeSet<&str> = batch
            .slices
            .iter()
            .filter(|s| s.is_retry_eligible())
            .map(|s| s.slice_ref.trim())
            .filter(|r| !r.is_empty())
            .collect();
        if cleaned.iter().any(|r| !eligible_refs.contains(r.as_str())) {
            return Err("서버가 재시도를 허용한 실패 작업만 다시 실행할 수 있어요.");
        }
        self.in_flight_batches.insert(batch_id.to_string());
        self.action_notice = None;
        self.action_notice_source = None;
        Ok(SwarmRetryRequest {
            project_id,
            batch_id: batch.batch_id.clone(),
            plan_sha: batch.plan_sha.clone(),
            slice_refs: cleaned,
            generation: self.project_generation,
        })
    }

    pub fn finish_retry(
        &mut self,
        project_id: &str,
        batch_id: &str,
        generation: u64,
        result: Result<SwarmBatchRetryResponse, DeskError>,
    ) -> Option<(String, u64, u64)> {
        if self.active_project_id.as_deref() != Some(project_id)
            || generation != self.project_generation
        {
            return None;
        }
        self.in_flight_batches.remove(batch_id);
        match result {
            Ok(resp) => {
                if let Some(dispatch_err) = resp.dispatch_error {
                    self.set_sourced_action_notice(SwarmActionNoticeSource::RetryDispatch {
                        code: dispatch_err.code,
                        message: dispatch_err.message,
                        retried: resp.retried.len(),
                        preserved: resp.preserved.len(),
                        unknown: resp.unknown.len(),
                    });
                } else {
                    let summary = format_retry_summary(
                        resp.retried.len(),
                        resp.preserved.len(),
                        resp.unknown.len(),
                        self.display_lang,
                    );
                    self.set_plain_action_notice(summary, false);
                }
            }
            Err(err) => {
                if let Some((code, raw, after_approval)) = extract_plan_refusal(&err, true) {
                    self.set_sourced_action_notice(SwarmActionNoticeSource::PlanRefusal {
                        code,
                        raw,
                        after_approval,
                    });
                } else {
                    self.set_plain_action_notice(format_swarm_error_ko(&err), true);
                }
            }
        }
        self.begin_refresh_active()
    }

    pub fn batch_by_id(&self, batch_id: &str) -> Option<&SwarmBatchDetail> {
        self.batches.iter().find(|batch| batch.batch_id == batch_id)
    }

    pub fn begin_submit_revise(
        &mut self,
        project_id: &str,
        batch_id: &str,
        generation: u64,
        guard: SwarmActionGuardInput,
    ) -> Result<(), &'static str> {
        self.can_mutate(guard)?;
        if self.active_project_id.as_deref() != Some(project_id)
            || generation != self.project_generation
        {
            return Err("프로젝트가 바뀌어 수정 저장을 중단했어요.");
        }
        let batch = self
            .batches
            .iter()
            .find(|b| b.batch_id == batch_id)
            .ok_or("대상 계획을 찾을 수 없어요.")?;
        if batch.state != SwarmBatchState::Proposed {
            return Err("이미 결정된 계획은 수정할 수 없어요.");
        }
        if !self.in_flight_batches.insert(batch_id.to_string()) {
            return Err("이미 다른 작업이 진행 중이에요.");
        }
        self.action_notice = None;
        self.action_notice_source = None;
        Ok(())
    }

    pub fn finish_revise(
        &mut self,
        project_id: &str,
        batch_id: &str,
        generation: u64,
        result: Result<desk_protocol::orchestration::SwarmBatchReviseResponse, DeskError>,
    ) -> SwarmReviseFinishOutcome {
        if self.active_project_id.as_deref() != Some(project_id)
            || generation != self.project_generation
        {
            return SwarmReviseFinishOutcome::Stale;
        }
        self.in_flight_batches.remove(batch_id);
        match result {
            Ok(resp) => {
                let short_sha: String = resp.plan_sha.chars().take(8).collect();
                let msg = match self.display_lang {
                    NaraDisplayLang::Ko => format!("계획을 수정했어요 (새 해시 {short_sha})."),
                    NaraDisplayLang::En => format!("Plan revised (new sha {short_sha})."),
                };
                self.set_plain_action_notice(msg, false);
                SwarmReviseFinishOutcome::Applied(self.begin_refresh_active())
            }
            Err(err) => {
                let text = format_swarm_error_ko(&err);
                self.set_plain_action_notice(text.clone(), true);
                SwarmReviseFinishOutcome::Failed(text)
            }
        }
    }

    pub(crate) fn has_trusted_batch_snapshot(&self) -> bool {
        !self.unsupported_server
            && !self.loading
            && self.load_error.is_none()
            && self.latest_applied_list_epoch > 0
            && self.realtime_refresh_required_epoch.is_none()
    }

    pub fn present_visible_batches(
        &self,
        inbox: &[InboxItem],
        guard: SwarmActionGuardInput,
    ) -> Vec<SwarmBatchPresentation> {
        let Some(project_id) = self.active_project_id.as_deref() else {
            return Vec::new();
        };
        let can_act = self.can_mutate(guard).is_ok();
        let visible = self.visible_batches();
        let unlinked_all = validate_session_question_identifier(project_id, "projectId")
            .map(|pid| count_unlinked_open_project_questions(pid, inbox, &BTreeSet::new()))
            .unwrap_or(0);
        let mut resolved = if self.has_trusted_batch_snapshot() {
            resolve_visible_batches_decisions(project_id, &visible, inbox)
        } else {
            HashMap::new()
        };
        visible
            .into_iter()
            .map(|batch| {
                let (linked_map, unlinked) = resolved
                    .remove(&batch.batch_id)
                    .map(|(by_ref, unlinked)| {
                        let converted = by_ref
                            .into_iter()
                            .map(|(slice_ref, entries)| {
                                (
                                    slice_ref,
                                    entries
                                        .into_iter()
                                        .map(|entry| LinkedSliceQuestion { meta: entry.meta })
                                        .collect(),
                                )
                            })
                            .collect();
                        (converted, unlinked)
                    })
                    .unwrap_or_else(|| (BTreeMap::new(), unlinked_all));
                build_batch_presentation_with_resolved(
                    batch,
                    linked_map,
                    unlinked,
                    &self.selected_retry_refs_for(batch),
                    can_act,
                )
            })
            .collect()
    }

    pub(crate) fn open_linked_question_metas(
        &self,
        inbox: &[InboxItem],
    ) -> Vec<SessionQuestionMeta> {
        if !self.has_trusted_batch_snapshot() {
            return Vec::new();
        }
        let Some(project_id) = self.active_project_id.as_deref() else {
            return Vec::new();
        };
        let visible = self.visible_batches();
        let mut resolved = resolve_visible_batches_decisions(project_id, &visible, inbox);
        let mut metas = Vec::new();
        for batch in visible {
            if let Some((linked_by_ref, _)) = resolved.remove(&batch.batch_id) {
                for questions in linked_by_ref.into_values() {
                    metas.extend(questions.into_iter().map(|q| q.meta));
                }
            }
        }
        metas
    }

    pub(crate) fn has_trusted_question_proof(
        &self,
        inbox: &[InboxItem],
        session_id: &str,
        request_id: &str,
    ) -> bool {
        if !self.has_trusted_batch_snapshot() {
            return false;
        }
        let Some(project_id) = self.active_project_id.as_deref() else {
            return false;
        };
        let Ok(run_id) = validate_session_question_identifier(session_id, "afRunId") else {
            return false;
        };
        let Some(action_key) = validate_swarm_action_key(request_id) else {
            return false;
        };
        let visible = self.visible_batches();
        let resolved = resolve_visible_batches_decisions(project_id, &visible, inbox);
        let mut matches = 0usize;
        for (linked_by_ref, _) in resolved.values() {
            for entries in linked_by_ref.values() {
                for entry in entries {
                    if entry.decision.run_id == run_id && entry.decision.action_key == action_key {
                        matches += 1;
                    }
                }
            }
        }
        matches == 1
    }

    pub(crate) fn selected_decisions(&self, inbox: &[InboxItem]) -> Vec<SwarmDecision> {
        if !self.has_trusted_batch_snapshot() {
            return Vec::new();
        }
        let Some(project_id) = self.active_project_id.as_deref() else {
            return Vec::new();
        };
        let visible = self.visible_batches();
        if visible.is_empty() {
            return Vec::new();
        }
        let selected_batch = self
            .selected_batch_id
            .as_deref()
            .and_then(|id| visible.iter().copied().find(|b| b.batch_id == id))
            .unwrap_or(visible[0]);
        let selected_id = selected_batch.batch_id.as_str();
        let mut resolved = resolve_visible_batches_decisions(project_id, &visible, inbox);
        let Some((linked_by_ref, _)) = resolved.remove(selected_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for slice in &selected_batch.slices {
            if let Some(entries) = linked_by_ref.get(&slice.slice_ref) {
                out.extend(entries.iter().map(|entry| entry.decision.clone()));
            }
        }
        out
    }

    fn bump_epoch(&mut self, project_id: &str) -> u64 {
        let entry = self
            .sync_epoch_by_project
            .entry(project_id.to_string())
            .or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    fn prune_retry_selections(&mut self, project_id: &str) {
        for batch in &self.batches {
            let key = batch_selection_key(project_id, &batch.batch_id);
            let pm_overrides = self.pm_override_retry_refs_by_key.get(&key);
            if let Some(selected) = self.selected_retry_refs_by_key.get_mut(&key) {
                let raw_allowed = allows_batch_retry(batch.state);
                let allow_pm_override = batch.state != SwarmBatchState::Proposed;
                let eligible: BTreeSet<&str> = batch
                    .slices
                    .iter()
                    .filter(|s| {
                        let trimmed = s.slice_ref.trim();
                        (raw_allowed && s.is_retry_eligible())
                            || (allow_pm_override
                                && s.status != SwarmBatchSliceStatus::Running
                                && pm_overrides.is_some_and(|set| set.contains(trimmed)))
                    })
                    .map(|s| s.slice_ref.trim())
                    .collect();
                selected.retain(|r| eligible.contains(r.as_str()));
                if let Some(overrides) = self.pm_override_retry_refs_by_key.get_mut(&key) {
                    overrides.retain(|r| selected.contains(r));
                }
            }
        }
    }

    pub fn prune_retry_selections_for_work_tasks(
        &mut self,
        project_id: &str,
        tasks: Option<&[desk_protocol::WorkTaskItem]>,
    ) {
        let Some(tasks) = tasks else {
            self.pm_override_retry_refs_by_key.clear();
            self.prune_retry_selections(project_id);
            return;
        };
        for batch in &self.batches {
            let key = batch_selection_key(project_id, &batch.batch_id);
            if let Some(selected) = self.selected_retry_refs_by_key.get_mut(&key) {
                let eligible: BTreeSet<&str> = tasks
                    .iter()
                    .filter(|t| {
                        t.batch_id == batch.batch_id
                            && matches!(
                                t.status.as_str(),
                                "not_started"
                                    | "waiting"
                                    | "running"
                                    | "needs_review"
                                    | "paused"
                                    | "failed"
                                    | "done"
                            )
                            && t.can_resume
                            && !matches!(
                                t.effective_status(),
                                desk_protocol::WorkTaskStatus::Done
                                    | desk_protocol::WorkTaskStatus::Running
                            )
                    })
                    .map(|t| t.slice_ref.trim())
                    .collect();
                selected.retain(|r| eligible.contains(r.as_str()));
                if let Some(overrides) = self.pm_override_retry_refs_by_key.get_mut(&key) {
                    overrides.retain(|r| selected.contains(r));
                }
            }
        }
    }

    fn ensure_valid_selected_batch(&mut self) {
        let current_valid = self.selected_batch_id.as_deref().is_some_and(|id| {
            self.batches
                .iter()
                .any(|b| b.batch_id == id && b.state.is_visible_in_review())
        });
        if !current_valid {
            self.selected_batch_id = self
                .batches
                .iter()
                .find(|b| b.state.is_visible_in_review() && b.state != SwarmBatchState::Completed)
                .or_else(|| {
                    self.batches
                        .iter()
                        .find(|b| b.state == SwarmBatchState::Completed)
                })
                .map(|b| b.batch_id.clone());
        }
    }
}

struct ResolvedSliceDecision {
    decision: SwarmDecision,
    meta: SessionQuestionMeta,
}

struct VerifiedBatchDecisionContext<'a> {
    slice_ref_by_run: HashMap<&'a str, &'a str>,
}

fn is_batch_eligible_for_questions(batch: &SwarmBatchDetail) -> bool {
    matches!(
        batch.state,
        SwarmBatchState::Active
            | SwarmBatchState::PartialFailure
            | SwarmBatchState::Conflict
            | SwarmBatchState::Completed
    )
}

fn is_slice_active_for_questions(slice: &SwarmBatchSliceDetail) -> bool {
    slice.attempt_count >= 1
        && slice.state.trim() == "submitted"
        && slice.status == SwarmBatchSliceStatus::Running
        && slice
            .completed_at
            .as_deref()
            .is_none_or(|ts| ts.trim().is_empty())
}

impl<'a> VerifiedBatchDecisionContext<'a> {
    fn build(batch: &'a SwarmBatchDetail) -> Option<Self> {
        if !is_batch_eligible_for_questions(batch) {
            return None;
        }

        let mut slice_ref_counts: HashMap<&'a str, usize> = HashMap::new();
        let mut slice_id_counts: HashMap<&'a str, usize> = HashMap::new();
        let mut slice_run_counts: HashMap<&'a str, usize> = HashMap::new();
        for slice in &batch.slices {
            let trimmed_ref = slice.slice_ref.trim();
            if !trimmed_ref.is_empty() {
                *slice_ref_counts.entry(trimmed_ref).or_insert(0) += 1;
            }
            let trimmed_id = slice.slice_id.trim();
            if !trimmed_id.is_empty() {
                *slice_id_counts.entry(trimmed_id).or_insert(0) += 1;
            }
            if let Some(run_id) = slice.trimmed_af_run_id() {
                *slice_run_counts.entry(run_id).or_insert(0) += 1;
            }
        }

        let mut slice_ref_by_run: HashMap<&'a str, &'a str> = HashMap::new();
        for slice in &batch.slices {
            if !is_slice_active_for_questions(slice) {
                continue;
            }
            let Ok(sref) = validate_session_question_identifier(&slice.slice_ref, "sliceRef")
            else {
                continue;
            };
            let Ok(sid) = validate_session_question_identifier(&slice.slice_id, "sliceId") else {
                continue;
            };
            let Some(run_id) = slice
                .af_run_id
                .as_deref()
                .and_then(|raw| validate_session_question_identifier(raw, "afRunId").ok())
            else {
                continue;
            };
            if slice_ref_counts.get(sref).copied() != Some(1)
                || slice_id_counts.get(sid).copied() != Some(1)
                || slice_run_counts.get(run_id).copied() != Some(1)
            {
                continue;
            }
            slice_ref_by_run.insert(run_id, sref);
        }

        Some(Self { slice_ref_by_run })
    }

    fn resolve_run(&self, run_id: &str) -> Option<&'a str> {
        self.slice_ref_by_run.get(run_id).copied()
    }
}

fn count_unlinked_open_project_questions(
    project_id: &str,
    inbox: &[InboxItem],
    matched_inbox_ids: &BTreeSet<String>,
) -> usize {
    inbox
        .iter()
        .filter(|item| {
            item.kind == InboxItemKind::Question
                && item.status == InboxItemStatus::Open
                && item.project_id.as_deref() == Some(project_id)
                && !matched_inbox_ids.contains(&item.id)
        })
        .count()
}

fn resolve_batch_decisions(
    project_id: &str,
    batch: &SwarmBatchDetail,
    inbox: &[InboxItem],
) -> (BTreeMap<String, Vec<ResolvedSliceDecision>>, usize) {
    let Ok(project_id) = validate_session_question_identifier(project_id, "projectId") else {
        return (BTreeMap::new(), 0);
    };

    let Some(ctx) = VerifiedBatchDecisionContext::build(batch) else {
        let unlinked = count_unlinked_open_project_questions(project_id, inbox, &BTreeSet::new());
        return (BTreeMap::new(), unlinked);
    };

    let mut settled_inbox_ids: HashSet<&str> = HashSet::new();
    let mut settled_af_triples: HashSet<(&str, &str, &str)> = HashSet::new();
    let mut open_inbox_id_counts: HashMap<&str, usize> = HashMap::new();
    let mut open_project_action_key_counts: HashMap<String, usize> = HashMap::new();
    let mut parsed_decisions: Vec<Option<SwarmDecision>> = Vec::with_capacity(inbox.len());

    for item in inbox {
        if item.kind != InboxItemKind::Question {
            parsed_decisions.push(None);
            continue;
        }
        if item.status != InboxItemStatus::Open {
            settled_inbox_ids.insert(item.id.as_str());
            if let Some(triple) = extract_af_body_triple(item) {
                settled_af_triples.insert(triple);
            }
            parsed_decisions.push(None);
            continue;
        }
        *open_inbox_id_counts.entry(item.id.as_str()).or_insert(0) += 1;
        let decision = if item.is_af_managed() {
            SwarmDecision::from_inbox(item)
        } else {
            None
        };
        if let Some(ref dec) = decision {
            if dec.project_id == project_id || item.project_id.as_deref() == Some(project_id) {
                *open_project_action_key_counts
                    .entry(dec.action_key.clone())
                    .or_insert(0) += 1;
            }
        } else if item.is_af_managed()
            && let Some((proj, _run, action_key)) = extract_af_body_triple(item)
            && (proj == project_id || item.project_id.as_deref() == Some(project_id))
        {
            *open_project_action_key_counts
                .entry(action_key.to_string())
                .or_insert(0) += 1;
        }
        parsed_decisions.push(decision);
    }

    let mut matched_inbox_ids: BTreeSet<String> = BTreeSet::new();
    let mut resolved_by_ref: BTreeMap<String, Vec<ResolvedSliceDecision>> = BTreeMap::new();

    for (item, maybe_decision) in inbox.iter().zip(parsed_decisions) {
        let Some(decision) = maybe_decision else {
            continue;
        };
        if !item.is_af_managed()
            || item.kind != InboxItemKind::Question
            || item.status != InboxItemStatus::Open
            || item.project_id.as_deref() != Some(project_id)
            || decision.project_id != project_id
            || decision.inbox_id != item.id
            || validate_session_question_identifier(&decision.inbox_id, "inboxId").is_err()
            || validate_session_question_identifier(&decision.run_id, "afRunId").is_err()
            || validate_swarm_action_key(&decision.action_key).is_none()
            || decision.prompt.id != "decision"
            || validate_question_schema(std::slice::from_ref(&decision.prompt)).is_err()
        {
            continue;
        }
        if settled_inbox_ids.contains(decision.inbox_id.as_str())
            || settled_af_triples.contains(&(
                decision.project_id.as_str(),
                decision.run_id.as_str(),
                decision.action_key.as_str(),
            ))
        {
            continue;
        }
        if open_inbox_id_counts
            .get(decision.inbox_id.as_str())
            .copied()
            != Some(1)
            || open_project_action_key_counts
                .get(&decision.action_key)
                .copied()
                != Some(1)
        {
            continue;
        }
        let Some(slice_ref) = ctx.resolve_run(&decision.run_id) else {
            continue;
        };
        let meta = decision_to_question_meta(item, &decision);
        matched_inbox_ids.insert(decision.inbox_id.clone());
        resolved_by_ref
            .entry(slice_ref.to_string())
            .or_default()
            .push(ResolvedSliceDecision { decision, meta });
    }

    for entries in resolved_by_ref.values_mut() {
        entries.sort_by(|a, b| {
            a.decision
                .run_id
                .cmp(&b.decision.run_id)
                .then_with(|| a.decision.action_key.cmp(&b.decision.action_key))
                .then_with(|| a.decision.inbox_id.cmp(&b.decision.inbox_id))
        });
    }

    let unlinked_open_project_questions =
        count_unlinked_open_project_questions(project_id, inbox, &matched_inbox_ids);

    (resolved_by_ref, unlinked_open_project_questions)
}

fn resolve_visible_batches_decisions(
    project_id: &str,
    batches: &[&SwarmBatchDetail],
    inbox: &[InboxItem],
) -> HashMap<String, (BTreeMap<String, Vec<ResolvedSliceDecision>>, usize)> {
    let Ok(validated_project_id) = validate_session_question_identifier(project_id, "projectId")
    else {
        return HashMap::new();
    };

    let mut visible_batch_id_counts: HashMap<&str, usize> = HashMap::new();
    let mut visible_run_counts: HashMap<&str, usize> = HashMap::new();
    for batch in batches {
        *visible_batch_id_counts
            .entry(batch.batch_id.as_str())
            .or_insert(0) += 1;
        for slice in &batch.slices {
            if let Some(run_id) = slice.trimmed_af_run_id() {
                *visible_run_counts.entry(run_id).or_insert(0) += 1;
            }
        }
    }

    let mut per_batch: HashMap<String, (BTreeMap<String, Vec<ResolvedSliceDecision>>, usize)> =
        HashMap::with_capacity(batches.len());
    let mut claim_counts_inbox: HashMap<String, usize> = HashMap::new();
    let mut claim_counts_action_key: HashMap<String, usize> = HashMap::new();

    for batch in batches {
        if visible_batch_id_counts
            .get(batch.batch_id.as_str())
            .copied()
            != Some(1)
        {
            continue;
        }
        let (resolved_map, unlinked) = resolve_batch_decisions(validated_project_id, batch, inbox);
        for entries in resolved_map.values() {
            for entry in entries {
                *claim_counts_inbox
                    .entry(entry.decision.inbox_id.clone())
                    .or_insert(0) += 1;
                *claim_counts_action_key
                    .entry(entry.decision.action_key.clone())
                    .or_insert(0) += 1;
            }
        }
        per_batch.insert(batch.batch_id.clone(), (resolved_map, unlinked));
    }

    for (resolved_map, unlinked) in per_batch.values_mut() {
        let mut removed_any = false;
        for entries in resolved_map.values_mut() {
            let before = entries.len();
            entries.retain(|entry| {
                visible_run_counts
                    .get(entry.decision.run_id.as_str())
                    .copied()
                    == Some(1)
                    && claim_counts_inbox.get(&entry.decision.inbox_id).copied() == Some(1)
                    && claim_counts_action_key
                        .get(&entry.decision.action_key)
                        .copied()
                        == Some(1)
            });
            if entries.len() != before {
                removed_any = true;
            }
        }
        resolved_map.retain(|_, entries| !entries.is_empty());
        if removed_any {
            let matched: BTreeSet<String> = resolved_map
                .values()
                .flat_map(|entries| entries.iter().map(|entry| entry.decision.inbox_id.clone()))
                .collect();
            *unlinked =
                count_unlinked_open_project_questions(validated_project_id, inbox, &matched);
        }
    }

    per_batch
}

pub struct WorkTasksReconcileInput<'a> {
    pub tasks: Option<&'a [desk_protocol::WorkTaskItem]>,
    pub can_mutate: bool,
    pub has_error: bool,
    pub busy: bool,
    pub lang: crate::ui_components::nara::NaraDisplayLang,
    pub selected_retry_refs_by_batch: Option<&'a HashMap<String, BTreeSet<String>>>,
}

pub fn reconcile_presentations_with_work_tasks(
    batches: &mut [SwarmBatchPresentation],
    input: WorkTasksReconcileInput<'_>,
) {
    let lock_all = input.has_error || !input.can_mutate || input.busy;
    for batch in batches {
        let batch_selected = input
            .selected_retry_refs_by_batch
            .and_then(|map| map.get(&batch.batch_id));
        let mut matched_any = false;
        for slice in &mut batch.slices {
            if let Some(task) = input.tasks.and_then(|tasks| {
                tasks
                    .iter()
                    .find(|t| t.batch_id == batch.batch_id && t.slice_ref == slice.slice_ref)
            }) {
                matched_any = true;
                let (label, tone) = crate::pm_work_tasks::status_meta(
                    &task.status,
                    task.reason.as_deref(),
                    input.lang,
                );
                let glyph = match tone {
                    StatusTone::Done | StatusTone::Merged => "✓",
                    StatusTone::Failed => "✕",
                    StatusTone::Running => "●",
                    StatusTone::Needs => "▲",
                    _ => "◌",
                };
                slice.badge = SwarmBadgePresentation { glyph, label, tone };
                let known_status = matches!(
                    task.status.as_str(),
                    "not_started"
                        | "waiting"
                        | "running"
                        | "needs_review"
                        | "paused"
                        | "failed"
                        | "done"
                );
                slice.unknown_submission =
                    !known_status || task.reason.as_deref() == Some("start_unknown");
                let status = task.effective_status();
                let locked_by_status = !known_status
                    || matches!(
                        status,
                        desk_protocol::WorkTaskStatus::Done
                            | desk_protocol::WorkTaskStatus::Running
                    )
                    || (slice.unknown_submission && !task.can_resume);
                slice.retryable = !lock_all && !locked_by_status && task.can_resume;
                if let Some(selected_set) = batch_selected {
                    slice.selected_for_retry =
                        slice.retryable && selected_set.contains(slice.slice_ref.trim());
                }
            } else if lock_all || input.tasks.is_some() {
                slice.retryable = false;
            }
            if !slice.retryable {
                slice.selected_for_retry = false;
            }
        }
        if matched_any && !batch.is_proposed && batch.completion_withheld_reason.is_none() {
            let any_failed = batch
                .slices
                .iter()
                .any(|s| s.badge.tone == StatusTone::Failed);
            let any_needs = batch.slices.iter().any(|s| {
                s.badge.tone == StatusTone::Needs || s.unknown_submission || s.waiting_for_answer
            });
            let any_running = batch
                .slices
                .iter()
                .any(|s| s.badge.tone == StatusTone::Running);
            let any_idle = batch
                .slices
                .iter()
                .any(|s| s.badge.tone == StatusTone::Idle);
            let all_done = !batch.slices.is_empty()
                && batch
                    .slices
                    .iter()
                    .all(|s| matches!(s.badge.tone, StatusTone::Done | StatusTone::Merged));
            if any_failed {
                batch.title = "일부 작업 실패 · 선택 재시도";
                batch.badge = SwarmBadgePresentation {
                    glyph: "✕",
                    label: "부분 실패",
                    tone: StatusTone::Failed,
                };
                batch.integration_ready = false;
                batch.integration_label = "실패·미확정 조각 있음 · 통합 불가";
                batch.integration_tone = StatusTone::Failed;
            } else if any_needs {
                batch.title = "작업 확인 필요";
                batch.badge = SwarmBadgePresentation {
                    glyph: "▲",
                    label: "확인 필요",
                    tone: StatusTone::Needs,
                };
                batch.integration_ready = false;
                batch.integration_label = "확인 필요 조각 있음 · 통합 대기";
                batch.integration_tone = StatusTone::Needs;
            } else if any_running {
                batch.title = "병렬 작업 진행 현황";
                batch.badge = SwarmBadgePresentation {
                    glyph: "●",
                    label: "진행 중",
                    tone: StatusTone::Running,
                };
                batch.integration_ready = false;
                batch.integration_label = "개별 작업 진행 중 · 통합 대기";
                batch.integration_tone = StatusTone::Running;
            } else if any_idle {
                batch.title = "대기·일시정지 작업 있음";
                batch.badge = SwarmBadgePresentation {
                    glyph: "◌",
                    label: "대기/보류",
                    tone: StatusTone::Idle,
                };
                batch.integration_ready = false;
                batch.integration_label = "대기·일시정지 조각 있음 · 통합 대기";
                batch.integration_tone = StatusTone::Idle;
            } else if all_done && !batch.integration_ready {
                batch.title = "개별 실행 완료 · 통합 미확정";
                batch.badge = SwarmBadgePresentation {
                    glyph: "✓",
                    label: "통합 미확정",
                    tone: StatusTone::Needs,
                };
                batch.integration_label = "개별 실행 완료 · 통합 미확정";
                batch.integration_tone = StatusTone::Needs;
            }
        }
        batch.bulk_retry_refs = batch
            .slices
            .iter()
            .filter(|s| s.retryable)
            .map(|s| s.slice_ref.clone())
            .collect();
        batch.selected_retry_refs = batch
            .slices
            .iter()
            .filter(|s| s.retryable && s.selected_for_retry)
            .map(|s| s.slice_ref.clone())
            .collect();
        batch.unknown_count = batch.slices.iter().filter(|s| s.unknown_submission).count();
    }
}

fn slice_badge(status: SwarmBatchSliceStatus, waiting_for_answer: bool) -> SwarmBadgePresentation {
    if waiting_for_answer {
        return SwarmBadgePresentation {
            glyph: "?",
            label: "답변 대기",
            tone: StatusTone::Needs,
        };
    }
    match status {
        SwarmBatchSliceStatus::Done => SwarmBadgePresentation {
            glyph: "✓",
            label: "완료",
            tone: StatusTone::Done,
        },
        SwarmBatchSliceStatus::Merged => SwarmBadgePresentation {
            glyph: "✓",
            label: "통합됨",
            tone: StatusTone::Merged,
        },
        SwarmBatchSliceStatus::Running => SwarmBadgePresentation {
            glyph: "●",
            label: "진행 중",
            tone: StatusTone::Running,
        },
        SwarmBatchSliceStatus::Failed => SwarmBadgePresentation {
            glyph: "✕",
            label: "실패",
            tone: StatusTone::Failed,
        },
        SwarmBatchSliceStatus::Withdrawn => SwarmBadgePresentation {
            glyph: "✕",
            label: "철회됨",
            tone: StatusTone::Failed,
        },
        SwarmBatchSliceStatus::Cancelled => SwarmBadgePresentation {
            glyph: "⊘",
            label: "취소됨",
            tone: StatusTone::Idle,
        },
        SwarmBatchSliceStatus::Unknown => SwarmBadgePresentation {
            glyph: "▲",
            label: "확인 필요",
            tone: StatusTone::Needs,
        },
        SwarmBatchSliceStatus::Proposed => SwarmBadgePresentation {
            glyph: "◌",
            label: "승인 대기",
            tone: StatusTone::Idle,
        },
        SwarmBatchSliceStatus::Other => SwarmBadgePresentation {
            glyph: "▲",
            label: "상태 확인",
            tone: StatusTone::Needs,
        },
    }
}

fn format_model_summary(slice: &SwarmBatchSliceDetail) -> String {
    let provider = slice.provider.trim();
    let model = slice.model.trim();
    let effort = slice
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty());
    match (provider.is_empty(), model.is_empty(), effort) {
        (true, true, _) => String::new(),
        (false, true, _) => provider.to_string(),
        (true, false, None) => model.to_string(),
        (true, false, Some(e)) => format!("{model} ({e})"),
        (false, false, None) => format!("{provider} / {model}"),
        (false, false, Some(e)) => format!("{provider} / {model} ({e})"),
    }
}

fn build_withheld_reason(batch: &SwarmBatchDetail) -> Option<String> {
    if batch.state == SwarmBatchState::Proposed {
        return None;
    }
    if let Some(scope) = &batch.scope {
        if let Some(degraded) = scope
            .degraded
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(format!("범위 측정 불가: {degraded}"));
        }
        let conflict_count = scope.conflicts.len();
        let drift_count = scope.scope_drift.len();
        if conflict_count > 0 && drift_count > 0 {
            return Some(format!(
                "동일 파일 충돌 {conflict_count}건 및 승인 범위 이탈 {drift_count}건으로 통합을 보류했어요."
            ));
        }
        if conflict_count > 0 {
            return Some(format!(
                "동일 파일 충돌 {conflict_count}건으로 통합을 보류했어요."
            ));
        }
        if drift_count > 0 {
            return Some(format!(
                "승인 범위를 벗어난 변경 {drift_count}건으로 통합을 보류했어요."
            ));
        }
        if scope.completion_withheld {
            return Some("범위 검증이 완료되지 않아 통합을 보류했어요.".to_string());
        }
    }
    if batch
        .integration
        .as_ref()
        .is_some_and(|integration| integration.completion_withheld)
        || batch.state == SwarmBatchState::Conflict
    {
        return Some("범위 충돌 또는 검증 보류로 통합을 보류했어요.".to_string());
    }
    None
}

fn build_batch_presentation_with_resolved(
    batch: &SwarmBatchDetail,
    linked_map: BTreeMap<String, Vec<LinkedSliceQuestion>>,
    unlinked_open_project_questions: usize,
    selected_retry_refs: &[String],
    can_act: bool,
) -> SwarmBatchPresentation {
    let selected_set: BTreeSet<&str> = selected_retry_refs.iter().map(String::as_str).collect();
    let is_proposed = batch.state == SwarmBatchState::Proposed;
    let allows_retry = allows_batch_retry(batch.state);

    let mut any_waiting_question = false;
    let mut any_running = false;
    let mut any_failed_or_unknown = false;
    let mut slices = Vec::with_capacity(batch.slices.len());

    for slice in &batch.slices {
        let linked_questions = linked_map
            .get(&slice.slice_ref)
            .cloned()
            .unwrap_or_default();
        let waiting_for_answer = !linked_questions.is_empty()
            && matches!(
                slice.status,
                SwarmBatchSliceStatus::Running
                    | SwarmBatchSliceStatus::Proposed
                    | SwarmBatchSliceStatus::Unknown
            );
        if waiting_for_answer {
            any_waiting_question = true;
        }
        if slice.status == SwarmBatchSliceStatus::Running
            || (!is_proposed && slice.status == SwarmBatchSliceStatus::Proposed)
        {
            any_running = true;
        }
        if matches!(
            slice.status,
            SwarmBatchSliceStatus::Failed
                | SwarmBatchSliceStatus::Withdrawn
                | SwarmBatchSliceStatus::Unknown
                | SwarmBatchSliceStatus::Other
        ) {
            any_failed_or_unknown = true;
        }
        let title = slice
            .task
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(slice.slice_ref.as_str())
            .to_string();
        let retryable = allows_retry && slice.is_retry_eligible();
        slices.push(SwarmSlicePresentation {
            slice_ref: slice.slice_ref.clone(),
            slice_id: slice.slice_id.clone(),
            title,
            badge: slice_badge(slice.status, waiting_for_answer),
            waiting_for_answer,
            owned_paths: slice.effective_owned_paths().to_vec(),
            actual_changed_paths: slice.actual_changed_paths.clone(),
            attempt_count: slice.attempt_count,
            acceptance_command: slice.acceptance_command.clone(),
            model_summary: format_model_summary(slice),
            workflow: slice.composition.as_ref().map(PlanWorkflowText::new),
            af_run_id: slice.trimmed_af_run_id().map(str::to_string),
            retryable,
            selected_for_retry: retryable && selected_set.contains(slice.slice_ref.trim()),
            unknown_submission: slice.status == SwarmBatchSliceStatus::Unknown,
            scope_drift_count: slice.scope_drift.len(),
            linked_questions,
        });
    }

    if let Some(integration) = &batch.integration {
        if !integration.running_slice_ids.is_empty() {
            any_running = true;
        }
        if !integration.failed_slice_ids.is_empty() || !integration.unknown_slice_ids.is_empty() {
            any_failed_or_unknown = true;
        }
    }

    let completion_withheld_reason = build_withheld_reason(batch);
    let effective_state = if batch.state == SwarmBatchState::Completed
        && (any_waiting_question
            || any_running
            || any_failed_or_unknown
            || completion_withheld_reason.is_some())
    {
        if completion_withheld_reason.is_some() {
            SwarmBatchState::Conflict
        } else if any_failed_or_unknown {
            SwarmBatchState::PartialFailure
        } else {
            SwarmBatchState::Active
        }
    } else {
        batch.state
    };

    let integration_ready = !is_proposed
        && completion_withheld_reason.is_none()
        && !any_waiting_question
        && !any_running
        && !any_failed_or_unknown
        && batch.integration.as_ref().is_some_and(|i| i.ready);

    let (title, badge) = match effective_state {
        SwarmBatchState::Proposed => (
            "제안된 작업 묶음 검토",
            SwarmBadgePresentation {
                glyph: "◌",
                label: "승인 대기",
                tone: StatusTone::Needs,
            },
        ),
        SwarmBatchState::Active => (
            "병렬 작업 진행 현황",
            if any_waiting_question {
                SwarmBadgePresentation {
                    glyph: "?",
                    label: "답변 대기",
                    tone: StatusTone::Needs,
                }
            } else {
                SwarmBadgePresentation {
                    glyph: "●",
                    label: "진행 중",
                    tone: StatusTone::Running,
                }
            },
        ),
        SwarmBatchState::PartialFailure => (
            "일부 작업 실패 · 선택 재시도",
            SwarmBadgePresentation {
                glyph: "✕",
                label: "부분 실패",
                tone: StatusTone::Failed,
            },
        ),
        SwarmBatchState::Conflict => (
            "범위 충돌 · 통합 보류",
            SwarmBadgePresentation {
                glyph: "▲",
                label: "통합 보류",
                tone: StatusTone::Refusal,
            },
        ),
        SwarmBatchState::Completed => {
            if integration_ready {
                (
                    "묶음 통합 준비 완료",
                    SwarmBadgePresentation {
                        glyph: "✓",
                        label: "통합 가능",
                        tone: StatusTone::Done,
                    },
                )
            } else {
                (
                    "개별 실행 완료 · 통합 미확정",
                    SwarmBadgePresentation {
                        glyph: "✓",
                        label: "통합 미확정",
                        tone: StatusTone::Needs,
                    },
                )
            }
        }
        SwarmBatchState::Rejected => (
            "거절된 작업 묶음",
            SwarmBadgePresentation {
                glyph: "⊘",
                label: "거절됨",
                tone: StatusTone::Idle,
            },
        ),
        SwarmBatchState::Unknown => (
            "묶음 상태 확인 필요",
            SwarmBadgePresentation {
                glyph: "▲",
                label: "상태 확인",
                tone: StatusTone::Needs,
            },
        ),
    };

    let (integration_label, integration_tone) = if is_proposed {
        ("승인 전 · 실행 0회", StatusTone::Idle)
    } else if completion_withheld_reason.is_some() {
        ("통합 보류", StatusTone::Refusal)
    } else if integration_ready {
        ("통합 가능", StatusTone::Done)
    } else if any_waiting_question {
        ("답변 대기 중 · 통합 대기", StatusTone::Needs)
    } else if any_failed_or_unknown {
        ("실패·미확정 조각 있음 · 통합 불가", StatusTone::Failed)
    } else if effective_state == SwarmBatchState::Completed {
        ("개별 실행 완료 · 통합 미확정", StatusTone::Needs)
    } else {
        ("개별 작업 진행 중 · 통합 대기", StatusTone::Running)
    };

    let all_tasks_present = !batch.slices.is_empty()
        && batch
            .slices
            .iter()
            .all(SwarmBatchSliceDetail::has_non_empty_task);
    let bulk_retry_refs = if allows_retry {
        batch.known_failed_retry_refs()
    } else {
        Vec::new()
    };

    SwarmBatchPresentation {
        batch_id: batch.batch_id.clone(),
        plan_sha: batch.plan_sha.clone(),
        state: effective_state,
        title,
        badge,
        is_proposed,
        can_approve: is_proposed && can_act && all_tasks_present,
        can_reject: is_proposed && can_act,
        integration_ready,
        integration_label,
        integration_tone,
        completion_withheld_reason,
        unknown_count: batch.unknown_slice_count(),
        excluded_cancelled_count: batch.excluded_cancelled_count(),
        bulk_retry_refs,
        selected_retry_refs: if allows_retry {
            selected_retry_refs.to_vec()
        } else {
            Vec::new()
        },
        slices,
        unlinked_open_project_questions,
        warnings: if is_proposed {
            batch.warnings.clone()
        } else {
            Vec::new()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::orchestration::{SwarmBatchIntegration, SwarmBatchScope};
    use desk_protocol::{InboxNotify, InboxPriority, UserQuestionOption, UserQuestionPrompt};
    use serde_json::json;

    fn normal_guard() -> SwarmActionGuardInput {
        SwarmActionGuardInput {
            connected: true,
            host_mode: HostMode::Normal,
            can_start_work: true,
            bots_estop: false,
        }
    }

    fn present_single_batch(
        project_id: &str,
        batch: SwarmBatchDetail,
        inbox: &[InboxItem],
    ) -> SwarmBatchPresentation {
        let mut state = SwarmBatchesState::default();
        let (pid, project_gen, epoch) = state
            .select_project(Some(project_id.to_string()))
            .expect("select project");
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            epoch,
            Ok(SwarmBatchListResponse {
                batches: vec![batch],
            }),
        ));
        let mut presentations = state.present_visible_batches(inbox, normal_guard());
        assert_eq!(presentations.len(), 1);
        presentations.pop().expect("single presentation")
    }

    fn make_slice(
        slice_ref: &str,
        slice_id: &str,
        status: SwarmBatchSliceStatus,
        task: &str,
        owned: &str,
        af_run_id: Option<&str>,
        retryable: bool,
    ) -> SwarmBatchSliceDetail {
        SwarmBatchSliceDetail {
            slice_ref: slice_ref.to_string(),
            slice_id: slice_id.to_string(),
            attempt_count: 1,
            state: "submitted".to_string(),
            status,
            task: Some(task.to_string()),
            owned_paths: vec![owned.to_string()],
            acceptance_command: "cargo test".to_string(),
            provider: "claude".to_string(),
            model: "claude-sonnet".to_string(),
            observed_model: None,
            model_observation_status: None,
            effort: Some("medium".to_string()),
            composition: None,
            af_run_id: af_run_id.map(str::to_string),
            board_provider: None,
            board_card_state: None,
            board_desired: None,
            completed_at: None,
            declared_owned_paths: vec![owned.to_string()],
            actual_changed_paths: Vec::new(),
            scope_matches_approved: Some(true),
            scope_drift: Vec::new(),
            included_in_integration: Some(status == SwarmBatchSliceStatus::Done),
            retryable,
        }
    }

    fn sample_question_prompts() -> Vec<UserQuestionPrompt> {
        vec![UserQuestionPrompt {
            id: "config_mode".to_string(),
            header: Some("설정".to_string()),
            question: "기존 설정을 유지할까요?".to_string(),
            options: vec![
                UserQuestionOption {
                    id: "keep".to_string(),
                    label: "유지".to_string(),
                    description: None,
                },
                UserQuestionOption {
                    id: "change".to_string(),
                    label: "변경".to_string(),
                    description: None,
                },
            ],
            multi_select: false,
            allow_free_text: true,
        }]
    }

    fn make_ordinary_question(
        id: &str,
        project_id: &str,
        session_id: Option<&str>,
        request_id: Option<&str>,
        title: &str,
    ) -> InboxItem {
        let item_id = request_id.map(|req| format!("item-{req}"));
        InboxItem {
            id: id.to_string(),
            kind: InboxItemKind::Question,
            status: InboxItemStatus::Open,
            priority: InboxPriority::Normal,
            notify: InboxNotify::NeedsYou,
            title: title.to_string(),
            body: Some("기존 설정을 유지할까요?".to_string()),
            project_id: Some(project_id.to_string()),
            session_id: session_id.map(str::to_string),
            thread_id: None,
            item_id,
            request_id: request_id.map(str::to_string),
            issue: None,
            pr: None,
            automation_run_id: None,
            attempts: None,
            created_at: "2026-12-21T00:00:00Z".to_string(),
            updated_at: "2026-12-21T00:00:00Z".to_string(),
            resolved_at: None,
            resolution: None,
            questions: sample_question_prompts(),
        }
    }

    fn af_choice_action_key(decision_id: &str) -> String {
        serde_json::to_string(&json!([
            "decide",
            serde_json::Value::Null,
            serde_json::Value::Null,
            serde_json::Value::Null,
            decision_id,
            serde_json::Value::Null
        ]))
        .expect("serialize choice action key")
    }

    fn af_text_decision_argv(project_id: &str, run_id: &str, decision_id: &str) -> Vec<String> {
        vec![
            "decision".to_string(),
            "answer".to_string(),
            "--worktree".to_string(),
            format!("/tmp/{project_id}/{run_id}"),
            "--run".to_string(),
            run_id.to_string(),
            "--id".to_string(),
            decision_id.to_string(),
            "--text-stdin".to_string(),
        ]
    }

    fn af_text_action_key(project_id: &str, run_id: &str, decision_id: &str) -> String {
        let argv = af_text_decision_argv(project_id, run_id, decision_id);
        serde_json::to_string(&json!([
            "decide",
            serde_json::Value::Null,
            serde_json::Value::Null,
            serde_json::Value::Null,
            decision_id,
            argv,
            "text"
        ]))
        .expect("serialize text action key")
    }

    fn make_af_choice_decision(
        project_id: &str,
        card_key: &str,
        idx: usize,
        run_id: &str,
        decision_id: &str,
        prompt: (&str, &str),
        choices: &[&str],
    ) -> InboxItem {
        let (title, question) = prompt;
        let action_key = af_choice_action_key(decision_id);
        let choices_json: Vec<serde_json::Value> = choices
            .iter()
            .enumerate()
            .map(|(opt_idx, label)| {
                json!({
                    "label": label,
                    "argv": [
                        "decision",
                        "answer",
                        "--worktree",
                        format!("/tmp/{project_id}/{run_id}"),
                        "--run",
                        run_id,
                        "--option",
                        (opt_idx + 1).to_string(),
                        "--if-unanswered",
                        "--",
                        decision_id,
                    ]
                })
            })
            .collect();
        InboxItem {
            id: format!("af:{project_id}:{card_key}:question:{idx}"),
            kind: InboxItemKind::Question,
            status: InboxItemStatus::Open,
            priority: InboxPriority::High,
            notify: InboxNotify::NeedsYou,
            title: title.to_string(),
            body: Some(question.to_string()),
            project_id: Some(project_id.to_string()),
            session_id: None,
            thread_id: None,
            item_id: None,
            request_id: None,
            issue: None,
            pr: None,
            automation_run_id: None,
            attempts: Some(1),
            created_at: "2026-12-21T00:00:00Z".to_string(),
            updated_at: "2026-12-21T00:00:00Z".to_string(),
            resolved_at: None,
            resolution: Some(json!({
                "af": {
                    "op": "act",
                    "endpoint": "/api/af/act",
                    "body": {
                        "project": project_id,
                        "run": run_id,
                        "op": "decide",
                        "index": idx,
                        "action_key": action_key,
                    },
                    "project": project_id,
                    "cardKey": card_key,
                    "run": run_id,
                    "action": {
                        "op": "decide",
                        "label": title,
                        "decision": decision_id,
                        "question": question,
                        "choices": choices_json,
                    }
                }
            })),
            questions: Vec::new(),
        }
    }

    fn make_af_text_decision(
        project_id: &str,
        card_key: &str,
        idx: usize,
        run_id: &str,
        decision_id: &str,
        title: &str,
        question: &str,
    ) -> InboxItem {
        let argv = af_text_decision_argv(project_id, run_id, decision_id);
        let action_key = af_text_action_key(project_id, run_id, decision_id);
        InboxItem {
            id: format!("af:{project_id}:{card_key}:question:{idx}"),
            kind: InboxItemKind::Question,
            status: InboxItemStatus::Open,
            priority: InboxPriority::High,
            notify: InboxNotify::NeedsYou,
            title: title.to_string(),
            body: Some(question.to_string()),
            project_id: Some(project_id.to_string()),
            session_id: None,
            thread_id: None,
            item_id: None,
            request_id: None,
            issue: None,
            pr: None,
            automation_run_id: None,
            attempts: Some(1),
            created_at: "2026-12-21T00:00:00Z".to_string(),
            updated_at: "2026-12-21T00:00:00Z".to_string(),
            resolved_at: None,
            resolution: Some(json!({
                "af": {
                    "op": "act",
                    "endpoint": "/api/af/act",
                    "body": {
                        "project": project_id,
                        "run": run_id,
                        "op": "decide",
                        "index": idx,
                        "action_key": action_key,
                    },
                    "project": project_id,
                    "cardKey": card_key,
                    "run": run_id,
                    "argv": argv,
                    "action": {
                        "op": "decide",
                        "label": title,
                        "decision": decision_id,
                        "question": question,
                        "input": "text",
                        "argv": argv,
                    }
                }
            })),
            questions: Vec::new(),
        }
    }

    fn sample_three_slice_active_batch() -> SwarmBatchDetail {
        SwarmBatchDetail {
            batch_id: "plan-3".into(),
            plan_sha: "sha-3".into(),
            state: SwarmBatchState::Active,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: Some("2026-12-21T00:00:00Z".into()),
            consumed_at: Some("2026-12-21T00:00:00Z".into()),
            created_at: None,
            updated_at: None,
            slices: vec![
                make_slice(
                    "s1",
                    "sl-1",
                    SwarmBatchSliceStatus::Done,
                    "인증 모듈 수정",
                    "src/auth/**",
                    Some("run-auth"),
                    false,
                ),
                make_slice(
                    "s2",
                    "sl-2",
                    SwarmBatchSliceStatus::Running,
                    "API 응답 처리",
                    "src/api/**",
                    Some("run-api"),
                    false,
                ),
                make_slice(
                    "s3",
                    "sl-3",
                    SwarmBatchSliceStatus::Running,
                    "설정 변경",
                    "src/config/**",
                    Some("run-cfg"),
                    false,
                ),
            ],
            scope: None,
            integration: Some(SwarmBatchIntegration {
                ready: false,
                completion_withheld: false,
                included_slice_ids: vec!["sl-1".into()],
                excluded_cancelled_slice_ids: Vec::new(),
                running_slice_ids: vec!["sl-2".into(), "sl-3".into()],
                failed_slice_ids: Vec::new(),
                unknown_slice_ids: Vec::new(),
            }),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn discards_stale_project_response_and_prevents_cross_project_leak() {
        let mut state = SwarmBatchesState::default();
        let (p1, g1, e1) = state
            .select_project(Some("proj-a".into()))
            .expect("select a");
        let (p2, g2, e2) = state
            .select_project(Some("proj-b".into()))
            .expect("select b");
        assert_ne!(g1, g2);

        let stale_batch = SwarmBatchDetail {
            batch_id: "plan-a".into(),
            plan_sha: "sha-a".into(),
            state: SwarmBatchState::Proposed,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: None,
            consumed_at: None,
            created_at: None,
            updated_at: None,
            slices: vec![make_slice(
                "s1",
                "sl-1",
                SwarmBatchSliceStatus::Proposed,
                "A 작업",
                "src/a/**",
                None,
                false,
            )],
            scope: None,
            integration: None,
            warnings: Vec::new(),
        };
        assert!(!state.apply_list_result(
            &p1,
            g1,
            e1,
            Ok(SwarmBatchListResponse {
                batches: vec![stale_batch],
            })
        ));
        assert!(state.batches().is_empty());

        assert!(state.apply_list_result(
            &p2,
            g2,
            e2,
            Ok(SwarmBatchListResponse { batches: vec![] })
        ));
        assert!(!state.is_loading());
    }

    #[test]
    fn links_only_verified_af_decisions_preserves_multiple_and_never_marks_batch_complete() {
        let batch = sample_three_slice_active_batch();
        let af_choice = make_af_choice_decision(
            "proj-1",
            "card-3",
            0,
            "run-cfg",
            "dec-config",
            ("설정 변경", "기존 설정을 유지할까요?"),
            &["유지", "변경"],
        );
        let af_text = make_af_text_decision(
            "proj-1",
            "card-3",
            1,
            "run-cfg",
            "dec-config",
            "직접 답변",
            "기존 설정을 유지할까요?",
        );
        let ordinary_unlinked = make_ordinary_question(
            "inb-unlinked",
            "proj-1",
            Some("sess-cfg"),
            Some("req-1"),
            "일반 질문",
        );
        let choice_decision = SwarmDecision::from_inbox(&af_choice).expect("valid choice decision");
        let text_decision = SwarmDecision::from_inbox(&af_text).expect("valid text decision");
        assert_ne!(choice_decision.action_key, text_decision.action_key);
        assert_eq!(choice_decision.prompt.id, "decision");
        assert_eq!(text_decision.prompt.id, "decision");
        assert!(!choice_decision.prompt.allow_free_text);
        assert!(text_decision.prompt.allow_free_text);

        let inbox = vec![af_choice.clone(), af_text.clone(), ordinary_unlinked];

        let pres = present_single_batch("proj-1", batch, &inbox);
        assert_ne!(pres.state, SwarmBatchState::Completed);
        assert!(!pres.integration_ready);
        assert_eq!(pres.slices[0].badge.label, "완료");
        assert_eq!(pres.slices[1].badge.label, "진행 중");
        assert_eq!(pres.slices[2].badge.label, "답변 대기");
        assert!(pres.slices[2].waiting_for_answer);
        assert_eq!(pres.slices[2].linked_questions.len(), 2);
        let by_inbox_id: HashMap<&str, &SessionQuestionMeta> = pres.slices[2]
            .linked_questions
            .iter()
            .map(|q| (q.meta.inbox_id.as_str(), &q.meta))
            .collect();
        let choice_meta = by_inbox_id
            .get(af_choice.id.as_str())
            .expect("choice meta present");
        assert_eq!(choice_meta.session_id, "run-cfg");
        assert_eq!(choice_meta.request_id, choice_decision.action_key);
        assert_eq!(choice_meta.item_id, choice_decision.action_key);
        assert_eq!(choice_meta.questions, vec![choice_decision.prompt.clone()]);
        assert_eq!(choice_meta.questions[0].options[0].id, "choice-0");
        assert_eq!(choice_meta.questions[0].options[0].label, "유지");
        assert_eq!(choice_meta.questions[0].options[1].id, "choice-1");
        assert_eq!(choice_meta.questions[0].options[1].label, "변경");

        let text_meta = by_inbox_id
            .get(af_text.id.as_str())
            .expect("text meta present");
        assert_eq!(text_meta.session_id, "run-cfg");
        assert_eq!(text_meta.request_id, text_decision.action_key);
        assert_eq!(text_meta.item_id, text_decision.action_key);
        assert_eq!(text_meta.questions, vec![text_decision.prompt.clone()]);
        assert!(text_meta.questions[0].options.is_empty());
        assert!(text_meta.questions[0].allow_free_text);
        assert_eq!(pres.unlinked_open_project_questions, 1);

        let mut prematurely_completed = sample_three_slice_active_batch();
        prematurely_completed.state = SwarmBatchState::Completed;
        prematurely_completed.integration = Some(SwarmBatchIntegration {
            ready: true,
            completion_withheld: false,
            included_slice_ids: vec!["sl-1".into()],
            excluded_cancelled_slice_ids: Vec::new(),
            running_slice_ids: vec!["sl-2".into(), "sl-3".into()],
            failed_slice_ids: Vec::new(),
            unknown_slice_ids: Vec::new(),
        });
        let downgraded = present_single_batch("proj-1", prematurely_completed, &inbox);
        assert_eq!(downgraded.state, SwarmBatchState::Active);
        assert!(!downgraded.integration_ready);
        assert_eq!(downgraded.badge.label, "답변 대기");
    }

    #[test]
    fn rejects_forged_start_meta_ordinary_sessions_mismatched_malformed_and_ambiguous_af_items() {
        let batch = sample_three_slice_active_batch();

        let ordinary_with_forged_meta = make_ordinary_question(
            "inb-forged",
            "proj-1",
            Some("sess-forged"),
            Some("req-forged"),
            "위조 startMeta 질문",
        );
        let ordinary_with_live_af_run = make_ordinary_question(
            "inb-ordinary",
            "proj-1",
            Some("sess-cfg"),
            Some("req-ordinary"),
            "일반 세션 질문",
        );
        let derived_af_sess = make_ordinary_question(
            "inb-derived-af",
            "proj-1",
            Some("af:proj-1:card:3"),
            Some("req-derived-af"),
            "파생 AF 세션",
        );
        let wrong_item_proj = make_af_choice_decision(
            "proj-other",
            "card-3",
            0,
            "run-cfg",
            "dec-other-proj",
            ("다른 프로젝트 질문", "유지할까요?"),
            &["유지"],
        );
        let mut mismatched_body_proj = make_af_choice_decision(
            "proj-other",
            "card-3",
            1,
            "run-cfg",
            "dec-mismatch-proj",
            ("프로젝트 불일치", "유지할까요?"),
            &["유지"],
        );
        mismatched_body_proj.project_id = Some("proj-1".to_string());
        let mut missing_item_proj = make_af_choice_decision(
            "proj-1",
            "card-3",
            2,
            "run-cfg",
            "dec-no-proj",
            ("프로젝트 누락", "유지할까요?"),
            &["유지"],
        );
        missing_item_proj.project_id = None;
        let unrelated_run = make_af_choice_decision(
            "proj-1",
            "card-3",
            3,
            "run-unrelated",
            "dec-unrelated-run",
            ("다른 실행", "유지할까요?"),
            &["유지"],
        );
        let superseded_run = make_af_choice_decision(
            "proj-1",
            "card-3",
            4,
            "run-old-attempt",
            "dec-superseded",
            ("이전 시도 실행", "유지할까요?"),
            &["유지"],
        );
        let done_slice_run = make_af_choice_decision(
            "proj-1",
            "card-1",
            0,
            "run-auth",
            "dec-done-slice",
            ("완료된 조각 질문", "유지할까요?"),
            &["유지"],
        );
        let mut missing_resolution = make_af_choice_decision(
            "proj-1",
            "card-3",
            5,
            "run-cfg",
            "dec-no-res",
            ("해결 메타 누락", "유지할까요?"),
            &["유지"],
        );
        missing_resolution.resolution = None;
        let empty_choices = make_af_choice_decision(
            "proj-1",
            "card-3",
            6,
            "run-cfg",
            "dec-empty-choices",
            ("빈 선택지", "유지할까요?"),
            &[],
        );
        let mut padded_action_key = make_af_choice_decision(
            "proj-1",
            "card-3",
            7,
            "run-cfg",
            "dec-padded",
            ("공백 포함 키", "유지할까요?"),
            &["유지"],
        );
        padded_action_key.resolution.as_mut().unwrap()["af"]["body"]["action_key"] =
            json!(" padded-key ");
        let dup_key_a = make_af_choice_decision(
            "proj-1",
            "card-3",
            8,
            "run-cfg",
            "dec-dup-key",
            ("중복 액션 키 A", "유지할까요?"),
            &["유지"],
        );
        let dup_key_b = make_af_choice_decision(
            "proj-1",
            "card-2",
            8,
            "run-api",
            "dec-dup-key",
            ("중복 액션 키 B", "유지할까요?"),
            &["유지"],
        );
        let dup_inbox_a = make_af_choice_decision(
            "proj-1",
            "card-3",
            9,
            "run-cfg",
            "dec-dup-id-a",
            ("중복 ID A", "유지할까요?"),
            &["유지"],
        );
        let mut dup_inbox_b = make_af_choice_decision(
            "proj-1",
            "card-3",
            10,
            "run-cfg",
            "dec-dup-id-b",
            ("중복 ID B", "유지할까요?"),
            &["유지"],
        );
        dup_inbox_b.id = dup_inbox_a.id.clone();
        let mut resolved_af = make_af_choice_decision(
            "proj-1",
            "card-3",
            11,
            "run-cfg",
            "dec-resolved",
            ("완료된 AF 질문", "유지할까요?"),
            &["유지"],
        );
        resolved_af.status = InboxItemStatus::Resolved;
        let open_shadowed = make_af_choice_decision(
            "proj-1",
            "card-3",
            12,
            "run-cfg",
            "dec-shadowed",
            ("정산된 키의 열린 사본", "유지할까요?"),
            &["유지"],
        );
        let mut settled_shadow = open_shadowed.clone();
        settled_shadow.id = "af:proj-1:card-3:question:12-settled".to_string();
        settled_shadow.status = InboxItemStatus::Resolved;
        let mut approval_af = make_af_choice_decision(
            "proj-1",
            "card-3",
            13,
            "run-cfg",
            "dec-approval",
            ("승인 요청", "승인할까요?"),
            &["승인"],
        );
        approval_af.kind = InboxItemKind::Approval;

        let inbox = vec![
            ordinary_with_forged_meta,
            ordinary_with_live_af_run,
            derived_af_sess,
            wrong_item_proj,
            mismatched_body_proj,
            missing_item_proj,
            unrelated_run,
            superseded_run,
            done_slice_run,
            missing_resolution,
            empty_choices,
            padded_action_key,
            dup_key_a,
            dup_key_b,
            dup_inbox_a,
            dup_inbox_b,
            resolved_af,
            open_shadowed,
            settled_shadow,
            approval_af,
        ];

        let pres = present_single_batch("proj-1", batch.clone(), &inbox);
        assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
        assert_eq!(pres.unlinked_open_project_questions, 15);

        let valid_af = make_af_choice_decision(
            "proj-1",
            "card-3",
            0,
            "run-cfg",
            "dec-valid",
            ("유효 AF 질문", "기존 설정을 유지할까요?"),
            &["유지", "변경"],
        );

        let mut dup_slice_run_batch = sample_three_slice_active_batch();
        dup_slice_run_batch.slices[1].af_run_id = Some("run-cfg".to_string());
        let dup_slice_pres = present_single_batch(
            "proj-1",
            dup_slice_run_batch,
            std::slice::from_ref(&valid_af),
        );
        assert!(
            dup_slice_pres
                .slices
                .iter()
                .all(|s| s.linked_questions.is_empty())
        );
        assert_eq!(dup_slice_pres.unlinked_open_project_questions, 1);

        let mut dup_done_and_running_run = sample_three_slice_active_batch();
        dup_done_and_running_run.slices[0].af_run_id = Some("run-cfg".to_string());
        let pres = present_single_batch(
            "proj-1",
            dup_done_and_running_run,
            std::slice::from_ref(&valid_af),
        );
        assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
        assert_eq!(pres.unlinked_open_project_questions, 1);

        let mut dup_slice_id_batch = sample_three_slice_active_batch();
        dup_slice_id_batch.slices[1].slice_id = dup_slice_id_batch.slices[2].slice_id.clone();
        let pres = present_single_batch(
            "proj-1",
            dup_slice_id_batch,
            std::slice::from_ref(&valid_af),
        );
        assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
        assert_eq!(pres.unlinked_open_project_questions, 1);

        let mut completed_at_batch = sample_three_slice_active_batch();
        completed_at_batch.slices[2].completed_at = Some("2026-12-21T01:00:00Z".to_string());
        let pres = present_single_batch(
            "proj-1",
            completed_at_batch,
            std::slice::from_ref(&valid_af),
        );
        assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
        assert_eq!(pres.unlinked_open_project_questions, 1);

        let mut unstarted_slice_batch = sample_three_slice_active_batch();
        unstarted_slice_batch.slices[2].attempt_count = 0;
        let pres = present_single_batch(
            "proj-1",
            unstarted_slice_batch,
            std::slice::from_ref(&valid_af),
        );
        assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
        assert_eq!(pres.unlinked_open_project_questions, 1);

        let mut unsubmitted_slice_batch = sample_three_slice_active_batch();
        unsubmitted_slice_batch.slices[2].state = "unknown".to_string();
        let pres = present_single_batch(
            "proj-1",
            unsubmitted_slice_batch,
            std::slice::from_ref(&valid_af),
        );
        assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
        assert_eq!(pres.unlinked_open_project_questions, 1);

        let mut unapproved_batch = sample_three_slice_active_batch();
        unapproved_batch.state = SwarmBatchState::Proposed;
        let pres =
            present_single_batch("proj-1", unapproved_batch, std::slice::from_ref(&valid_af));
        assert!(pres.slices.iter().all(|s| s.linked_questions.is_empty()));
        assert_eq!(pres.unlinked_open_project_questions, 1);

        let bad_proj_pres =
            present_single_batch("proj 1", batch.clone(), std::slice::from_ref(&valid_af));
        assert!(
            bad_proj_pres
                .slices
                .iter()
                .all(|s| s.linked_questions.is_empty())
        );
        assert_eq!(bad_proj_pres.unlinked_open_project_questions, 0);
        assert!(resolve_visible_batches_decisions(" proj-1 ", &[&batch], &[]).is_empty());
    }

    #[test]
    fn selected_decisions_and_trusted_proof_enforce_cross_batch_and_stale_snapshot_guards() {
        let mut state = SwarmBatchesState::default();
        let (pid, project_gen, e1) = state.select_project(Some("proj-1".into())).unwrap();

        let af_a = make_af_choice_decision(
            "proj-1",
            "card-a",
            0,
            "run-a",
            "dec-a",
            ("배치 A 설정", "유지할까요?"),
            &["유지", "변경"],
        );
        let af_b = make_af_text_decision(
            "proj-1",
            "card-b",
            0,
            "run-b",
            "dec-b",
            "배치 B 직접 답변",
            "세부 지시를 입력하세요",
        );
        let dec_a = SwarmDecision::from_inbox(&af_a).expect("dec_a");
        let dec_b = SwarmDecision::from_inbox(&af_b).expect("dec_b");
        let inbox = vec![af_a.clone(), af_b.clone()];

        assert!(state.selected_decisions(&inbox).is_empty());
        assert!(!state.has_trusted_question_proof(&inbox, "run-a", &dec_a.action_key));

        let mut batch_a = sample_three_slice_active_batch();
        batch_a.batch_id = "plan-a".to_string();
        batch_a.slices[2].af_run_id = Some("run-a".to_string());
        let mut batch_b = sample_three_slice_active_batch();
        batch_b.batch_id = "plan-b".to_string();
        batch_b.slices[0].af_run_id = Some("run-b-done".to_string());
        batch_b.slices[1].af_run_id = Some("run-b-api".to_string());
        batch_b.slices[2].af_run_id = Some("run-b".to_string());

        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e1,
            Ok(SwarmBatchListResponse {
                batches: vec![batch_a.clone(), batch_b.clone()],
            })
        ));

        assert_eq!(state.selected_decisions(&inbox), vec![dec_a.clone()]);
        assert!(state.has_trusted_question_proof(&inbox, "run-a", &dec_a.action_key));
        assert!(state.has_trusted_question_proof(&inbox, "run-b", &dec_b.action_key));
        assert!(!state.has_trusted_question_proof(&inbox, "run-a", &dec_b.action_key));
        assert!(!state.has_trusted_question_proof(&inbox, "sess-forged", "req-forged"));
        assert_eq!(state.open_linked_question_metas(&inbox).len(), 2);

        state.select_batch("plan-b");
        assert_eq!(state.selected_batch_id(), Some("plan-b"));
        let selected_decisions = state.selected_decisions(&inbox);
        assert_eq!(selected_decisions, vec![dec_b.clone()]);
        let selected_decision_targets: BTreeSet<(String, String, String)> = selected_decisions
            .iter()
            .map(|d| (d.inbox_id.clone(), d.run_id.clone(), d.action_key.clone()))
            .collect();
        let selected_presented_targets: BTreeSet<(String, String, String)> = state
            .present_visible_batches(&inbox, normal_guard())
            .into_iter()
            .find(|batch| Some(batch.batch_id.as_str()) == state.selected_batch_id())
            .into_iter()
            .flat_map(|batch| batch.slices)
            .flat_map(|slice| slice.linked_questions)
            .map(|q| (q.meta.inbox_id, q.meta.session_id, q.meta.request_id))
            .collect();
        let expected_selected_targets = BTreeSet::from([(
            af_b.id.clone(),
            "run-b".to_string(),
            dec_b.action_key.clone(),
        )]);
        assert_eq!(selected_decision_targets, expected_selected_targets);
        assert_eq!(selected_presented_targets, expected_selected_targets);

        let rt_event = SwarmBatchRealtimeEvent {
            action: "updated".to_string(),
            project_id: "proj-1".to_string(),
            batch_id: "plan-b".to_string(),
            plan_sha: "sha-3".to_string(),
            state: SwarmBatchState::Active,
            at: "2026-12-21T00:01:00Z".to_string(),
        };
        let SwarmRealtimeEffect::RefreshActiveProject { epoch: e_rt, .. } =
            state.apply_realtime_event(&rt_event)
        else {
            panic!("expected refresh effect");
        };
        assert!(state.selected_decisions(&inbox).is_empty());
        assert!(!state.has_trusted_question_proof(&inbox, "run-b", &dec_b.action_key));
        assert!(state.can_mutate(normal_guard()).is_err());

        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e_rt,
            Ok(SwarmBatchListResponse {
                batches: vec![batch_a.clone(), batch_b.clone()],
            })
        ));
        assert_eq!(state.selected_decisions(&inbox), vec![dec_b.clone()]);
        assert!(state.has_trusted_question_proof(&inbox, "run-b", &dec_b.action_key));

        let (_, _, e_err) = state.begin_refresh_active().expect("begin refresh");
        assert!(state.selected_decisions(&inbox).is_empty());
        assert!(!state.has_trusted_question_proof(&inbox, "run-b", &dec_b.action_key));
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e_err,
            Err(DeskError::Transport("timeout".to_string()))
        ));
        assert!(state.selected_decisions(&inbox).is_empty());
        assert!(!state.has_trusted_question_proof(&inbox, "run-b", &dec_b.action_key));

        let mut dup_run_b = batch_b.clone();
        dup_run_b.slices[2].af_run_id = Some("run-a".to_string());
        let (_, _, e_dup) = state.begin_refresh_active().expect("begin dup refresh");
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e_dup,
            Ok(SwarmBatchListResponse {
                batches: vec![batch_a, dup_run_b],
            })
        ));
        assert!(state.selected_decisions(&inbox).is_empty());
        assert!(state.open_linked_question_metas(&inbox).is_empty());
        assert!(!state.has_trusted_question_proof(&inbox, "run-a", &dec_a.action_key));

        let _ = state.select_project(Some("proj-2".into()));
        assert!(state.selected_decisions(&inbox).is_empty());
        assert!(state.open_linked_question_metas(&inbox).is_empty());
        assert!(!state.has_trusted_question_proof(&inbox, "run-a", &dec_a.action_key));
    }

    #[test]
    fn enforces_cap_controls_stale_sha_and_retryable_only_selection() {
        let mut state = SwarmBatchesState::default();
        let (pid, project_gen, epoch) = state.select_project(Some("proj-1".into())).unwrap();
        let batch = SwarmBatchDetail {
            batch_id: "plan-1".into(),
            plan_sha: "sha-current".into(),
            state: SwarmBatchState::PartialFailure,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: Some("2026-12-21T00:00:00Z".into()),
            consumed_at: Some("2026-12-21T00:00:00Z".into()),
            created_at: None,
            updated_at: None,
            slices: vec![
                make_slice(
                    "s1",
                    "sl-1",
                    SwarmBatchSliceStatus::Done,
                    "완료 조각",
                    "src/a/**",
                    Some("run-1"),
                    false,
                ),
                make_slice(
                    "s2",
                    "sl-2",
                    SwarmBatchSliceStatus::Failed,
                    "실패 조각",
                    "src/b/**",
                    Some("run-2"),
                    true,
                ),
                make_slice(
                    "s3",
                    "sl-3",
                    SwarmBatchSliceStatus::Unknown,
                    "미확정 조각",
                    "src/c/**",
                    None,
                    false,
                ),
            ],
            scope: Some(SwarmBatchScope {
                conflicts: vec![json!({"path": "src/shared.rs"})],
                scope_drift: Vec::new(),
                completion_withheld: true,
                degraded: None,
            }),
            integration: Some(SwarmBatchIntegration {
                ready: false,
                completion_withheld: true,
                included_slice_ids: Vec::new(),
                excluded_cancelled_slice_ids: vec!["sl-cancelled".into()],
                running_slice_ids: Vec::new(),
                failed_slice_ids: vec!["sl-2".into()],
                unknown_slice_ids: vec!["sl-3".into()],
            }),
            warnings: Vec::new(),
        };
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            epoch,
            Ok(SwarmBatchListResponse {
                batches: vec![batch],
            })
        ));

        assert!(!state.toggle_retry_slice_ref("plan-1", "s1"));
        assert!(!state.toggle_retry_slice_ref("plan-1", "s3"));
        assert!(state.toggle_retry_slice_ref("plan-1", "s2"));

        let readonly_guard = SwarmActionGuardInput {
            connected: true,
            host_mode: HostMode::Quarantine,
            can_start_work: false,
            bots_estop: false,
        };
        assert!(state.begin_retry("plan-1", None, readonly_guard).is_err());

        let req = state
            .begin_retry("plan-1", None, normal_guard())
            .expect("retry s2");
        assert_eq!(req.slice_refs, vec!["s2".to_string()]);
        assert!(state.begin_retry("plan-1", None, normal_guard()).is_err());
    }

    #[test]
    fn realtime_question_arrival_and_decision_refresh_without_fetch_loops() {
        let mut state = SwarmBatchesState::default();
        let (pid, project_gen, e0) = state.select_project(Some("proj-1".into())).unwrap();
        state.seed_open_question_keys(&[]);
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e0,
            Ok(SwarmBatchListResponse {
                batches: vec![sample_three_slice_active_batch()],
            })
        ));
        assert!(state.sync_open_questions(&[], true).is_none());

        let ordinary = make_ordinary_question(
            "inb-ord",
            "proj-1",
            Some("sess-w"),
            Some("req-ord"),
            "일반 세션 질문",
        );
        assert!(
            state
                .sync_open_questions(std::slice::from_ref(&ordinary), true)
                .is_none()
        );

        let q1 = make_af_choice_decision(
            "proj-1",
            "card-3",
            0,
            "run-cfg",
            "dec-1",
            ("설정 변경", "기존 설정을 유지할까요?"),
            &["유지", "변경"],
        );
        let d1 = SwarmDecision::from_inbox(&q1).expect("d1");
        let (r_pid, r_gen, e1) = state
            .sync_open_questions(std::slice::from_ref(&q1), true)
            .expect("af decision arrival triggers refresh");
        assert_eq!(r_pid, "proj-1");
        assert_eq!(r_gen, project_gen);
        assert!(e1 > e0);
        assert!(!state.is_loading());
        assert!(state.can_mutate(normal_guard()).is_ok());

        assert!(
            state
                .sync_open_questions(std::slice::from_ref(&q1), true)
                .is_none()
        );

        let q2 = make_af_text_decision(
            "proj-1",
            "card-3",
            1,
            "run-cfg",
            "dec-1",
            "직접 답변",
            "기존 설정을 유지할까요?",
        );
        assert!(
            state
                .sync_open_questions(&[q1.clone(), q2.clone()], true)
                .is_none()
        );

        let updated_batch = sample_three_slice_active_batch();
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e1,
            Ok(SwarmBatchListResponse {
                batches: vec![updated_batch.clone()],
            })
        ));
        assert!(!state.apply_list_result(
            &pid,
            project_gen,
            e0,
            Ok(SwarmBatchListResponse {
                batches: vec![sample_three_slice_active_batch()],
            })
        ));

        let (_, _, e2) = state
            .take_pending_question_refresh(true)
            .expect("coalesced follow-up refresh");
        assert!(e2 > e1);
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e2,
            Ok(SwarmBatchListResponse {
                batches: vec![updated_batch],
            })
        ));
        assert!(state.take_pending_question_refresh(true).is_none());
        assert!(
            state
                .sync_open_questions(&[q1.clone(), q2.clone()], true)
                .is_none()
        );

        assert!(state.has_trusted_question_proof(
            &[q1.clone(), q2.clone()],
            "run-cfg",
            &d1.action_key
        ));
        let (r3_pid, r3_gen, e3) = state
            .begin_refresh_active()
            .expect("decision triggers active refresh");
        assert_eq!(r3_pid, "proj-1");
        assert_eq!(r3_gen, project_gen);
        assert!(e3 > e2);
        assert!(state.is_loading());
        assert!(state.can_mutate(normal_guard()).is_err());
        assert!(!state.has_trusted_question_proof(
            &[q1.clone(), q2.clone()],
            "run-cfg",
            &d1.action_key
        ));
        assert!(
            state
                .sync_open_questions(std::slice::from_ref(&q2), true)
                .is_none()
        );
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e3,
            Err(DeskError::Transport("offline".to_string()))
        ));
        assert!(state.take_pending_question_refresh(true).is_none());
    }

    #[test]
    fn completed_batches_remain_visible_without_hiding_active_and_block_mutations() {
        let mut state = SwarmBatchesState::default();
        let (pid, project_gen, e1) = state.select_project(Some("proj-1".into())).unwrap();

        let completed_batch = SwarmBatchDetail {
            batch_id: "plan-done".into(),
            plan_sha: "sha-done".into(),
            state: SwarmBatchState::Completed,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: Some("2026-12-21T00:00:00Z".into()),
            consumed_at: Some("2026-12-21T00:00:00Z".into()),
            created_at: None,
            updated_at: None,
            slices: vec![
                make_slice(
                    "s1",
                    "sl-done-1",
                    SwarmBatchSliceStatus::Done,
                    "완료 조각",
                    "src/auth/**",
                    Some("run-done-1"),
                    false,
                ),
                make_slice(
                    "s2",
                    "sl-done-2",
                    SwarmBatchSliceStatus::Failed,
                    "완료 묶음 내 실패 플래그 조각",
                    "src/api/**",
                    Some("run-done-2"),
                    true,
                ),
            ],
            scope: None,
            integration: Some(SwarmBatchIntegration {
                ready: true,
                completion_withheld: false,
                included_slice_ids: vec!["sl-done-1".into()],
                excluded_cancelled_slice_ids: Vec::new(),
                running_slice_ids: Vec::new(),
                failed_slice_ids: Vec::new(),
                unknown_slice_ids: Vec::new(),
            }),
            warnings: Vec::new(),
        };
        let active_batch = sample_three_slice_active_batch();
        let mut rejected_batch = sample_three_slice_active_batch();
        rejected_batch.batch_id = "plan-rejected".into();
        rejected_batch.state = SwarmBatchState::Rejected;

        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e1,
            Ok(SwarmBatchListResponse {
                batches: vec![
                    completed_batch.clone(),
                    active_batch.clone(),
                    rejected_batch,
                ],
            })
        ));
        assert!(state.has_trusted_batch_snapshot());

        let visible_ids: Vec<&str> = state
            .visible_batches()
            .iter()
            .map(|b| b.batch_id.as_str())
            .collect();
        assert_eq!(visible_ids, vec!["plan-3", "plan-done"]);
        assert_eq!(state.selected_batch_id(), Some("plan-3"));

        assert!(!state.toggle_retry_slice_ref("plan-done", "s2"));
        assert!(state.selected_retry_refs_for(&completed_batch).is_empty());
        assert!(
            state
                .begin_retry("plan-done", Some(vec!["s2".into()]), normal_guard())
                .is_err()
        );
        assert!(
            state
                .begin_decision(
                    "plan-done",
                    "sha-done",
                    SwarmBatchDecisionAction::Approve,
                    normal_guard(),
                )
                .is_err()
        );
        assert!(
            state
                .begin_decision(
                    "plan-done",
                    "sha-done",
                    SwarmBatchDecisionAction::Reject,
                    normal_guard(),
                )
                .is_err()
        );

        state.select_batch("plan-done");
        assert_eq!(state.selected_batch_id(), Some("plan-done"));
        let (_, _, e2) = state.begin_refresh_active().expect("refresh");
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e2,
            Ok(SwarmBatchListResponse {
                batches: vec![completed_batch.clone(), active_batch],
            })
        ));
        assert_eq!(state.selected_batch_id(), Some("plan-done"));

        let presentations = state.present_visible_batches(&[], normal_guard());
        let done_pres = presentations
            .iter()
            .find(|p| p.batch_id == "plan-done")
            .expect("completed presentation visible");
        assert!(!done_pres.can_approve);
        assert!(!done_pres.can_reject);
        assert!(done_pres.bulk_retry_refs.is_empty());
        assert!(done_pres.selected_retry_refs.is_empty());
        assert!(
            done_pres
                .slices
                .iter()
                .all(|s| !s.retryable && !s.selected_for_retry)
        );

        let mut completed_only = SwarmBatchesState::default();
        let (pid2, gen2, ep2) = completed_only
            .select_project(Some("proj-1".into()))
            .unwrap();
        assert!(completed_only.apply_list_result(
            &pid2,
            gen2,
            ep2,
            Ok(SwarmBatchListResponse {
                batches: vec![completed_batch],
            })
        ));
        assert_eq!(completed_only.selected_batch_id(), Some("plan-done"));
    }

    #[test]
    fn completed_batch_distinguishes_integration_ready_run_done_only_and_withheld() {
        let done_slices = vec![
            make_slice(
                "s1",
                "sl-1",
                SwarmBatchSliceStatus::Done,
                "인증 모듈 수정",
                "src/auth/**",
                Some("run-1"),
                false,
            ),
            make_slice(
                "s2",
                "sl-2",
                SwarmBatchSliceStatus::Cancelled,
                "취소된 작업",
                "src/cancel/**",
                None,
                false,
            ),
        ];

        let ready_batch = SwarmBatchDetail {
            batch_id: "plan-ready".into(),
            plan_sha: "sha-ready".into(),
            state: SwarmBatchState::Completed,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: Some("2026-12-21T00:00:00Z".into()),
            consumed_at: Some("2026-12-21T00:00:00Z".into()),
            created_at: None,
            updated_at: None,
            slices: done_slices.clone(),
            scope: Some(SwarmBatchScope {
                conflicts: Vec::new(),
                scope_drift: Vec::new(),
                completion_withheld: false,
                degraded: None,
            }),
            integration: Some(SwarmBatchIntegration {
                ready: true,
                completion_withheld: false,
                included_slice_ids: vec!["sl-1".into()],
                excluded_cancelled_slice_ids: vec!["sl-2".into()],
                running_slice_ids: Vec::new(),
                failed_slice_ids: Vec::new(),
                unknown_slice_ids: Vec::new(),
            }),
            warnings: Vec::new(),
        };

        let stale_af_question = make_af_choice_decision(
            "proj-1",
            "card-1",
            0,
            "run-1",
            "dec-done",
            ("완료 조각 질문", "유지할까요?"),
            &["유지", "변경"],
        );
        let mut ready_state = SwarmBatchesState::default();
        let (ready_pid, ready_gen, ready_epoch) = ready_state
            .select_project(Some("proj-1".into()))
            .expect("select ready project");
        assert!(ready_state.apply_list_result(
            &ready_pid,
            ready_gen,
            ready_epoch,
            Ok(SwarmBatchListResponse {
                batches: vec![ready_batch.clone()],
            }),
        ));
        assert!(!ready_state.toggle_retry_slice_ref("plan-ready", "s1"));
        let mut ready_presentations = ready_state
            .present_visible_batches(std::slice::from_ref(&stale_af_question), normal_guard());
        assert_eq!(ready_presentations.len(), 1);
        let ready_pres = ready_presentations.pop().expect("ready presentation");
        assert_eq!(ready_pres.state, SwarmBatchState::Completed);
        assert!(ready_pres.integration_ready);
        assert_eq!(ready_pres.badge.label, "통합 가능");
        assert_eq!(ready_pres.integration_label, "통합 가능");
        assert!(ready_pres.completion_withheld_reason.is_none());
        assert_eq!(ready_pres.excluded_cancelled_count, 1);
        assert!(ready_pres.selected_retry_refs.is_empty());
        assert!(ready_pres.slices[0].linked_questions.is_empty());
        assert_eq!(ready_pres.unlinked_open_project_questions, 1);

        let mut run_done_not_ready = ready_batch.clone();
        run_done_not_ready.batch_id = "plan-not-ready".into();
        run_done_not_ready.integration = Some(SwarmBatchIntegration {
            ready: false,
            completion_withheld: false,
            included_slice_ids: vec!["sl-1".into()],
            excluded_cancelled_slice_ids: vec!["sl-2".into()],
            running_slice_ids: Vec::new(),
            failed_slice_ids: Vec::new(),
            unknown_slice_ids: Vec::new(),
        });
        let not_ready_pres = present_single_batch("proj-1", run_done_not_ready, &[]);
        assert_eq!(not_ready_pres.state, SwarmBatchState::Completed);
        assert!(!not_ready_pres.integration_ready);
        assert_ne!(not_ready_pres.badge.label, "통합 가능");
        assert_ne!(not_ready_pres.integration_label, "통합 가능");
        assert!(not_ready_pres.completion_withheld_reason.is_none());

        let mut withheld_batch = ready_batch;
        withheld_batch.batch_id = "plan-withheld".into();
        withheld_batch.scope = Some(SwarmBatchScope {
            conflicts: vec![json!({"path": "src/shared.rs"})],
            scope_drift: Vec::new(),
            completion_withheld: true,
            degraded: None,
        });
        withheld_batch.integration = Some(SwarmBatchIntegration {
            ready: false,
            completion_withheld: true,
            included_slice_ids: Vec::new(),
            excluded_cancelled_slice_ids: vec!["sl-2".into()],
            running_slice_ids: Vec::new(),
            failed_slice_ids: Vec::new(),
            unknown_slice_ids: Vec::new(),
        });
        let withheld_pres = present_single_batch("proj-1", withheld_batch, &[]);
        assert_eq!(withheld_pres.state, SwarmBatchState::Conflict);
        assert!(!withheld_pres.integration_ready);
        assert_eq!(withheld_pres.badge.label, "통합 보류");
        assert_eq!(withheld_pres.integration_label, "통합 보류");
        assert!(withheld_pres.completion_withheld_reason.is_some());
    }

    #[test]
    fn detail_404_keeps_unrelated_batches_and_permissions_usable_unlike_list_404() {
        let mut state = SwarmBatchesState::default();
        let (pid, project_gen, e1) = state.select_project(Some("proj-1".into())).unwrap();

        let proposed_a = SwarmBatchDetail {
            batch_id: "plan-a".into(),
            plan_sha: "sha-a".into(),
            state: SwarmBatchState::Proposed,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: None,
            consumed_at: None,
            created_at: None,
            updated_at: None,
            slices: vec![make_slice(
                "s1",
                "sl-a1",
                SwarmBatchSliceStatus::Proposed,
                "계획 A 작업",
                "src/a/**",
                None,
                false,
            )],
            scope: None,
            integration: None,
            warnings: Vec::new(),
        };
        let mut active_b = sample_three_slice_active_batch();
        active_b.batch_id = "plan-b".into();
        let af_b = make_af_choice_decision(
            "proj-1",
            "card-3",
            0,
            "run-cfg",
            "dec-b",
            ("설정 변경", "유지할까요?"),
            &["유지", "변경"],
        );
        let dec_b = SwarmDecision::from_inbox(&af_b).expect("dec_b");
        let inbox = vec![af_b];

        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e1,
            Ok(SwarmBatchListResponse {
                batches: vec![proposed_a, active_b],
            })
        ));
        assert!(state.has_trusted_batch_snapshot());
        assert!(state.can_mutate(normal_guard()).is_ok());
        assert!(state.has_trusted_question_proof(&inbox, "run-cfg", &dec_b.action_key));

        assert!(state.apply_detail_result(
            &pid,
            "plan-missing",
            project_gen,
            e1,
            Err(DeskError::HttpStatus {
                status: 404,
                message: "{\"error\":{\"code\":\"batch_not_found\"}}".to_string(),
            })
        ));
        assert!(!state.is_unsupported_server());
        assert!(state.load_error().is_none());
        assert!(state.has_trusted_batch_snapshot());
        assert!(state.can_mutate(normal_guard()).is_ok());
        assert!(state.action_notice().is_some_and(|n| n.is_error));
        assert_eq!(state.visible_batches().len(), 2);
        assert!(state.has_trusted_question_proof(&inbox, "run-cfg", &dec_b.action_key));

        let approve_req = state
            .begin_decision(
                "plan-a",
                "sha-a",
                SwarmBatchDecisionAction::Approve,
                normal_guard(),
            )
            .expect("unrelated batch decision still allowed after detail 404");
        assert_eq!(approve_req.batch_id, "plan-a");
        let _ = state.finish_decision(
            &pid,
            "plan-a",
            SwarmBatchDecisionAction::Approve,
            project_gen,
            Err(DeskError::HttpStatus {
                status: 409,
                message: "{\"code\":\"plan_already_consumed\"}".to_string(),
            }),
        );
        let (_, _, e2) = state.begin_refresh_active().expect("refresh after finish");
        assert!(state.apply_list_result(
            &pid,
            project_gen,
            e2,
            Ok(SwarmBatchListResponse {
                batches: vec![
                    SwarmBatchDetail {
                        batch_id: "plan-a".into(),
                        plan_sha: "sha-a".into(),
                        state: SwarmBatchState::Proposed,
                        base_oid: "oid".into(),
                        board_available: Some(true),
                        approved_at: None,
                        consumed_at: None,
                        created_at: None,
                        updated_at: None,
                        slices: vec![make_slice(
                            "s1",
                            "sl-a1",
                            SwarmBatchSliceStatus::Proposed,
                            "계획 A 작업",
                            "src/a/**",
                            None,
                            false,
                        )],
                        scope: None,
                        integration: None,
                        warnings: Vec::new(),
                    },
                    {
                        let mut b = sample_three_slice_active_batch();
                        b.batch_id = "plan-b".into();
                        b
                    },
                ],
            })
        ));

        state.select_batch("plan-a");
        assert!(state.apply_detail_result(
            &pid,
            "plan-a",
            project_gen,
            e2,
            Err(DeskError::HttpStatus {
                status: 404,
                message: "not found".to_string(),
            })
        ));
        assert!(!state.is_unsupported_server());
        assert!(state.load_error().is_none());
        assert!(state.has_trusted_batch_snapshot());
        assert!(state.can_mutate(normal_guard()).is_ok());
        assert_eq!(state.selected_batch_id(), Some("plan-b"));
        assert_eq!(state.visible_batches().len(), 1);
        assert!(state.has_trusted_question_proof(&inbox, "run-cfg", &dec_b.action_key));

        assert!(state.apply_detail_result(
            &pid,
            "plan-b",
            project_gen,
            e2,
            Err(DeskError::HttpStatus {
                status: 501,
                message: "not implemented".to_string(),
            })
        ));
        assert!(state.is_unsupported_server());
        assert!(state.load_error().is_some());
        assert!(!state.has_trusted_batch_snapshot());
        assert!(state.can_mutate(normal_guard()).is_err());

        let mut list_404_state = SwarmBatchesState::default();
        let (pid2, gen2, ep2) = list_404_state
            .select_project(Some("proj-1".into()))
            .unwrap();
        assert!(list_404_state.apply_list_result(
            &pid2,
            gen2,
            ep2,
            Err(DeskError::HttpStatus {
                status: 404,
                message: "not found".to_string(),
            })
        ));
        assert!(list_404_state.is_unsupported_server());
        assert!(list_404_state.batches().is_empty());
        assert!(list_404_state.load_error().is_some());
        assert!(!list_404_state.has_trusted_batch_snapshot());
        assert!(list_404_state.can_mutate(normal_guard()).is_err());
    }

    #[test]
    fn delayed_decision_from_previous_generation_retains_active_lock() {
        let mut state = SwarmBatchesState::default();
        let proposed_batch = SwarmBatchDetail {
            batch_id: "plan-shared".into(),
            plan_sha: "sha-1".into(),
            state: SwarmBatchState::Proposed,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: None,
            consumed_at: None,
            created_at: None,
            updated_at: None,
            slices: vec![make_slice(
                "s1",
                "sl-1",
                SwarmBatchSliceStatus::Proposed,
                "작업 A",
                "src/a/**",
                None,
                false,
            )],
            scope: None,
            integration: None,
            warnings: Vec::new(),
        };

        let (p1, g1, e1) = state.select_project(Some("proj-a".into())).unwrap();
        assert!(state.apply_list_result(
            &p1,
            g1,
            e1,
            Ok(SwarmBatchListResponse {
                batches: vec![proposed_batch.clone()],
            })
        ));
        let req1 = state
            .begin_decision(
                "plan-shared",
                "sha-1",
                SwarmBatchDecisionAction::Approve,
                normal_guard(),
            )
            .expect("start generation 1 decision");
        assert_eq!(req1.generation, g1);
        assert!(state.has_in_flight());

        let (_, g2, _) = state.select_project(Some("proj-b".into())).unwrap();
        let (p3, g3, e3) = state.select_project(Some("proj-a".into())).unwrap();
        assert_ne!(g1, g2);
        assert_ne!(g2, g3);
        assert_ne!(g1, g3);
        assert!(state.apply_list_result(
            &p3,
            g3,
            e3,
            Ok(SwarmBatchListResponse {
                batches: vec![proposed_batch],
            })
        ));

        let req3 = state
            .begin_decision(
                "plan-shared",
                "sha-1",
                SwarmBatchDecisionAction::Approve,
                normal_guard(),
            )
            .expect("start generation 3 decision");
        assert_eq!(req3.generation, g3);
        assert!(state.has_in_flight());

        assert!(
            state
                .finish_decision(
                    &req1.project_id,
                    &req1.batch_id,
                    req1.action,
                    req1.generation,
                    Ok(SwarmBatchDecisionResponse::default()),
                )
                .is_none()
        );
        assert!(state.has_in_flight());
        assert!(state.can_mutate(normal_guard()).is_err());
        assert!(
            state
                .begin_decision(
                    "plan-shared",
                    "sha-1",
                    SwarmBatchDecisionAction::Approve,
                    normal_guard(),
                )
                .is_err()
        );
        assert!(state.action_notice().is_none());

        let refresh = state
            .finish_decision(
                &req3.project_id,
                &req3.batch_id,
                req3.action,
                req3.generation,
                Ok(SwarmBatchDecisionResponse::default()),
            )
            .expect("generation 3 decision finishes and triggers refresh");
        assert_eq!(refresh.0, "proj-a");
        assert_eq!(refresh.1, g3);
        assert!(!state.has_in_flight());
        assert!(state.action_notice().is_some_and(|n| !n.is_error));
    }

    #[test]
    fn delayed_retry_from_previous_generation_retains_active_lock() {
        let mut state = SwarmBatchesState::default();
        let retry_batch = SwarmBatchDetail {
            batch_id: "plan-shared".into(),
            plan_sha: "sha-1".into(),
            state: SwarmBatchState::PartialFailure,
            base_oid: "oid".into(),
            board_available: Some(true),
            approved_at: Some("2026-12-21T00:00:00Z".into()),
            consumed_at: Some("2026-12-21T00:00:00Z".into()),
            created_at: None,
            updated_at: None,
            slices: vec![make_slice(
                "s1",
                "sl-1",
                SwarmBatchSliceStatus::Failed,
                "실패 작업",
                "src/a/**",
                Some("run-1"),
                true,
            )],
            scope: None,
            integration: None,
            warnings: Vec::new(),
        };

        let (p1, g1, e1) = state.select_project(Some("proj-a".into())).unwrap();
        assert!(state.apply_list_result(
            &p1,
            g1,
            e1,
            Ok(SwarmBatchListResponse {
                batches: vec![retry_batch.clone()],
            })
        ));
        let req1 = state
            .begin_retry("plan-shared", Some(vec!["s1".into()]), normal_guard())
            .expect("start generation 1 retry");
        assert_eq!(req1.generation, g1);
        assert!(state.has_in_flight());

        let (_, g2, _) = state.select_project(Some("proj-b".into())).unwrap();
        let (p3, g3, e3) = state.select_project(Some("proj-a".into())).unwrap();
        assert_ne!(g1, g2);
        assert_ne!(g2, g3);
        assert_ne!(g1, g3);
        let retry_batch_for_poll = retry_batch.clone();
        assert!(state.apply_list_result(
            &p3,
            g3,
            e3,
            Ok(SwarmBatchListResponse {
                batches: vec![retry_batch],
            })
        ));

        let req3 = state
            .begin_retry("plan-shared", Some(vec!["s1".into()]), normal_guard())
            .expect("start generation 3 retry");
        assert_eq!(req3.generation, g3);
        assert!(state.has_in_flight());

        assert!(
            state
                .finish_retry(
                    &req1.project_id,
                    &req1.batch_id,
                    req1.generation,
                    Ok(SwarmBatchRetryResponse::default()),
                )
                .is_none()
        );
        assert!(state.has_in_flight());
        assert!(state.can_mutate(normal_guard()).is_err());
        assert!(
            state
                .begin_retry("plan-shared", Some(vec!["s1".into()]), normal_guard())
                .is_err()
        );
        assert!(state.action_notice().is_none());

        let refresh = state
            .finish_retry(
                &req3.project_id,
                &req3.batch_id,
                req3.generation,
                Ok(SwarmBatchRetryResponse::default()),
            )
            .expect("generation 3 retry finishes and triggers refresh");
        assert_eq!(refresh.0, "proj-a");
        assert_eq!(refresh.1, g3);
        assert!(!state.has_in_flight());
        assert!(state.action_notice().is_some_and(|n| !n.is_error));

        let mut presentations = state.present_visible_batches(&[], normal_guard());
        assert_eq!(presentations.len(), 1);
        assert!(presentations[0].slices[0].retryable);
        let mk_task = |status: &str, reason: Option<&str>, can_resume: bool| {
            serde_json::from_value::<desk_protocol::WorkTaskItem>(json!({
                "id": "task-s1",
                "ref": "s1",
                "batchId": "plan-shared",
                "title": "Slice 1",
                "status": status,
                "reason": reason,
                "completion": "human_approval",
                "provider": "claude",
                "attempt": 1,
                "canPause": false,
                "canResume": can_resume
            }))
            .expect("work task")
        };
        for (status, reason, can_resume, can_mutate, has_error, expect_retry) in [
            ("done", None, false, true, false, false),
            ("running", None, false, true, false, false),
            (
                "unknown_state",
                Some("start_unknown"),
                false,
                true,
                false,
                false,
            ),
            (
                "unknown_state",
                Some("start_unknown"),
                true,
                true,
                false,
                false,
            ),
            ("needs_review", Some("no_result"), true, true, false, true),
            ("failed", Some("turn_failed"), true, false, false, false),
            ("failed", Some("turn_failed"), true, true, true, false),
            ("failed", Some("turn_failed"), true, true, false, true),
        ] {
            let mut copy = presentations.clone();
            let tasks = vec![mk_task(status, reason, can_resume)];
            reconcile_presentations_with_work_tasks(
                &mut copy,
                WorkTasksReconcileInput {
                    tasks: Some(&tasks),
                    can_mutate,
                    has_error,
                    busy: false,
                    lang: NaraDisplayLang::Ko,
                    selected_retry_refs_by_batch: None,
                },
            );
            assert_eq!(
                copy[0].slices[0].retryable, expect_retry,
                "status={status} can_mutate={can_mutate} has_error={has_error}"
            );
            assert_eq!(
                copy[0].bulk_retry_refs.contains(&"s1".to_string()),
                expect_retry
            );
            if status == "needs_review" && reason == Some("no_result") {
                assert_eq!(copy[0].badge.label, "확인 필요");
                assert_eq!(copy[0].badge.tone, StatusTone::Needs);
                assert_eq!(copy[0].integration_label, "확인 필요 조각 있음 · 통합 대기");
            }
        }
        assert!(state.toggle_retry_slice_ref_with_override("plan-shared", "s1", Some(true)));
        let mut non_raw_retryable_batch = retry_batch_for_poll;
        non_raw_retryable_batch.state = SwarmBatchState::Completed;
        non_raw_retryable_batch.slices[0].status = SwarmBatchSliceStatus::Done;
        non_raw_retryable_batch.slices[0].retryable = false;
        let polled_list = SwarmBatchListResponse {
            batches: vec![non_raw_retryable_batch.clone()],
        };
        assert!(state.apply_list_result(&p3, g3, e3 + 1, Ok(polled_list)));
        assert!(state.apply_detail_result(
            &p3,
            "plan-shared",
            g3,
            e3 + 2,
            Ok(non_raw_retryable_batch)
        ));
        let selected_map = state.active_selected_retry_refs_by_batch();
        assert!(
            selected_map
                .get("plan-shared")
                .is_some_and(|set| set.contains("s1")),
            "PM-overridden needs_review+no_result selection must survive list/detail polling"
        );
        let mut selected_copy = presentations.clone();
        let no_result_tasks = vec![mk_task("needs_review", Some("no_result"), true)];
        reconcile_presentations_with_work_tasks(
            &mut selected_copy,
            WorkTasksReconcileInput {
                tasks: Some(&no_result_tasks),
                can_mutate: true,
                has_error: false,
                busy: false,
                lang: NaraDisplayLang::Ko,
                selected_retry_refs_by_batch: Some(&selected_map),
            },
        );
        assert_eq!(selected_copy[0].selected_retry_refs, vec!["s1".to_string()]);
        assert_eq!(selected_copy[0].bulk_retry_refs, vec!["s1".to_string()]);

        let done_tasks = vec![mk_task("done", None, false)];
        state.prune_retry_selections_for_work_tasks(&p3, Some(&done_tasks));
        assert!(state.active_selected_retry_refs_by_batch().is_empty());

        let mut unmatched_copy = presentations.clone();
        let empty_tasks: Vec<desk_protocol::WorkTaskItem> = Vec::new();
        reconcile_presentations_with_work_tasks(
            &mut unmatched_copy,
            WorkTasksReconcileInput {
                tasks: Some(&empty_tasks),
                can_mutate: true,
                has_error: false,
                busy: false,
                lang: NaraDisplayLang::Ko,
                selected_retry_refs_by_batch: None,
            },
        );
        assert!(!unmatched_copy[0].slices[0].retryable);
        assert!(unmatched_copy[0].bulk_retry_refs.is_empty());

        let mut idle_copy = presentations.clone();
        idle_copy[0].integration_ready = true;
        idle_copy[0].badge = SwarmBadgePresentation {
            glyph: "✓",
            label: "통합 가능",
            tone: StatusTone::Done,
        };
        let paused_tasks = vec![mk_task("paused", None, true)];
        reconcile_presentations_with_work_tasks(
            &mut idle_copy,
            WorkTasksReconcileInput {
                tasks: Some(&paused_tasks),
                can_mutate: true,
                has_error: false,
                busy: false,
                lang: NaraDisplayLang::Ko,
                selected_retry_refs_by_batch: None,
            },
        );
        assert!(!idle_copy[0].integration_ready);
        assert_eq!(idle_copy[0].badge.tone, StatusTone::Idle);
        assert_eq!(idle_copy[0].badge.label, "대기/보류");

        reconcile_presentations_with_work_tasks(
            &mut presentations,
            WorkTasksReconcileInput {
                tasks: None,
                can_mutate: true,
                has_error: true,
                busy: false,
                lang: NaraDisplayLang::Ko,
                selected_retry_refs_by_batch: None,
            },
        );
        assert!(!presentations[0].slices[0].retryable);
        assert!(presentations[0].bulk_retry_refs.is_empty());
    }
}
